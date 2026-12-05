#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")] // no console window behind the app

mod art;
mod audio;
mod discord;
mod library;
mod logo;
mod mpris;
mod recommend;
mod sources;
mod theme;
mod tools;
mod tray;
mod updater;
mod viz;

use art::ArtCache;
use eframe::egui::{self, Align, Color32, CornerRadius, FontFamily, FontId, Key, Margin, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};
use egui_phosphor::regular as icon;
use library::{Background, Eq, Library, Palette, Source, Track};
use rand::seq::SliceRandom;
use sources::Lyrics;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use theme::*;

const GENRES: &[&str] =
    &["lofi", "jazz", "house", "techno", "synthwave", "chillout", "hiphop", "rock", "classical", "ambient", "reggae", "kpop", "metal", "afrobeat"];
const ROW_H: f32 = 56.0;
/// Seconds from which a track counts as a mix or set, whose place is remembered.
const LONG: f64 = 20.0 * 60.0;
/// What each program Sonavelt plays through does, for the install screen.
const NEEDED_TOOLS: [(&str, &str); 3] =
    [("ffmpeg", "Decodes every song and station"), ("yt-dlp", "Finds and streams YouTube songs"), ("deno", "Lets yt-dlp open YouTube's player")];

fn main() -> eframe::Result {
    library::migrate_from_rustwave();
    #[cfg(target_os = "linux")]
    install_desktop_entry();
    let mut app: Option<App> = None;
    loop {
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Sonavelt")
                .with_app_id("sonavelt")
                .with_icon(std::sync::Arc::new(egui::IconData { rgba: logo::rgba(256), width: 256, height: 256 }))
                .with_inner_size([1320.0, 860.0])
                .with_min_inner_size([980.0, 640.0]),
            ..Default::default()
        };
        let slot = &mut app;
        eframe::run_native(
            "sonavelt",
            options,
            Box::new(move |cc| {
                match slot {
                    Some(a) => a.attach(cc),
                    None => *slot = Some(App::new(cc)),
                }
                Ok(Box::new(Window(Option::as_mut(slot).unwrap())))
            }),
        )?;
        // Window closed. With a tray, keep playing in the background until "Show" or "Quit".
        let Some(a) = app.as_mut() else { break };
        if a.quitting || a.tray.is_none() || !a.lib.settings.close_to_tray || !a.background() {
            break;
        }
    }
    if let Some(a) = app.as_mut() {
        a.save_position();
    }
    Ok(())
}

/// The eframe app for one window's lifetime; the `App` outlives it so playback survives closing.
struct Window<'a>(&'a mut App);

impl eframe::App for Window<'_> {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        eframe::App::logic(self.0, ctx, frame);
        #[cfg(windows)]
        self.0.color_title_bar(frame);
    }
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        eframe::App::ui(self.0, ui, frame);
    }
}

enum Msg {
    /// ffmpeg, yt-dlp or deno that couldn't be found.
    ToolsMissing(Vec<&'static str>),
    ToolsInstalled(Result<(), String>),
    Local(Vec<Track>),
    YouTube(Result<Vec<Track>, String>),
    Radio(Result<Vec<Track>, String>),
    /// The list saved from the last visit, for the list named by the label.
    RadioCached(String, Option<Vec<Track>>),
    Resolved(u64, Result<String, String>),
    /// Videos whose addresses were looked up, and the addresses found.
    Warmed(Vec<String>, Vec<(String, String)>),
    Lyrics(String, Result<Lyrics, String>),
    /// A video's parts without music, as (start, end) seconds.
    Offtopic(String, Vec<(f64, f64)>),
    RadioNow(u64, Option<String>),
    StationMoved(u64, String, Option<Track>),
    Imported(Option<String>, Vec<Track>),
    /// A radio song looked up on YouTube: play it, or heart it when the flag is set.
    HeardFound(String, Option<Track>, bool),
    Home(recommend::Home),
    UpdateChecked(bool, Result<Option<updater::Release>, String>),
    UpdateInstalled(Result<String, String>),
}

#[derive(Clone, PartialEq)]
enum View {
    Home,
    NowPlaying,
    Local,
    YouTube,
    Radio,
    Favorites,
    Recent,
    Heard,
    Queue,
    Playlist(String),
    /// A playlist made for you, by its place in `Home::mixes`.
    Mix(usize),
    Settings,
    /// Your own songs matching the search (a list source, not a page: they show on the Search page).
    Found,
}

/// What the Search page shows for a query.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Songs,
    Stations,
    Library,
}

/// A song list's column to sort by; `None` keeps the list's own order.
#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Title,
    Artist,
    Time,
}

enum Update {
    Idle,
    Checking,
    UpToDate,
    Available(updater::Release),
    Installing(String),
    Ready(String),
    Failed(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Repeat {
    Off,
    All,
    One,
}

enum RowAct {
    Play(usize),
    Fav(usize),
    Next(usize),
    Enqueue(usize),
    AddTo(usize, String),
    Remove(usize),
    Hide(usize),
    HideArtist(usize),
}

struct App {
    ctx: egui::Context,
    engine: Result<audio::Engine, String>,
    lib: Library,
    art: ArtCache,
    aura: viz::Aura,
    level: f32,
    view: View,
    yt_fallback: bool,
    prefetched: HashSet<String>,
    /// Direct audio addresses of YouTube songs the pointer rested on, by video id, with when they
    /// were looked up, so a click starts at once.
    warm: HashMap<String, (String, Instant)>,
    warming: HashSet<String>,
    /// Song the current station is playing, from its stream metadata.
    radio_now: Option<String>,
    radio_polled: Option<Instant>,
    home: recommend::Home,
    view_since: f64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    local: Vec<Track>,
    yt: Vec<Track>,
    radios: Vec<Track>,
    radio_label: String,
    busy: HashSet<&'static str>,
    yt_query: String,
    radio_query: String,
    filter: String,
    new_playlist: String,
    /// The New playlist button was clicked: its name field shows in its place. `Some(true)` on
    /// the first frame, to put the cursor in it.
    naming: Option<bool>,
    queue: Vec<Track>,
    qpos: usize,
    current: Option<Track>,
    play_gen: u64,
    buffering: bool,
    /// Shuffle: play the list in random order. Only the list itself, nothing mixed in.
    shuffle: bool,
    repeat: Repeat,
    lyrics: HashMap<String, Result<Lyrics, String>>,
    lyric_line: Option<usize>,
    sleep_at: Option<Instant>,
    toast: Option<(String, f64)>,
    last_time: f64,
    listen_clock: Instant,
    /// Seconds heard of the current song, and whether that has already counted as a play.
    session_heard: (f64, bool),
    /// The no-lyrics spectrum: bar heights (falling smoothly) and their peak caps with hold time left.
    bars: Vec<f32>,
    peaks: Vec<(f32, f32)>,
    logo: egui::TextureHandle,
    tray: Option<tray::Handle>,
    mpris: Option<mpris::Mpris>,
    discord: Option<discord::Discord>,
    tray_rx: Receiver<tray::TrayCmd>,
    tray_state: (String, bool),
    /// The color last given to the Windows title bar.
    #[cfg(windows)]
    title_color: Option<Color32>,
    quitting: bool,
    /// Tools Sonavelt can't play without, and the install of them: the tool being downloaded and how far (0 to 1000).
    tools_missing: Vec<&'static str>,
    tools_install: Option<(Arc<Mutex<&'static str>>, Arc<AtomicU32>)>,
    tools_error: Option<String>,
    tools_later: bool,
    /// Seconds to start the restored last song at, until something is played.
    resume: Option<f64>,
    /// The song that's ending while the next one fades in, and when the fade started.
    fading: Option<(audio::Engine, Instant)>,
    /// The keyboard shortcuts sheet is open.
    keys_open: bool,
    /// Pages to go back and forward to.
    back: Vec<View>,
    fwd: Vec<View>,
    /// The queue panel on the right is open.
    panel: bool,
    tab: Tab,
    /// Your own songs matching the last search.
    found: Vec<Track>,
    /// Column and ascending, for the song list on screen.
    sort: Option<(Sort, bool)>,
    /// Non-music parts per YouTube video, looked up when it starts.
    offtopic: HashMap<String, Vec<(f64, f64)>>,
    /// A resume point for a stream that can't seek yet; taken once its download lands.
    pending_seek: Option<f64>,
    cache_checked: Instant,
    picker: Option<String>,
    pick_query: String,
    genre_input: String,
    /// Private session: nothing played is remembered. Not saved, so it ends with the app, like Spotify's.
    private: bool,
    cache_size: Option<u64>,
    update: Update,
    /// Our own path, read at startup: after an update swaps the file, the running process's
    /// link to itself points at the deleted original.
    exe: std::path::PathBuf,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let ctx = cc.egui_ctx.clone();
        style(&ctx);
        let (tx, rx) = channel();
        let mut lib = Library::load();
        // saved stations keep the logo they had when saved; curated ones get today's link
        let curated = sources::curated_radios();
        for t in [&mut lib.favorites, &mut lib.recent].into_iter().chain(lib.playlists.values_mut()).flatten() {
            if let Some(c) = curated.iter().find(|c| c.source == t.source) {
                t.art = c.art.clone();
            }
        }
        let mut engine = audio::Engine::new();
        if let Ok(e) = &mut engine {
            e.set_volume(lib.volume);
            e.filter = lib.settings.audio_filter(true);
            e.speed = lib.settings.speed as f64;
        }
        ctx.set_zoom_factor(lib.settings.ui_scale);
        let (tray_tx, tray_rx) = channel();
        let mpris = mpris::Mpris::spawn(tray_tx.clone(), ctx.clone());
        let tray = tray::spawn(tray_tx, ctx.clone());
        let mut app = Self {
            bars: vec![],
            peaks: vec![],
            logo: logo_texture(&ctx),
            tray,
            mpris,
            discord: discord::Discord::spawn(),
            tray_rx,
            tray_state: (String::new(), false),
            #[cfg(windows)]
            title_color: None,
            quitting: false,
            tools_missing: vec![],
            tools_install: None,
            tools_error: None,
            tools_later: false,
            resume: None,
            offtopic: HashMap::new(),
            fading: None,
            keys_open: false,
            back: vec![],
            fwd: vec![],
            panel: false,
            tab: Tab::Songs,
            found: vec![],
            sort: None,
            pending_seek: None,
            cache_checked: Instant::now(),
            picker: None,
            pick_query: String::new(),
            genre_input: String::new(),
            private: false,
            cache_size: None,
            update: Update::Idle,
            exe: updater::current_exe(),
            art: ArtCache::new(&ctx),
            ctx,
            engine,
            aura: viz::Aura::new(),
            level: 0.0,
            view: View::Home,
            yt_fallback: false,
            prefetched: HashSet::new(),
            warm: HashMap::new(),
            warming: HashSet::new(),
            radio_now: None,
            radio_polled: None,
            home: recommend::Home::load(),
            view_since: 0.0,
            tx,
            rx,
            local: vec![],
            yt: vec![],
            radios: sources::curated_radios(),
            radio_label: "Our picks".into(),
            busy: HashSet::new(),
            yt_query: String::new(),
            radio_query: String::new(),
            filter: String::new(),
            new_playlist: String::new(),
            naming: None,
            queue: vec![],
            qpos: 0,
            current: None,
            play_gen: 0,
            buffering: false,
            shuffle: false,
            repeat: Repeat::Off,
            lyrics: HashMap::new(),
            lyric_line: None,
            sleep_at: None,
            toast: None,
            last_time: 0.0,
            listen_clock: Instant::now(),
            session_heard: (0.0, false),
            lib,
        };
        app.scan();
        app.spawn("tools", || Msg::ToolsMissing(tools::missing()));
        app.check_update(true);
        if app.home.stale() {
            app.refresh_home();
        }
        // resume where you left off: last song loaded, paused, and ready to start at once
        if let Some(t) = app.lib.recent.first().cloned() {
            app.queue = vec![t.clone()];
            app.current = Some(t.clone());
            app.resume = (app.lib.resume > 0.0).then_some(app.lib.resume);
            app.fetch_lyrics();
            app.warm_up(&[t]);
        }
        app.warm_home();
        // once a day, every station list and its logos, saved so the Radio page opens ready
        if sources::radio_lists_stale() {
            std::thread::spawn(|| {
                for (q, by_tag) in std::iter::once(("", false)).chain(GENRES.iter().map(|g| (*g, true))) {
                    if let Ok(list) = sources::radio_search(q, by_tag) {
                        art::warm_disk(list);
                    }
                }
            });
        }
        app
    }

    fn spawn(&mut self, tag: &'static str, f: impl FnOnce() -> Msg + Send + 'static) {
        self.busy.insert(tag);
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), self.ctx.input(|i| i.time)));
    }

    fn scan(&mut self) {
        let dir = self.lib.music_dir.clone();
        self.spawn("local", move || Msg::Local(sources::scan_folder(&dir)));
    }

    fn search_youtube(&mut self) {
        let q = self.yt_query.trim().to_string();
        if !q.is_empty() {
            self.spawn("yt", move || Msg::YouTube(sources::youtube_search(&q, 24)));
        }
    }

    fn search_radio(&mut self, query: String, by_tag: bool, label: String) {
        self.radio_label = label.clone();
        let q = query.clone();
        self.spawn("radio-cached", move || Msg::RadioCached(label, sources::radio_cached(&q, by_tag)));
        self.spawn("radio", move || Msg::Radio(sources::radio_search(&query, by_tag)));
    }

    fn fetch_lyrics(&mut self) {
        let Some(t) = self.current.clone() else { return };
        if t.is_radio() || self.lyrics.contains_key(&t.key()) {
            return;
        }
        self.lyrics.insert(t.key(), Err("Looking for lyrics".into()));
        self.spawn("lyrics", move || Msg::Lyrics(t.key(), sources::lyrics(&t)));
    }

    // ---------- playback ----------

    /// Play a whole list (library, favorites, playlist) starting at `i`.
    fn play_list(&mut self, mut list: Vec<Track>, i: usize) {
        if self.shuffle && !list[i].is_radio() {
            let first = list.remove(i);
            list.shuffle(&mut rand::rng());
            list.insert(0, first);
            self.queue = list;
            self.qpos = 0;
        } else {
            self.queue = list;
            self.qpos = i;
        }
        self.start();
    }

    fn shuffle_play(&mut self, mut list: Vec<Track>) {
        if list.is_empty() {
            return;
        }
        list.shuffle(&mut rand::rng());
        self.queue = list;
        self.qpos = 0;
        self.start();
    }

    /// Play one track now (search results, stations) without replacing the queue.
    fn play_now(&mut self, t: Track) {
        if self.current.is_none() || self.queue.is_empty() {
            self.queue = vec![t];
            self.qpos = 0;
        } else {
            self.qpos = (self.qpos + 1).min(self.queue.len());
            self.queue.insert(self.qpos, t);
        }
        self.start();
    }

    fn start(&mut self) {
        if let Some(t) = self.queue.get(self.qpos).cloned() {
            self.play_track(t);
        }
    }

    fn play_track(&mut self, t: Track) {
        if self.engine.is_err() {
            return;
        }
        self.end_fade();
        if self.current.as_ref().is_some_and(|c| c.source != t.source) {
            self.remember_position();
        }
        self.play_gen += 1;
        self.lyric_line = None;
        self.buffering = false;
        self.pending_seek = None;
        let at = self.resume.take().filter(|_| self.current.as_ref().is_some_and(|c| c.source == t.source));
        let at = at.or_else(|| self.lib.positions.get(&t.key()).copied()).unwrap_or(0.0);
        if at > 0.0 && t.duration.is_some_and(|d| d >= LONG) {
            self.toast(format!("Picking up at {}", fmt_time(at)));
        }
        let Ok(engine) = &mut self.engine else { return };
        engine.filter = self.lib.settings.audio_filter(!t.is_radio());
        engine.speed = if t.is_radio() { 1.0 } else { self.lib.settings.speed as f64 };
        match &t.source {
            Source::Local(p) => engine.play(&p.display().to_string(), at),
            Source::Radio(u) => engine.play(u, 0.0),
            // already downloaded: instant. Otherwise stream while yt-dlp downloads (from the start: a pipe can't seek).
            Source::YouTube(id) => match sources::youtube_cached(id) {
                Some(path) => engine.play(&path, at),
                None if let Some((url, _)) = self.warm.remove(id).filter(|(_, at)| at.elapsed().as_secs() < 3600) => {
                    engine.play(&url, at);
                    // the address plays now; the cache copy is for replays
                    if self.prefetched.insert(id.clone()) {
                        let id = id.clone();
                        std::thread::spawn(move || sources::youtube_audio(&id));
                    }
                }
                None => match sources::youtube_stream(id) {
                    Ok(pipe) => {
                        engine.play_reader(pipe);
                        self.pending_seek = (at > 0.0).then_some(at);
                    }
                    Err(e) => {
                        engine.stop();
                        self.toast(e);
                    }
                },
            },
        }
        self.yt_fallback = false;
        self.radio_now = None;
        self.radio_polled = None;
        if !self.private {
            self.lib.played(&t);
        }
        self.session_heard = (0.0, false);
        // the starter page gives way to real picks once there's some listening to go on
        if !self.home.seeded && self.lib.recent.iter().filter(|t| !t.is_radio()).count() >= 3 {
            self.refresh_home();
        }
        if let Source::YouTube(id) = &t.source
            && self.lib.settings.skip_offtopic
            && !self.offtopic.contains_key(id)
        {
            let id = id.clone();
            self.spawn("offtopic", move || Msg::Offtopic(id.clone(), sources::offtopic(&id)));
        }
        self.current = Some(t);
        self.fetch_lyrics();
        self.prefetch_next();
        let upcoming: Vec<Track> = self.queue.iter().skip(self.qpos + 2).take(3).cloned().collect();
        self.warm_up(&upcoming);
    }

    /// Look up the audio addresses of YouTube songs you're likely to play next (the top picks, the
    /// top search results, the next in the queue, the one under the pointer), so they start at once.
    fn warm_up<'a>(&mut self, tracks: impl IntoIterator<Item = &'a Track>) {
        let fresh = |w: &HashMap<String, (String, Instant)>, id: &String| w.get(id).is_some_and(|(_, at)| at.elapsed().as_secs() < 3600);
        let ids: Vec<String> = tracks
            .into_iter()
            .filter_map(|t| match &t.source {
                Source::YouTube(id) => Some(id.clone()),
                _ => None,
            })
            .filter(|id| !fresh(&self.warm, id) && !self.warming.contains(id) && sources::youtube_cached(id).is_none())
            .take(6)
            .collect();
        // a few lookups at a time is plenty, and keeps YouTube from seeing a flood
        if ids.is_empty() || self.warming.len() >= 12 {
            return;
        }
        self.warming.extend(ids.iter().cloned());
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let found = sources::youtube_urls(&ids);
            let _ = tx.send(Msg::Warmed(ids, found));
            ctx.request_repaint();
        });
    }

    /// The picks at the top of Home, the likeliest to be clicked.
    fn warm_home(&mut self) {
        let top: Vec<Track> = self.home.shelves.first().map(|s| s.tracks.iter().take(6).cloned().collect()).unwrap_or_default();
        self.warm_up(&top);
    }

    /// Download the next YouTube song in the background so it starts instantly.
    fn prefetch_next(&mut self) {
        let Some(Source::YouTube(id)) = self.queue.get(self.qpos + 1).map(|t| t.source.clone()) else { return };
        if self.prefetched.insert(id.clone()) && sources::youtube_cached(&id).is_none() {
            std::thread::spawn(move || sources::youtube_audio(&id));
        }
    }

    /// The stream failed (YouTube refuses one now and then): retry once as a full download.
    /// A station stopped answering: look for where it moved, once per play.
    fn station_fallback(&mut self) -> bool {
        let Some(t) = self.current.clone().filter(|t| t.is_radio()) else { return false };
        let Source::Radio(dead) = t.source else { return false };
        if std::mem::replace(&mut self.yt_fallback, true) {
            return false;
        }
        self.buffering = true;
        let generation = self.play_gen;
        self.spawn("moved", move || Msg::StationMoved(generation, dead.clone(), sources::station_moved(&t.title, &dead)));
        true
    }

    fn youtube_fallback(&mut self) -> bool {
        let Some(Source::YouTube(id)) = self.current.as_ref().map(|t| t.source.clone()) else { return false };
        if self.yt_fallback {
            return false;
        }
        self.yt_fallback = true;
        self.buffering = true;
        let generation = self.play_gen;
        self.spawn("resolve", move || Msg::Resolved(generation, sources::youtube_audio(&id)));
        true
    }

    fn next(&mut self, auto: bool) {
        // skipping in the first 30 seconds says you didn't want it
        if let Some(t) = self.current.clone().filter(|t| !self.private && !auto && !t.is_radio() && self.playing() && self.position() < 30.0) {
            self.lib.skipped(&t);
        }
        if auto && self.repeat == Repeat::One {
            self.start();
        } else if self.qpos + 1 < self.queue.len() {
            self.qpos += 1;
            self.start();
        } else if self.repeat == Repeat::All && !self.queue.is_empty() {
            self.qpos = 0;
            self.start();
        } else if let Ok(e) = &mut self.engine {
            e.stop();
        }
    }

    fn prev(&mut self) {
        if self.position() > 3.0 || self.qpos == 0 {
            self.seek(0.0);
        } else {
            self.qpos -= 1;
            self.start();
        }
    }

    /// On quit: remember how far into the last song you were, so the next launch picks up there.
    fn save_position(&mut self) {
        let Ok(e) = &self.engine else { return };
        let last = self.current.as_ref().filter(|c| !c.is_radio() && self.lib.recent.first().is_some_and(|r| r.source == c.source));
        let at = match last {
            None => 0.0,
            Some(_) if e.active() => e.position(),
            Some(_) => self.resume.unwrap_or(0.0),
        };
        // a song that was ending starts over next time instead of finishing at once
        self.lib.resume = if e.duration().is_some_and(|d| at > d - 5.0) { 0.0 } else { at };
        self.remember_position();
        self.lib.save();
    }

    /// Keep the spot in a long mix or set you're leaving, to pick up there next time; forget it once it's done.
    fn remember_position(&mut self) {
        // still waiting to seek to the saved spot: the position isn't real yet
        let Some(t) = self.current.as_ref().filter(|t| !t.is_radio() && !self.private && self.pending_seek.is_none()) else { return };
        let Some(d) = self.duration().filter(|d| *d >= LONG) else { return };
        let at = self.position();
        if at > 60.0 && at < d - 60.0 {
            self.lib.positions.insert(t.key(), at);
        } else {
            self.lib.positions.remove(&t.key());
        }
        self.lib.save();
    }

    /// Jump over what shouldn't play: a resume point a stream couldn't seek to yet, or a part of a video without music.
    fn skip_tick(&mut self) {
        let Some(Source::YouTube(id)) = self.current.as_ref().map(|t| t.source.clone()) else { return };
        let pos = self.position();
        let part = self.offtopic.get(&id).filter(|_| self.lib.settings.skip_offtopic).and_then(|v| v.iter().find(|(a, b)| pos >= *a && pos < b - 1.0));
        let Some(to) = self.pending_seek.or(part.map(|p| p.1)) else { return };
        if !self.playing() {
            return;
        }
        let Ok(e) = &self.engine else { return };
        // a first-time stream can't seek until its download is in the cache; look once a second
        if !e.seekable() {
            if self.cache_checked.elapsed() < Duration::from_secs(1) {
                return;
            }
            self.cache_checked = Instant::now();
            if sources::youtube_cached(&id).is_none() {
                return;
            }
        }
        if self.pending_seek.take().is_none() {
            self.toast("Skipped a part without music");
        }
        if self.duration().is_some_and(|d| to >= d - 1.0) {
            self.next(true);
        } else {
            self.seek(to);
        }
    }

    /// Hear changed sound settings now: restart from the same spot. Piped YouTube streams change on the next song.
    fn apply_sound(&mut self) {
        let live = self.current.as_ref().is_some_and(|t| t.is_radio());
        let Ok(e) = &mut self.engine else { return };
        let (filter, speed) = (self.lib.settings.audio_filter(!live), if live { 1.0 } else { self.lib.settings.speed as f64 });
        if (filter == e.filter && speed == e.speed) || (e.active() && !e.seekable()) {
            return;
        }
        let at = if live { 0.0 } else { e.position() }; // a live stream just reconnects
        e.filter = filter;
        e.speed = speed;
        if e.active() {
            e.seek(at);
        }
    }

    /// Start the next song under the end of this one, and fade from one to the other.
    fn crossfade_tick(&mut self) {
        let (xf, vol) = (self.lib.settings.crossfade as f64, self.lib.volume);
        if let Some((old, t0)) = &self.fading {
            let k = (t0.elapsed().as_secs_f64() / xf.max(0.5)).min(1.0) as f32;
            old.set_volume(vol * (1.0 - k));
            if let Ok(e) = &self.engine {
                e.set_volume(vol * k);
            }
            if k >= 1.0 || old.ended() {
                self.end_fade();
            }
            return;
        }
        if xf <= 0.0 || !self.playing() || self.repeat == Repeat::One || self.current.as_ref().is_none_or(|t| t.is_radio()) {
            return;
        }
        let has_next = self.qpos + 1 < self.queue.len() || (self.repeat == Repeat::All && !self.queue.is_empty());
        let left = xf * self.engine.as_ref().map_or(1.0, |e| e.speed); // song seconds the fade takes at this speed
        if !has_next || !self.duration().is_some_and(|d| d > left * 3.0 && self.position() >= d - left) {
            return;
        }
        let Ok(fresh) = audio::Engine::new() else { return };
        fresh.set_volume(0.0);
        let old = std::mem::replace(&mut self.engine, Ok(fresh));
        self.next(true);
        self.fading = old.ok().map(|e| (e, Instant::now()));
    }

    fn end_fade(&mut self) {
        if let Some((mut old, _)) = self.fading.take() {
            old.stop();
        }
        if let Ok(e) = &self.engine {
            e.set_volume(self.lib.volume);
        }
    }

    fn set_speed(&mut self, v: f32) {
        self.lib.settings.speed = v;
        self.lib.save();
        self.apply_sound();
    }

    fn toggle_play(&mut self) {
        self.end_fade();
        match &self.engine {
            Ok(e) if e.active() => e.set_paused(!e.paused()),
            _ => {
                if let Some(t) = self.current.clone() {
                    self.play_track(t);
                }
            }
        }
    }

    fn seek(&mut self, t: f64) {
        self.end_fade();
        let Some(cur) = self.current.clone() else { return };
        let Ok(e) = &mut self.engine else { return };
        if e.seekable() {
            if !cur.is_radio() {
                e.seek(t);
            }
        } else if let Source::YouTube(id) = &cur.source {
            // streamed songs become seekable once the download lands in the cache
            match sources::youtube_cached(id) {
                Some(path) => e.play(&path, t.max(0.0)),
                None => self.toast("Still downloading, seeking works in a moment"),
            }
        }
    }

    /// Waiting for the first audio: a download, a stream starting up, a radio connecting.
    fn loading(&self) -> bool {
        self.buffering || (self.playing() && self.position() < 0.05)
    }

    fn playing(&self) -> bool {
        self.engine.as_ref().is_ok_and(|e| e.active() && !e.paused())
    }

    fn position(&self) -> f64 {
        match &self.engine {
            Ok(e) if e.active() => e.position(),
            _ => self.resume.unwrap_or(0.0),
        }
    }

    fn duration(&self) -> Option<f64> {
        self.engine.as_ref().ok().and_then(|e| e.duration()).or(self.current.as_ref().and_then(|t| t.duration))
    }

    fn set_view(&mut self, v: View) {
        if self.view != v {
            self.fwd.clear();
            self.back.push(std::mem::replace(&mut self.view, v));
            if self.back.len() > 50 {
                self.back.remove(0);
            }
            self.entered();
        }
    }

    /// Back (or forward) one page, like a browser.
    fn go(&mut self, forward: bool) {
        let (from, to) = if forward { (&mut self.fwd, &mut self.back) } else { (&mut self.back, &mut self.fwd) };
        let gone = |v: &View| matches!(v, View::Playlist(n) if !self.lib.playlists.contains_key(n));
        while let Some(v) = from.pop() {
            if !gone(&v) {
                to.push(std::mem::replace(&mut self.view, v));
                self.entered();
                return;
            }
        }
    }

    fn entered(&mut self) {
        self.view_since = self.ctx.input(|i| i.time);
        self.filter.clear();
        self.sort = None;
    }

    /// The search box: YouTube, stations and your own songs at once.
    fn run_search(&mut self) {
        let q = self.yt_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search_youtube();
        if !self.private {
            self.lib.searched(&q);
        }
        // a pasted link is a YouTube video or playlist, not a station name
        if !q.starts_with("http") {
            self.search_radio(q.clone(), false, format!("“{q}”"));
        }
        let lib = &self.lib;
        self.found = find_in(lib.favorites.iter().chain(lib.playlists.values().flatten()).chain(&lib.recent).chain(&self.local), &q);
        if self.view != View::YouTube {
            self.tab = Tab::Songs;
        }
        self.set_view(View::YouTube);
    }

    fn apply(&mut self, act: RowAct, list: &[Track]) {
        match act {
            RowAct::Play(i) if self.view == View::Queue => {
                self.qpos = i;
                self.start();
            }
            RowAct::Play(i) if matches!(self.view, View::YouTube | View::Radio | View::NowPlaying) || list[i].is_radio() => self.play_now(list[i].clone()),
            RowAct::Play(i) => self.play_list(list.to_vec(), i),
            RowAct::Fav(i) => {
                self.lib.toggle_fav(&list[i]);
                if !self.lib.is_fav(&list[i]) {
                    self.refresh_home(); // un-hearted: rebuild picks without it
                }
            }
            RowAct::Hide(i) => {
                self.lib.hide(&list[i]);
                self.toast("Hidden from your picks");
            }
            RowAct::HideArtist(i) => {
                self.lib.hide_artist(&list[i]);
                self.toast(format!("No more {} in your picks", list[i].artist));
            }
            RowAct::Next(i) => {
                let at = if self.current.is_some() { (self.qpos + 1).min(self.queue.len()) } else { 0 };
                self.queue.insert(at, list[i].clone());
                self.toast(format!("Playing next: {}", list[i].title));
            }
            RowAct::Enqueue(i) => {
                self.queue.push(list[i].clone());
                self.toast(format!("Added to queue: {}", list[i].title));
            }
            RowAct::AddTo(i, name) => {
                self.lib.playlists.entry(name.clone()).or_default().push(list[i].clone());
                self.lib.save();
                self.toast(format!("Added to {name}"));
            }
            RowAct::Remove(i) => match self.view.clone() {
                View::Queue => {
                    self.queue.remove(i);
                    if i < self.qpos {
                        self.qpos -= 1;
                    }
                }
                View::Playlist(name) => {
                    if let Some(p) = self.lib.playlists.get_mut(&name) {
                        p.remove(i);
                    }
                    self.lib.save();
                }
                View::Favorites => self.lib.toggle_fav(&list[i]),
                View::Recent => self.lib.forget(&list[i]),
                _ => {}
            },
        }
    }

    // ---------- per-frame logic ----------

    fn tick(&mut self, ctx: &egui::Context) {
        self.art.poll(ctx);
        if let Some(id) = ctx.data_mut(|d| d.remove_temp::<String>(egui::Id::new(WARM))) {
            self.warm_up(&[Track { title: String::new(), artist: String::new(), source: Source::YouTube(id), duration: None, art: None }]);
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Local(v) => {
                    self.busy.remove("local");
                    self.local = v;
                }
                Msg::YouTube(r) => {
                    self.busy.remove("yt");
                    match r {
                        Ok(v) => {
                            self.yt = v;
                            let top: Vec<Track> = self.yt.iter().take(6).cloned().collect();
                            self.warm_up(&top);
                        }
                        Err(e) => self.toast(e),
                    }
                }
                Msg::ToolsMissing(m) => {
                    self.busy.remove("tools");
                    self.tools_missing = m;
                }
                Msg::ToolsInstalled(r) => {
                    self.busy.remove("tools");
                    self.tools_install = None;
                    match r {
                        Ok(()) => {
                            self.tools_missing.clear();
                            self.tools_error = None;
                            self.toast("Ready to play");
                        }
                        Err(e) => {
                            self.tools_error = Some(e);
                            self.spawn("tools", || Msg::ToolsMissing(tools::missing()));
                        }
                    }
                }
                Msg::Radio(r) => {
                    self.busy.remove("radio");
                    match r {
                        Ok(v) => {
                            // every logo starts loading now, not only once its card scrolls into view
                            for t in &v {
                                self.art.get(t);
                            }
                            self.radios = v;
                        }
                        Err(e) => self.toast(format!("Radio directory unreachable: {e}")),
                    }
                }
                Msg::RadioCached(label, list) => {
                    self.busy.remove("radio-cached");
                    // only while the fresh list is still on its way, and still the one asked for
                    if let Some(v) = list.filter(|_| self.busy.contains("radio") && self.radio_label == label) {
                        for t in &v {
                            self.art.get(t);
                        }
                        self.radios = v;
                    }
                }
                Msg::Warmed(asked, found) => {
                    for id in &asked {
                        self.warming.remove(id);
                    }
                    for (id, url) in found {
                        self.warm.insert(id, (url, Instant::now()));
                    }
                }
                Msg::Resolved(generation, r) => {
                    self.busy.remove("resolve");
                    if generation == self.play_gen {
                        self.buffering = false;
                        match (r, &mut self.engine) {
                            (Ok(path), Ok(e)) => e.play(&path, 0.0),
                            (Err(e), _) => self.toast(format!("YouTube: {e}")),
                            _ => {}
                        }
                    }
                }
                Msg::Offtopic(id, parts) => {
                    self.busy.remove("offtopic");
                    self.offtopic.insert(id, parts);
                }
                Msg::Lyrics(k, r) => {
                    self.busy.remove("lyrics");
                    self.lyrics.insert(k, r);
                }
                Msg::UpdateChecked(quiet, r) => {
                    self.busy.remove("update");
                    self.update = match r {
                        Ok(Some(rel)) => {
                            self.toast(format!("Sonavelt {} is available. Update it from Settings", rel.version));
                            Update::Available(rel)
                        }
                        Ok(None) => Update::UpToDate,
                        Err(_) if quiet => Update::Idle, // offline at launch: say nothing
                        Err(e) => Update::Failed(e),
                    };
                }
                Msg::UpdateInstalled(r) => {
                    self.busy.remove("update");
                    self.update = match r {
                        Ok(v) => Update::Ready(v),
                        Err(e) => Update::Failed(e),
                    };
                }
                Msg::Home(home) => {
                    let seen = &mut self.lib.feedback.impressions;
                    // a pick counts as shown once per half hour, however often Home is reopened
                    let shown_lately: HashSet<String> =
                        if self.home.newer_than(1800) { self.home.shelves.iter().flat_map(|s| &s.tracks).map(Track::key).collect() } else { HashSet::new() };
                    for t in home.shelves.iter().flat_map(|s| &s.tracks).filter(|t| !shown_lately.contains(&t.key())) {
                        *seen.entry(t.key()).or_default() += 1;
                    }
                    if seen.len() > 3000 {
                        seen.retain(|_, n| *n > 1);
                    }
                    self.lib.save();
                    self.busy.remove("home");
                    home.save();
                    self.home = home;
                    self.warm_home();
                }
                Msg::HeardFound(song, found, fav) => {
                    self.busy.remove("heard");
                    match found {
                        Some(t) if fav => {
                            if !self.lib.is_fav(&t) {
                                self.lib.toggle_fav(&t);
                            }
                            self.toast(format!("Added to favorites: {}", t.title));
                        }
                        Some(t) => self.play_now(t),
                        None => self.toast(format!("Couldn't find {song} on YouTube")),
                    }
                }
                Msg::Imported(title, tracks) => {
                    self.busy.remove("import");
                    let base = title.unwrap_or_else(|| "YouTube playlist".into());
                    let name = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} {n}") }).find(|n| !self.lib.playlists.contains_key(n)).unwrap();
                    self.toast(format!("Saved {} songs to {name}", tracks.len()));
                    self.lib.playlists.insert(name.clone(), tracks);
                    self.lib.save();
                    self.set_view(View::Playlist(name));
                }
                Msg::StationMoved(generation, dead, found) => {
                    self.busy.remove("moved");
                    self.buffering = false;
                    match found.filter(|_| generation == self.play_gen) {
                        Some(new) => {
                            // fix it everywhere it's saved, so it keeps working
                            let old = Source::Radio(dead);
                            for t in [&mut self.lib.favorites, &mut self.lib.recent].into_iter().chain(self.lib.playlists.values_mut()).flatten() {
                                if t.source == old {
                                    t.source = new.source.clone();
                                    t.art = t.art.take().or(new.art.clone());
                                }
                            }
                            self.lib.save();
                            let mut t = self.current.clone().unwrap_or(new.clone());
                            t.source = new.source;
                            self.play_track(t);
                            self.yt_fallback = true; // one move per play
                        }
                        None if generation == self.play_gen => self.toast("This station is offline right now"),
                        None => {}
                    }
                }
                Msg::RadioNow(generation, now) => {
                    self.busy.remove("icy");
                    // keep the last known song when one poll comes back empty
                    if generation == self.play_gen && now.is_some() && now != self.radio_now {
                        if let (Some(song), Some(station), false) = (&now, &self.current, self.private) {
                            self.lib.radio_songs.insert(0, (station.key(), song.clone()));
                            self.lib.radio_songs.truncate(200);
                        }
                        self.radio_now = now;
                    }
                }
            }
        }

        let now = ctx.input(|i| i.time);
        let dt = ((now - self.last_time) as f32).clamp(0.0, 0.1);
        // wall clock, not the UI clock: this also runs with the window closed
        let heard = self.listen_clock.elapsed().as_secs_f64().min(1.0);
        self.listen_clock = Instant::now();
        if let Some(t) = self.current.as_ref().filter(|_| !self.private && self.engine.as_ref().is_ok_and(|e| e.active() && !e.paused())) {
            *self.lib.listened.entry(t.key()).or_default() += heard;
            // a play counts after 30 s, or half of a shorter song; a quick test listen doesn't
            self.session_heard.0 += heard;
            let needed = t.duration.map_or(30.0, |d| (d / 2.0).min(30.0));
            if !self.session_heard.1 && self.session_heard.0 >= needed {
                self.session_heard.1 = true;
                let t = t.clone();
                self.lib.listened_to(&t);
            }
        }
        self.last_time = now;

        if let Ok(e) = &mut self.engine {
            if let Some(err) = e.take_error() {
                e.stop();
                if !self.youtube_fallback() && !self.station_fallback() {
                    self.toast(format!("Can't play: {err}"));
                }
            } else if e.ended() {
                self.next(true);
            }
        }
        self.skip_tick();
        self.crossfade_tick();
        if self.sleep_at.is_some_and(|t| Instant::now() >= t) {
            self.sleep_at = None;
            if let Ok(e) = &self.engine {
                e.set_paused(true);
            }
            self.toast("Sleep timer paused playback");
        }

        let playing = self.playing();
        let rms = self.engine.as_ref().ok().filter(|_| playing).map(|e| e.levels().iter().sum::<f32>() / 2.0).unwrap_or(0.0);
        let target = if self.lib.settings.beat { ((20.0 * rms.max(1e-5).log10() + 36.0) / 30.0).clamp(0.0, 1.0) } else { 0.0 };
        self.level += (target - self.level) * (1.0 - (-dt / 0.08).exp());

        let cur = self.current.clone();
        let palette = self.lib.settings.palette;
        let (grid, accent) = match cur.as_ref().and_then(|t| self.art.get(t)) {
            Some(a) if palette == Palette::Artwork => (a.grid, a.accent),
            _ => viz::palette(palette),
        };
        self.aura.update(&grid, accent, dt);
        self.tray_tick();
        self.poll_radio_now();
        self.mpris_tick();
        // the aura drifts continuously; when idle it only needs a few frames a second
        if playing || self.buffering {
            ctx.request_repaint();
        } else {
            let ms = if self.lib.settings.motion { 66 } else { 500 };
            ctx.request_repaint_after(std::time::Duration::from_millis(ms));
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::K)) {
            ctx.memory_mut(|m| m.request_focus(egui::Id::new(SEARCH)));
        }
        // the mouse's side buttons and Alt + arrows move through pages, like a browser
        let (back, fwd) = ctx.input(|i| {
            let alt = |k| i.modifiers.alt && i.key_pressed(k);
            (
                i.pointer.button_pressed(egui::PointerButton::Extra1) || alt(Key::ArrowLeft),
                i.pointer.button_pressed(egui::PointerButton::Extra2) || alt(Key::ArrowRight),
            )
        });
        if back || fwd {
            self.go(fwd);
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if ctx.input(|i| i.key_pressed(Key::Slash)) {
            ctx.memory_mut(|m| m.request_focus(egui::Id::new(SEARCH)));
        }
        if ctx.input(|i| i.key_pressed(Key::Q)) {
            self.panel = !self.panel;
        }
        if ctx.input(|i| i.key_pressed(Key::Questionmark)) {
            self.keys_open = !self.keys_open;
        }
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        if pressed(Key::Space) {
            self.toggle_play();
        }
        if pressed(Key::ArrowRight) {
            self.seek(self.position() + 5.0);
        }
        if pressed(Key::ArrowLeft) {
            self.seek(self.position() - 5.0);
        }
        if pressed(Key::N) {
            self.next(false);
        }
        if pressed(Key::P) {
            self.prev();
        }
        if pressed(Key::L) {
            self.set_view(View::NowPlaying);
        }
        if pressed(Key::F)
            && let Some(t) = self.current.clone()
        {
            self.lib.toggle_fav(&t);
        }
        for (k, d) in [(Key::ArrowUp, 0.05), (Key::ArrowDown, -0.05)] {
            if pressed(k) {
                self.lib.volume = (self.lib.volume + d).clamp(0.0, 1.0);
                if let Ok(e) = &self.engine {
                    e.set_volume(self.lib.volume);
                }
            }
        }
    }

    // ---------- UI ----------

    fn nav(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.add_space(4.0);
            ui.add(egui::Image::new((self.logo.id(), Vec2::splat(28.0))));
            ui.label(RichText::new("Sonavelt").font(FontId::new(26.0, serif())).color(TEXT));
        });
        ui.add_space(20.0);
        for (ic, label, v) in [
            (icon::HOUSE, "Home", View::Home),
            (icon::MAGNIFYING_GLASS, "Search", View::YouTube),
            (icon::RADIO, "Radio", View::Radio),
            (icon::FOLDER_SIMPLE, "Your files", View::Local),
        ] {
            if nav_item(ui, ic, label, None, self.view == v, None) {
                // the current picks stay up while new ones are found
                if v == View::Home && !self.home.newer_than(60) {
                    self.refresh_home();
                }
                self.set_view(v);
            }
        }
        ui.add_space(16.0);
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, HAIR));
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new("Your library").font(FontId::new(14.0, semibold())).color(TEXT2));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_btn(ui, icon::PLUS, None, 30.0).on_hover_text("New playlist").clicked() {
                    self.naming = Some(true);
                }
            });
        });
        ui.add_space(6.0);
        if self.naming.is_some() {
            self.new_playlist_button(ui);
            ui.add_space(4.0);
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let fav = (icon::HEART, FAVORITES_TILE);
            if lib_item(ui, &mut self.art, fav, None, "Favorites", &format!("{} songs", self.lib.favorites.len()), self.view == View::Favorites) {
                self.set_view(View::Favorites);
            }
            let names: Vec<(String, Option<Track>, usize)> = self.lib.playlists.iter().map(|(k, v)| (k.clone(), v.first().cloned(), v.len())).collect();
            for (name, first, n) in names {
                let v = View::Playlist(name.clone());
                let meta = format!("Playlist · {n} {}", if n == 1 { "song" } else { "songs" });
                if lib_item(ui, &mut self.art, (icon::PLAYLIST, white(24)), first.as_ref(), &name, &meta, self.view == v) {
                    self.set_view(v);
                }
            }
            for (ic, label, meta, v) in [
                (icon::CLOCK_COUNTER_CLOCKWISE, "Recently played", "History", View::Recent),
                (icon::BROADCAST, "Heard on radio", "From the radio", View::Heard),
            ] {
                if lib_item(ui, &mut self.art, (ic, white(24)), None, label, meta, self.view == v) {
                    self.set_view(v);
                }
            }
        });
    }

    /// The name field the + in Your library opens: Enter creates the playlist and opens it,
    /// Esc or an empty name cancels.
    fn new_playlist_button(&mut self, ui: &mut Ui) {
        let Some(first) = self.naming else { return };
        ui.add_space(2.0);
        let r = ui.add(input(&mut self.new_playlist, "Name it, then press Enter", f32::INFINITY, 14.0));
        if first {
            r.request_focus();
            self.naming = Some(false);
        }
        if r.lost_focus() {
            let name = std::mem::take(&mut self.new_playlist).trim().to_string();
            self.naming = None;
            if !name.is_empty() && !ui.input(|i| i.key_pressed(Key::Escape)) {
                self.lib.playlists.entry(name.clone()).or_default();
                self.lib.save();
                self.set_view(View::Playlist(name));
            }
        }
    }

    fn dock(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        let p = ui.painter();
        p.rect_filled(full, 0, black(150));
        p.hline(full.x_range(), full.top(), Stroke::new(1.0, HAIR));
        let inner = full.shrink2(vec2(16.0, 12.0));
        let left = Rect::from_min_size(inner.min, vec2(280.0, inner.height()));
        let right = Rect::from_min_max(pos2(inner.right() - 280.0, inner.top()), inner.max);
        // equal sides keep the controls in the middle of the window; a seek bar wider than this is hard to aim
        let half = ((right.left() - left.right()) / 2.0 - 24.0).min(360.0);
        let mid = inner.center().x;
        let center = Rect::from_min_max(pos2(mid - half, inner.top() - 3.0), pos2(mid + half, inner.bottom()));
        let accent = self.aura.accent;

        ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
            ui.horizontal_centered(|ui| {
                let Some(t) = self.current.clone() else {
                    ui.label(RichText::new("Nothing playing").color(MUTED));
                    return;
                };
                let (r, resp) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::click());
                art_img(ui.painter(), &mut self.art, &t, r, 10);
                if resp.on_hover_text("Open Now playing").clicked() {
                    self.set_view(View::NowPlaying);
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.set_width(164.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(9.0);
                    let (title, artist) = shown(&t);
                    ui.add(egui::Label::new(RichText::new(title).font(FontId::new(14.0, semibold())).color(TEXT)).truncate());
                    let sub = if t.is_radio() { self.radio_now.as_deref().unwrap_or(&artist) } else { &artist };
                    ui.add(egui::Label::new(RichText::new(sub).size(13.0).color(TEXT2)).truncate());
                });
                let fav = self.lib.is_fav(&t);
                if heart_btn(ui, fav).on_hover_text("Favorite  F").clicked() {
                    self.lib.toggle_fav(&t);
                }
            });
        });

        ui.scope_builder(egui::UiBuilder::new().max_rect(center), |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    let w = 4.0 * 32.0 + 44.0 + 4.0 * 12.0;
                    ui.add_space((ui.available_width() - w) / 2.0);
                    if icon_btn(ui, icon::SHUFFLE, self.shuffle.then_some(accent), 32.0).on_hover_text("Shuffle").clicked() {
                        self.shuffle = !self.shuffle;
                        if self.shuffle && self.qpos + 1 < self.queue.len() {
                            self.queue[self.qpos + 1..].shuffle(&mut rand::rng());
                        }
                    }
                    if icon_btn(ui, icon::SKIP_BACK, None, 32.0).on_hover_text("Previous  P").clicked() {
                        self.prev();
                    }
                    if play_btn(ui, self.playing(), self.loading()).clicked() {
                        self.toggle_play();
                    }
                    if icon_btn(ui, icon::SKIP_FORWARD, None, 32.0).on_hover_text("Next  N").clicked() {
                        self.next(false);
                    }
                    let (ic, tip) = match self.repeat {
                        Repeat::Off => (icon::REPEAT, "Repeat off"),
                        Repeat::All => (icon::REPEAT, "Repeat all"),
                        Repeat::One => (icon::REPEAT_ONCE, "Repeat one"),
                    };
                    if icon_btn(ui, ic, (self.repeat != Repeat::Off).then_some(accent), 32.0).on_hover_text(tip).clicked() {
                        self.repeat = match self.repeat {
                            Repeat::Off => Repeat::All,
                            Repeat::All => Repeat::One,
                            Repeat::One => Repeat::Off,
                        };
                    }
                });
                let (pos, dur) = (self.position(), self.duration());
                let live = self.current.as_ref().is_some_and(|t| t.is_radio());
                if live {
                    // a stream has no length or position worth showing: just say it's live, centered under the controls
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
                    let p = ui.painter();
                    let label = p.layout_no_wrap("Live".into(), FontId::proportional(12.0), TEXT2);
                    let x = r.center().x - (label.size().x + 11.0) / 2.0;
                    p.circle_filled(pos2(x + 3.5, r.center().y), 3.5, accent);
                    p.galley(pos2(x + 11.0, r.center().y - label.size().y / 2.0), label, TEXT2);
                } else {
                    ui.horizontal(|ui| {
                        let mono = |s: String| RichText::new(s).font(FontId::monospace(11.0)).color(MUTED);
                        let left = if self.buffering { "--:--".into() } else { fmt_time(pos) };
                        ui.add_sized([40.0, 16.0], egui::Label::new(mono(left)));
                        let w = ui.available_width() - 48.0;
                        if let Some(f) = slider(ui, w, dur.map(|d| (pos / d) as f32).unwrap_or(0.0), false, accent)
                            && let Some(d) = dur
                        {
                            self.seek(f as f64 * d);
                        }
                        let right = if self.buffering { "loading".into() } else { dur.map(fmt_time).unwrap_or("--:--".into()) };
                        ui.add_sized([40.0, 16.0], egui::Label::new(mono(right)));
                    });
                }
            });
        });

        ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let before = self.lib.volume;
                if let Some(v) = slider(ui, 92.0, self.lib.volume, true, TEXT) {
                    self.lib.volume = v;
                    if let Ok(e) = &self.engine {
                        e.set_volume(v);
                    }
                }
                // saved once the drag ends, not on every frame of it
                let id = egui::Id::new("volume-moved");
                if self.lib.volume != before {
                    ui.data_mut(|d| d.insert_temp(id, true));
                }
                if ui.input(|i| i.pointer.any_released()) && ui.data_mut(|d| d.remove_temp::<bool>(id)).is_some() {
                    self.lib.save();
                }
                ui.add_space(4.0);
                ui.label(RichText::new(if self.lib.volume == 0.0 { icon::SPEAKER_X } else { icon::SPEAKER_HIGH }).size(18.0).color(TEXT2));
                ui.add_space(8.0);
                let tip = self
                    .sleep_at
                    .map(|t| format!("Pausing in {} min", t.saturating_duration_since(Instant::now()).as_secs() / 60 + 1))
                    .unwrap_or("Sleep timer".into());
                let resp = icon_btn(ui, icon::MOON, self.sleep_at.is_some().then_some(accent), 32.0).on_hover_text(tip);
                egui::Popup::menu(&resp).show(|ui| {
                    ui.label(RichText::new("Pause after").size(12.0).color(MUTED));
                    for m in [15, 30, 45, 60, 90] {
                        if ui.button(format!("{m} min")).clicked() {
                            self.sleep_at = Some(Instant::now() + Duration::from_secs(m * 60));
                            self.toast(format!("Pausing in {m} min"));
                        }
                    }
                    if self.sleep_at.is_some() && ui.button("Turn off").clicked() {
                        self.sleep_at = None;
                    }
                });
                let tip = if self.private { "Private session is on: nothing you play is remembered" } else { "Private session" };
                if icon_btn(ui, icon::EYE_SLASH, self.private.then_some(accent), 32.0).on_hover_text(tip).clicked() {
                    self.private = !self.private;
                    self.toast(if self.private { "Private session on. Nothing you play is remembered" } else { "Private session off" });
                }
                if icon_btn(ui, icon::QUEUE, self.panel.then_some(accent), 32.0).on_hover_text("Queue  Q").clicked() {
                    self.panel = !self.panel;
                }
                // radio can't change speed, and the lyrics button only shows when there are lyrics to open
                let live = self.current.as_ref().is_none_or(|t| t.is_radio());
                let speed = self.lib.settings.speed;
                if !live {
                    let resp = icon_btn(ui, icon::GAUGE, (speed != 1.0).then_some(accent), 32.0).on_hover_text(format!("Speed  {speed}×"));
                    egui::Popup::menu(&resp).show(|ui| {
                        ui.label(RichText::new("Speed").size(12.0).color(MUTED));
                        for v in [0.75, 1.0, 1.25, 1.5, 2.0] {
                            let label = if v == speed { format!("{v}×  {}", icon::CHECK) } else { format!("{v}×") };
                            if ui.button(label).clicked() {
                                self.set_speed(v);
                            }
                        }
                    });
                }
                let has_lyrics = !live && self.current.as_ref().is_some_and(|t| matches!(self.lyrics.get(&t.key()), Some(Ok(_))));
                let np = self.view == View::NowPlaying;
                if has_lyrics && icon_btn(ui, icon::MICROPHONE_STAGE, np.then_some(accent), 32.0).on_hover_text("Lyrics  L").clicked() {
                    if np { self.go(false) } else { self.set_view(View::NowPlaying) }
                }
            });
        });
    }

    fn lyrics(&mut self, ui: &mut Ui) {
        let Some(t) = self.current.clone() else { return };
        let offset = *self.lib.lyric_offsets.get(&t.key()).unwrap_or(&0.0);
        let pos = self.position() + 0.3 - offset;
        let mut seek = None;
        let mut nudge = 0.0;
        match self.lyrics.get(&t.key()) {
            None | Some(Err(_)) => {}
            Some(Ok(l)) => {
                if l.synced {
                    // lyrics files are often a little early or late: shift them per song
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if icon_btn(ui, icon::PLUS, None, 28.0).on_hover_text("Show lyrics later").clicked() {
                                nudge = 0.5;
                            }
                            let label = if offset == 0.0 {
                                RichText::new("Lyrics timing").size(12.0)
                            } else {
                                RichText::new(format!("{offset:+.1} s")).font(FontId::monospace(12.0))
                            };
                            ui.label(label.color(MUTED));
                            if icon_btn(ui, icon::MINUS, None, 28.0).on_hover_text("Show lyrics earlier").clicked() {
                                nudge = -0.5;
                            }
                        });
                    });
                }
                let cur = l.synced.then(|| l.lines.iter().rposition(|(ts, _)| *ts <= pos)).flatten();
                let changed = cur != self.lyric_line;
                self.lyric_line = cur;
                egui::ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 14.0;
                    ui.add_space(ui.available_height() * 0.35);
                    for (i, (ts, line)) in l.lines.iter().enumerate() {
                        if line.is_empty() {
                            ui.add_space(12.0);
                            continue;
                        }
                        let col = match cur {
                            Some(c) if c == i => TEXT,
                            Some(c) if i < c => white(70),
                            _ if l.synced => white(110),
                            _ => TEXT2,
                        };
                        let rich = RichText::new(line).font(FontId::new(if l.synced { 32.0 } else { 26.0 }, serif())).color(col);
                        let r = ui.add(egui::Label::new(rich).wrap().sense(if l.synced { Sense::click() } else { Sense::hover() }));
                        if l.synced && r.clicked() {
                            seek = Some(*ts + offset);
                        }
                        if l.synced && r.hovered() && Some(i) != cur {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if Some(i) == cur && changed {
                            r.scroll_to_me_animation(Some(Align::Center), egui::style::ScrollAnimation::duration(0.5));
                        }
                    }
                    ui.add_space(ui.available_height() * 0.4 + 240.0);
                });
            }
        }
        if nudge != 0.0 {
            let next = ((offset + nudge) * 2.0).round() / 2.0;
            if next == 0.0 {
                self.lib.lyric_offsets.remove(&t.key());
            } else {
                self.lib.lyric_offsets.insert(t.key(), next);
            }
            self.lib.save();
        }
        if let Some(ts) = seek {
            self.seek(ts);
        }
    }

    fn header(&self, ui: &mut Ui, title: &str, meta: &str) {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(title).font(FontId::new(34.0, semibold())).color(TEXT));
        if !meta.is_empty() {
            ui.label(RichText::new(meta).size(13.0).color(TEXT2));
        }
        ui.add_space(24.0);
    }

    /// A collection's header: its cover, what kind it is, its name and size.
    fn cover_header(&mut self, ui: &mut Ui, tile: (&str, Color32), cover: Option<Track>, kind: &str, title: &str, meta: &str) {
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(132.0), Sense::hover());
            let p = ui.painter();
            match &cover {
                Some(t) => art_img(p, &mut self.art, t, r, 10),
                None => {
                    p.rect_filled(r, 10, tile.1);
                    p.text(r.center(), egui::Align2::CENTER_CENTER, tile.0, FontId::proportional(44.0), TEXT);
                }
            }
            ui.add_space(16.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add_space(22.0);
                ui.label(RichText::new(kind).size(13.0).color(TEXT2));
                ui.add(egui::Label::new(RichText::new(title).font(FontId::new(40.0, semibold())).color(TEXT)).truncate());
                if !meta.is_empty() {
                    ui.label(RichText::new(meta).size(13.0).color(TEXT2));
                }
            });
        });
        ui.add_space(20.0);
    }

    fn list(&mut self, ui: &mut Ui, which: View) {
        // borrowed field by field, not copied: this runs every frame, and Your files can hold thousands of songs
        let all = track_source(&which, &self.local, &self.yt, &self.radios, &self.lib, &self.queue, &self.home, &self.found);
        let shown: Vec<Track>;
        let list = if which == View::Radio {
            let blocked = &self.lib.feedback.hidden_genres;
            shown = all.iter().filter(|t| !blocked.iter().any(|g| library::in_genre(t, g))).cloned().collect();
            &shown[..]
        } else {
            all
        };
        if list.is_empty() {
            let msg = match which {
                View::Local => "No audio files in this folder yet",
                View::Favorites => "Tap the heart on any song to keep it here",
                View::Recent => "Songs you play will show up here",
                View::Queue => "The queue is empty",
                View::Playlist(_) => "Empty for now. Use Add songs, or right-click any song elsewhere",
                _ => "Nothing here yet",
            };
            ui.add_space(24.0);
            ui.label(RichText::new(msg).size(15.0).color(MUTED));
            return;
        }
        let f = self.filter.to_lowercase();
        let mut idx: Vec<usize> =
            (0..list.len()).filter(|&i| f.is_empty() || format!("{} {}", list[i].title, list[i].artist).to_lowercase().contains(&f)).collect();
        let grid = matches!(which, View::YouTube | View::Radio);
        if !grid && which != View::Queue {
            self.sort = column_header(ui, self.sort);
            if let Some((col, asc)) = self.sort {
                sort_idx(list, &mut idx, col, asc);
            }
        }
        let removable = matches!(which, View::Queue | View::Playlist(_) | View::Favorites | View::Recent);
        let playing_idx = (which == View::Queue && self.current.is_some()).then_some(self.qpos);
        let names: Vec<String> = self.lib.playlists.keys().cloned().collect();
        let row = RowCtx {
            lib: &self.lib,
            current: self.current.as_ref(),
            playing_idx,
            names: &names,
            removable,
            suggested: matches!(which, View::Mix(_)),
            why: None,
            playing: self.playing(),
            level: self.level,
            accent: self.aura.accent,
        };
        let act = if grid { card_grid(ui, list, &row, &mut self.art, which == View::Radio) } else { track_list(ui, list, &idx, &row, &mut self.art) };
        // sorted or filtered: Next follows the order on screen
        let reordered = !grid && which != View::Queue && (self.sort.is_some() || idx.len() != list.len());
        match act {
            Some(RowAct::Play(i)) if reordered => {
                let shown: Vec<Track> = idx.iter().map(|&j| list[j].clone()).collect();
                let at = idx.iter().position(|&j| j == i).unwrap_or(0);
                self.apply(RowAct::Play(at), &shown);
            }
            Some(act) => {
                let list = list.to_vec();
                self.apply(act, &list);
            }
            None => {}
        }
    }

    /// Play and Shuffle for a view's songs, copied only when one is clicked (a library can be thousands).
    fn play_buttons(&mut self, ui: &mut Ui, which: View) -> egui::Response {
        let accent = self.aura.accent;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let songs = |app: &Self| track_source(&which, &app.local, &app.yt, &app.radios, &app.lib, &app.queue, &app.home, &app.found).to_vec();
            if pill(ui, &format!("{}  Play", icon::PLAY), accent, INK).clicked() {
                let list = songs(self);
                if !list.is_empty() {
                    self.play_list(list, 0);
                }
            }
            if pill(ui, &format!("{}  Shuffle", icon::SHUFFLE), white(26), TEXT).clicked() {
                self.shuffle_play(songs(self));
            }
        })
        .response
    }

    fn now_playing(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        // on wide windows, keep the cover and the lyrics together instead of leaving half the window empty
        let w = full.width().min(1280.0);
        let avail = Rect::from_min_size(pos2(full.center().x - w / 2.0, full.top()), vec2(w, full.height()));
        let size = (avail.height() * 0.6).min(avail.width() * 0.4).clamp(220.0, 440.0);
        let cover = Rect::from_min_size(avail.min + vec2(0.0, 8.0), Vec2::splat(size));
        let cur = self.current.clone();
        let p = ui.painter().clone();
        p.add(egui::Shadow { offset: [0, 24], blur: 64, spread: 0, color: black(140) }.as_shape(cover, 18));
        match &cur {
            Some(t) => match self.art.get_hi(t) {
                Some(a) => draw_art(&p, a, cover, 18),
                None if t.is_radio() => viz::station_cover(&p, cover, &t.key(), &t.title, 18),
                None => viz::fallback_cover(&p, cover, &t.key(), &t.title, 18),
            },
            None => {
                p.rect_filled(cover, 18, white(10));
                p.text(cover.center(), egui::Align2::CENTER_CENTER, icon::VINYL_RECORD, FontId::proportional(size * 0.22), white(60));
            }
        }
        // beat: a thin accent ring that breathes with the level
        if cur.is_some() && self.playing() {
            p.rect_stroke(
                cover.expand(6.0 + 4.0 * self.level),
                22,
                Stroke::new(1.5, self.aura.accent.gamma_multiply(0.25 + 0.5 * self.level)),
                egui::StrokeKind::Outside,
            );
        }

        let info = Rect::from_min_max(pos2(cover.left(), cover.bottom() + 28.0), pos2(cover.right(), avail.bottom()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(info), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            match &cur {
                Some(t) => {
                    let (title, artist) = shown(t);
                    let mut job = egui::text::LayoutJob::single_section(title, egui::TextFormat::simple(FontId::new(40.0, serif()), TEXT));
                    job.wrap = egui::text::TextWrapping { max_width: info.width(), max_rows: 3, break_anywhere: false, overflow_character: Some('…') };
                    ui.add(egui::Label::new(job));
                    ui.label(RichText::new(artist).size(16.0).color(TEXT2));
                    if let Some(now) = self.radio_now.clone().filter(|_| t.is_radio()) {
                        ui.add_space(16.0);
                        ui.label(RichText::new("On air").font(FontId::monospace(12.0)).color(MUTED));
                        ui.add(egui::Label::new(RichText::new(&now).font(FontId::new(18.0, semibold())).color(TEXT)).wrap());
                        ui.add_space(8.0);
                        if pill(ui, &format!("{}  Find on YouTube", icon::YOUTUBE_LOGO), white(26), TEXT).clicked() {
                            self.yt_query = now;
                            self.search_youtube();
                            self.set_view(View::YouTube);
                        }
                    }
                }
                None => {
                    ui.label(RichText::new("Nothing playing").font(FontId::new(40.0, serif())).color(TEXT));
                    ui.label(RichText::new("Find something on YouTube, the radio or in your files").size(16.0).color(TEXT2));
                }
            }
        });

        let col = Rect::from_min_max(pos2(cover.right() + 64.0, avail.top()), avail.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(col), |ui| {
            if cur.is_none() {
                ui.label(RichText::new("Recently played").font(FontId::new(15.0, semibold())).color(TEXT2));
                ui.add_space(12.0);
                self.list(ui, View::NowPlaying);
                return;
            }
            // no lyrics (radio, not found, still searching): no tabs, the spectrum fills the column
            let has_lyrics = cur.as_ref().is_some_and(|t| matches!(self.lyrics.get(&t.key()), Some(Ok(_))));
            if !has_lyrics {
                self.no_lyrics(ui);
                return;
            }
            self.lyrics(ui);
        });
    }

    /// Back and forward, the search box, and Settings, above every page.
    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (ic, forward, tip) in [(icon::CARET_LEFT, false, "Back  Alt ←"), (icon::CARET_RIGHT, true, "Forward  Alt →")] {
                let can = if forward { !self.fwd.is_empty() } else { !self.back.is_empty() };
                if ui.add_enabled_ui(can, |ui| icon_btn(ui, ic, None, 36.0)).inner.on_hover_text(tip).clicked() {
                    self.go(forward);
                }
            }
            ui.add_space(12.0);
            let hint = format!("{}  Search songs, stations and your files", icon::MAGNIFYING_GLASS);
            let w = (ui.available_width() - 60.0).min(480.0);
            let r = ui.add(input(&mut self.yt_query, &hint, w, 14.0).id(egui::Id::new(SEARCH)));
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                self.run_search();
            }
            if r.has_focus() || self.yt_query.is_empty() {
                let at = r.rect.right_center() - vec2(14.0, 0.0);
                ui.painter().text(at, egui::Align2::RIGHT_CENTER, "Ctrl K", FontId::monospace(11.0), MUTED);
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let update = matches!(self.update, Update::Available(_) | Update::Ready(_));
                let r = icon_btn(ui, icon::GEAR_SIX, (self.view == View::Settings).then_some(TEXT), 36.0);
                if update {
                    ui.painter().circle_filled(r.rect.right_top() + vec2(-8.0, 8.0), 4.0, self.aura.accent);
                }
                if r.on_hover_text(if update { "Settings: an update is ready" } else { "Settings" }).clicked() {
                    self.set_view(View::Settings);
                }
            });
        });
        ui.add_space(20.0);
    }

    /// The queue beside the page: what's playing, then what's next. Drag to reorder.
    fn queue_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Queue").font(FontId::new(18.0, semibold())).color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_btn(ui, icon::X, None, 32.0).on_hover_text("Close").clicked() {
                    self.panel = false;
                }
                if self.qpos + 1 < self.queue.len() && icon_btn(ui, icon::BROOM, None, 32.0).on_hover_text("Clear what's next").clicked() {
                    self.queue.truncate(self.qpos + 1);
                }
            });
        });
        ui.add_space(12.0);
        let (mut play, mut remove, mut moved) = (None, None, None);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(t) = self.current.clone() {
                ui.label(RichText::new("Now playing").size(12.0).color(MUTED));
                ui.add_space(6.0);
                queue_row(ui, &mut self.art, &t, Some(self.aura.accent));
                ui.add_space(16.0);
            }
            let next = self.qpos + 1..self.queue.len();
            ui.label(RichText::new(if next.is_empty() { "Nothing next. Right-click a song to add it" } else { "Next up" }).size(12.0).color(MUTED));
            ui.add_space(6.0);
            for i in next {
                let t = self.queue[i].clone();
                let resp = queue_row(ui, &mut self.art, &t, None);
                resp.dnd_set_drag_payload(i);
                if let Some(from) = resp.dnd_hover_payload::<usize>().filter(|f| **f != i) {
                    let y = if *from < i { resp.rect.bottom() } else { resp.rect.top() };
                    ui.painter().hline(resp.rect.x_range(), y, Stroke::new(2.0, self.aura.accent));
                }
                if let Some(from) = resp.dnd_release_payload::<usize>() {
                    moved = Some((*from, i));
                }
                let x = Rect::from_center_size(resp.rect.right_center() - vec2(20.0, 0.0), Vec2::splat(28.0));
                if resp.hovered() {
                    ui.painter().text(x.center(), egui::Align2::CENTER_CENTER, icon::X, FontId::proportional(15.0), TEXT2);
                }
                if resp.clicked() {
                    if resp.interact_pointer_pos().is_some_and(|p| x.contains(p)) { remove = Some(i) } else { play = Some(i) }
                }
            }
        });
        if let Some((from, to)) = moved {
            let t = self.queue.remove(from);
            self.queue.insert(to, t);
        } else if let Some(i) = remove {
            self.queue.remove(i);
        } else if let Some(i) = play {
            self.qpos = i;
            self.start();
        }
    }

    fn central(&mut self, ui: &mut Ui) {
        self.top_bar(ui);
        let now = ui.input(|i| i.time);
        // a short fade: long enough to see the page change, short enough not to feel slow
        let a = ease(((now - self.view_since) / 0.12).clamp(0.0, 1.0) as f32);
        if a < 1.0 {
            ui.ctx().request_repaint();
        }
        ui.set_opacity(a);

        match self.view.clone() {
            View::Home => self.home_page(ui),
            View::NowPlaying => self.now_playing(ui),
            View::Settings => self.settings(ui),
            View::Local => {
                self.cover_header(
                    ui,
                    (icon::FOLDER_SIMPLE, white(24)),
                    None,
                    "Folder",
                    "Your files",
                    &format!("{} songs · {}", self.local.len(), self.lib.music_dir),
                );
                ui.horizontal(|ui| {
                    self.play_buttons(ui, View::Local);
                    ui.add_space(12.0);
                    let r = ui.add(input(&mut self.lib.music_dir, &format!("{}  Music folder", icon::FOLDER_SIMPLE), 280.0, 14.0));
                    if ui.button("Rescan").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                        self.lib.save();
                        self.scan();
                    }
                    if self.busy.contains("local") {
                        ui.spinner();
                    }
                    filter_box(ui, &mut self.filter);
                });
                ui.add_space(20.0);
                self.list(ui, View::Local);
            }
            View::YouTube => {
                let q = self.yt_query.trim().to_string();
                self.header(ui, "Search", "");
                if q.is_empty() {
                    if self.lib.searches.is_empty() {
                        return;
                    }
                    ui.horizontal(|ui| {
                        ui.set_max_width(480.0);
                        ui.label(RichText::new("Recent searches").font(FontId::new(22.0, semibold())).color(TEXT));
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Clear").clicked() {
                                self.lib.searches.clear();
                                self.lib.save();
                            }
                        });
                    });
                    ui.add_space(8.0);
                    ui.set_max_width(480.0);
                    let mut again = None;
                    for s in &self.lib.searches {
                        if nav_item(ui, icon::CLOCK_COUNTER_CLOCKWISE, s, None, false, None) {
                            again = Some(s.clone());
                        }
                    }
                    if let Some(s) = again {
                        self.yt_query = s;
                        self.run_search();
                    }
                    return;
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (tab, label, n) in
                        [(Tab::Songs, "Songs", self.yt.len()), (Tab::Stations, "Stations", self.radios.len()), (Tab::Library, "Your library", self.found.len())]
                    {
                        let label = if n > 0 { format!("{label}  {n}") } else { label.to_string() };
                        if chip(ui, &label, self.tab == tab) {
                            self.tab = tab;
                        }
                    }
                    if self.busy.contains("yt") || self.busy.contains("resolve") || self.busy.contains("import") {
                        ui.spinner();
                    }
                    // a pasted playlist link: keep it as a Sonavelt playlist
                    if q.starts_with("http")
                        && q.contains("list=")
                        && !self.yt.is_empty()
                        && !self.busy.contains("import")
                        && pill(ui, &format!("{}  Save as playlist", icon::PLAYLIST), white(26), TEXT).clicked()
                    {
                        let (tracks, url) = (self.yt.clone(), q.clone());
                        self.spawn("import", move || Msg::Imported(sources::youtube_playlist_title(&url), tracks));
                    }
                });
                ui.add_space(24.0);
                match self.tab {
                    Tab::Songs => self.list(ui, View::YouTube),
                    Tab::Stations => self.list(ui, View::Radio),
                    Tab::Library => self.list(ui, View::Found),
                }
            }
            View::Found => self.set_view(View::YouTube),
            View::Radio => {
                self.header(ui, "Radio", &format!("{} stations", self.radios.len()));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    if chip(ui, "Our picks", self.radio_label == "Our picks") {
                        self.radios = sources::curated_radios();
                        self.radio_label = "Our picks".into();
                    }
                    if chip(ui, "Most loved", self.radio_label == "Most loved") {
                        self.search_radio(String::new(), false, "Most loved".into());
                    }
                    for g in GENRES {
                        if chip(ui, g, self.radio_label == *g) {
                            self.search_radio(g.to_string(), true, g.to_string());
                        }
                    }
                    let r = ui.add(input(&mut self.radio_query, &format!("{}  Station", icon::MAGNIFYING_GLASS), 180.0, 13.0));
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !self.radio_query.trim().is_empty() {
                        let q = self.radio_query.trim().to_string();
                        self.search_radio(q.clone(), false, format!("“{q}”"));
                    }
                    if self.busy.contains("radio") {
                        ui.spinner();
                    }
                });
                ui.add_space(28.0);
                self.list(ui, View::Radio);
            }
            View::Favorites => {
                self.cover_header(ui, (icon::HEART, FAVORITES_TILE), None, "Playlist", "Favorites", &format!("{} songs", self.lib.favorites.len()));
                ui.horizontal(|ui| {
                    self.play_buttons(ui, View::Favorites);
                    filter_box(ui, &mut self.filter);
                });
                ui.add_space(20.0);
                self.list(ui, View::Favorites);
            }
            View::Recent => {
                self.cover_header(ui, (icon::CLOCK_COUNTER_CLOCKWISE, white(24)), None, "History", "Recently played", "");
                self.list(ui, View::Recent);
            }
            View::Heard => self.heard_page(ui),
            View::Queue => {
                let meta = if self.shuffle { format!("{} tracks · shuffle on", self.queue.len()) } else { format!("{} tracks", self.queue.len()) };
                self.header(ui, "Queue", &meta);
                ui.horizontal(|ui| {
                    if ui.button("Clear upcoming").clicked() {
                        self.queue.truncate(self.qpos + 1);
                    }
                });
                ui.add_space(20.0);
                self.list(ui, View::Queue);
            }
            View::Playlist(name) => {
                let count = self.lib.playlists.get(&name).map_or(0, Vec::len);
                let first = self.lib.playlists.get(&name).and_then(|v| v.first().cloned());
                let total: f64 = self.lib.playlists.get(&name).map_or(0.0, |v| v.iter().filter_map(|t| t.duration).sum());
                let meta = if total > 0.0 { format!("{count} songs · {} min", (total / 60.0).round()) } else { format!("{count} songs") };
                self.cover_header(ui, (icon::PLAYLIST, white(24)), first, "Playlist", &name, &meta);
                ui.horizontal(|ui| {
                    self.play_buttons(ui, View::Playlist(name.clone()));
                    if pill(ui, &format!("{}  Add songs", icon::PLUS), white(26), TEXT).clicked() {
                        self.picker = Some(name.clone());
                        self.pick_query.clear();
                    }
                    if count > 0 && icon_btn(ui, icon::EXPORT, None, 40.0).on_hover_text("Export as M3U").clicked() {
                        let list = self.lib.playlists.get(&name).cloned().unwrap_or_default();
                        let dir = dirs::audio_dir().or_else(dirs::home_dir).unwrap_or_default();
                        // characters Windows doesn't allow in file names, not only path separators
                        let stem = name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "-");
                        // never overwrite a file that's already there
                        let path =
                            (1..).map(|n| dir.join(if n == 1 { format!("{stem}.m3u") } else { format!("{stem} {n}.m3u") })).find(|p| !p.exists()).unwrap();
                        match std::fs::write(&path, library::to_m3u(&list)) {
                            Ok(()) => self.toast(format!("Exported to {}", path.display())),
                            Err(e) => self.toast(format!("Couldn't export: {e}")),
                        }
                    }
                    ui.add_space(4.0);
                    if icon_btn(ui, icon::TRASH, None, 40.0).on_hover_text("Delete playlist").clicked() {
                        self.lib.playlists.remove(&name);
                        self.lib.save();
                        self.set_view(View::Favorites);
                    }
                });
                ui.add_space(20.0);
                self.list(ui, View::Playlist(name));
            }
            View::Mix(i) => {
                let Some(mix) = self.home.mixes.get(i).cloned() else { return self.set_view(View::Home) };
                self.cover_header(
                    ui,
                    (icon::SPARKLE, white(24)),
                    mix.tracks.first().cloned(),
                    "Made for you",
                    &mix.title,
                    &format!("{} songs", mix.tracks.len()),
                );
                ui.horizontal(|ui| {
                    self.play_buttons(ui, View::Mix(i));
                    if self.lib.playlists.contains_key(&mix.title) {
                        if pill(ui, &format!("{}  In your playlists", icon::CHECK), white(26), TEXT).clicked() {
                            self.set_view(View::Playlist(mix.title.clone()));
                        }
                    } else if pill(ui, &format!("{}  Save to your playlists", icon::PLUS), white(26), TEXT).clicked() {
                        self.lib.playlists.insert(mix.title.clone(), mix.tracks.clone());
                        self.lib.save();
                        self.toast(format!("Saved {} to your playlists", mix.title));
                    }
                });
                ui.add_space(20.0);
                self.list(ui, View::Mix(i));
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.keys(&ctx);
        self.paint_background(ui);
        self.picker_modal(&ctx);
        self.tools_modal(&ctx);
        if self.keys_open {
            let m = egui::Modal::new("shortcuts".into()).show(&ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new("Keyboard shortcuts").font(FontId::new(20.0, semibold())).color(TEXT));
                ui.add_space(12.0);
                for (keys, what) in SHORTCUTS {
                    ui.horizontal(|ui| {
                        ui.add_sized([110.0, 26.0], egui::Label::new(RichText::new(keys).font(FontId::monospace(12.0)).color(TEXT)).halign(Align::Min));
                        ui.label(RichText::new(what).color(TEXT2));
                    });
                }
            });
            if m.should_close() {
                self.keys_open = false;
            }
        }

        if let Err(e) = &self.engine {
            egui::Panel::top("err").frame(egui::Frame::new().fill(black(160)).inner_margin(Margin::symmetric(16, 8))).show(ui, |ui| {
                ui.label(RichText::new(format!("No audio output: {e}")).color(Color32::from_rgb(255, 120, 120)));
            });
        }
        egui::Panel::bottom("dock").resizable(false).show_separator_line(false).exact_size(88.0).frame(egui::Frame::new()).show(ui, |ui| self.dock(ui));
        // one continuous window: the sidebar and queue are set apart by a tint and a hairline, not boxes
        let side = |m: Margin| egui::Frame::new().fill(black(70)).inner_margin(m);
        egui::Panel::left("nav")
            .exact_size(264.0)
            .resizable(false)
            .show_separator_line(true)
            .frame(side(Margin { left: 12, right: 12, top: 20, bottom: 8 }))
            .show(ui, |ui| self.nav(ui));
        if self.panel {
            egui::Panel::right("queue")
                .exact_size(340.0)
                .resizable(false)
                .show_separator_line(true)
                .frame(side(Margin { left: 16, right: 8, top: 16, bottom: 8 }))
                .show(ui, |ui| self.queue_panel(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(Margin { left: 32, right: 32, top: 16, bottom: 8 }))
            .show(ui, |ui| self.central(ui));

        if let Some((msg, t0)) = self.toast.clone() {
            let age = ctx.input(|i| i.time) - t0;
            if age > 3.0 {
                self.toast = None;
            } else {
                let a = ease((age / 0.2).min(1.0).min((3.0 - age) / 0.2) as f32);
                egui::Area::new("toast".into()).anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -124.0 + (1.0 - a) * 8.0)).show(&ctx, |ui| {
                    ui.set_opacity(a);
                    egui::Frame::new()
                        .fill(Color32::from_rgb(30, 30, 34))
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(18, 10))
                        .stroke(Stroke::new(1.0, HAIR))
                        .show(ui, |ui| {
                            ui.label(RichText::new(msg).color(TEXT));
                        });
                });
                ctx.request_repaint();
            }
        }
    }
}

/// The songs a view shows, from the fields that hold them: borrowing only those leaves the rest of
/// `App` (the art cache) free to borrow mutably alongside.
#[allow(clippy::too_many_arguments)]
fn track_source<'a>(
    which: &View,
    local: &'a [Track],
    yt: &'a [Track],
    radios: &'a [Track],
    lib: &'a Library,
    queue: &'a [Track],
    home: &'a recommend::Home,
    found: &'a [Track],
) -> &'a [Track] {
    match which {
        View::Local => local,
        View::YouTube => yt,
        View::Radio => radios,
        View::Favorites => &lib.favorites,
        View::Recent | View::NowPlaying => &lib.recent,
        View::Settings | View::Home | View::Heard => &[],
        View::Queue => queue,
        View::Playlist(n) => lib.playlists.get(n).map_or(&[][..], Vec::as_slice),
        View::Mix(i) => home.mixes.get(*i).map_or(&[][..], |m| &m.tracks),
        View::Found => found,
    }
}

/// Songs whose title and artist hold every word of the query, each once, at most 200.
fn find_in<'a>(tracks: impl Iterator<Item = &'a Track>, q: &str) -> Vec<Track> {
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(String::from).collect();
    let mut seen = HashSet::new();
    tracks
        .filter(|t| {
            let text = format!("{} {}", t.title, t.artist).to_lowercase();
            words.iter().all(|w| text.contains(w.as_str()))
        })
        .filter(|t| seen.insert(t.key()))
        .take(200)
        .cloned()
        .collect()
}

// ---------- widgets ----------

struct RowCtx<'a> {
    lib: &'a Library,
    current: Option<&'a Track>,
    playing_idx: Option<usize>,
    names: &'a [String],
    removable: bool,
    /// Recommendations: the menu offers "Not interested" and "Don't recommend".
    suggested: bool,
    /// Why each pick is there (Home), shown on hover.
    why: Option<&'a HashMap<String, String>>,
    playing: bool,
    level: f32,
    accent: Color32,
}

impl RowCtx<'_> {
    fn is_current(&self, i: usize, t: &Track) -> bool {
        match self.playing_idx {
            Some(p) => p == i,
            None => self.current.is_some_and(|cur| cur.source == t.source),
        }
    }
}

/// Title and artist to show. A YouTube "AURORA - Runaway (Official Video)" by AURORAVEVO becomes
/// "Runaway" by AURORA; titles whose first part isn't the channel ("Top 40 - Nov 28") stay whole.
fn shown(t: &Track) -> (String, String) {
    if !matches!(t.source, Source::YouTube(_)) {
        return (t.title.clone(), t.artist.clone());
    }
    let artist = t.artist.trim_end_matches(" - Topic");
    // drop only notes about the upload; "(Remix)" or "(feat. X)" are part of the song
    const NOTES: &[&str] = &["official", "video", "audio", "lyrics", "lyric", "visualizer", "hd", "4k", "mv", "officiel", "clip"];
    let (mut title, mut rest) = (String::new(), t.title.as_str());
    while let Some(open) = rest.find(['(', '[']) {
        let Some(close) = rest[open..].find([')', ']']).map(|c| open + c) else { break };
        let note = rest[open + 1..close].to_lowercase().split(|ch: char| !ch.is_alphanumeric()).any(|w| NOTES.contains(&w));
        title.push_str(&rest[..if note { open } else { close + 1 }]);
        rest = &rest[close + 1..];
    }
    title.push_str(rest);
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let same = |a: &str| !a.trim().is_empty() && library::artist_key(a) == library::artist_key(artist);
    // "Artist - Song", and the other way round ("Numb – Linkin Park"), with any dash
    match [" - ", " – ", " — "].iter().find_map(|d| title.split_once(d)) {
        Some((a, song)) if same(a) && !song.trim().is_empty() => (song.trim().into(), a.trim().into()),
        Some((song, a)) if same(a) && !song.trim().is_empty() => (song.trim().into(), a.trim().into()),
        _ if title.is_empty() => (t.title.clone(), artist.into()),
        _ => (title, artist.into()),
    }
}

/// One quick tile per station network or artist: six "Sunshine Live - …" stations say less than six different things.
fn tile_group(t: &Track) -> String {
    let name = if t.is_radio() { t.title.split(" - ").next().unwrap_or_default().to_string() } else { shown(t).1 };
    if name.trim().is_empty() { t.key() } else { library::artist_key(&name) }
}

fn art_img(p: &egui::Painter, cache: &mut ArtCache, t: &Track, r: Rect, radius: u8) {
    match cache.get(t) {
        Some(a) => draw_art(p, a, r, radius),
        None if t.is_radio() => viz::station_cover(p, r, &t.key(), &t.title, radius),
        None => viz::fallback_cover(p, r, &t.key(), &t.title, radius),
    }
}

fn draw_art(p: &egui::Painter, a: &art::Art, r: Rect, radius: u8) {
    if a.small {
        // a tiny favicon stretched looks smeared: center it on a tile of its own color
        p.rect_filled(r, radius, a.grid[5].gamma_multiply(0.6));
        let side = (r.width() * 0.42).min(a.tex.size_vec2().x * 3.0);
        let icon = Rect::from_center_size(r.center(), Vec2::splat(side));
        p.add(egui::epaint::RectShape::filled(icon, (side * 0.18) as u8, Color32::WHITE).with_texture(a.tex.id(), art::cover_uv(a.aspect, icon)));
    } else {
        p.add(egui::epaint::RectShape::filled(r, radius, Color32::WHITE).with_texture(a.tex.id(), art::cover_uv(a.aspect, r)));
    }
}

fn context_menu(resp: &egui::Response, i: usize, fav: bool, c: &RowCtx, act: &mut Option<RowAct>) {
    resp.context_menu(|ui| {
        if ui.button(format!("{}  Play", icon::PLAY)).clicked() {
            *act = Some(RowAct::Play(i));
        }
        if ui.button(format!("{}  Play next", icon::SKIP_FORWARD)).clicked() {
            *act = Some(RowAct::Next(i));
        }
        if ui.button(format!("{}  Add to queue", icon::PLUS)).clicked() {
            *act = Some(RowAct::Enqueue(i));
        }
        if ui.button(format!("{}  {}", icon::HEART, if fav { "Remove from favorites" } else { "Add to favorites" })).clicked() {
            *act = Some(RowAct::Fav(i));
        }
        ui.menu_button(format!("{}  Add to playlist", icon::PLAYLIST), |ui| {
            let id = ui.id().with("new-playlist");
            let mut name = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
            let r = ui.add(input(&mut name, &format!("{}  New playlist", icon::PLUS), 200.0, 13.0));
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !name.trim().is_empty() {
                *act = Some(RowAct::AddTo(i, name.trim().to_string()));
                name.clear();
                ui.close();
            }
            ui.data_mut(|d| d.insert_temp(id, name));
            for n in c.names {
                if ui.button(n).clicked() {
                    *act = Some(RowAct::AddTo(i, n.clone()));
                }
            }
        });
        if c.removable && ui.button(format!("{}  Remove", icon::X)).clicked() {
            *act = Some(RowAct::Remove(i));
        }
        if c.suggested {
            ui.separator();
            if ui.button(format!("{}  Not interested", icon::EYE_SLASH)).clicked() {
                *act = Some(RowAct::Hide(i));
            }
            if ui.button(format!("{}  Don't recommend this artist", icon::PROHIBIT)).clicked() {
                *act = Some(RowAct::HideArtist(i));
            }
        }
    });
}

/// "#  Title  Artist ... Time": click a column to sort by it, again to reverse, a third time for the list's own order.
fn column_header(ui: &mut Ui, sort: Option<(Sort, bool)>) -> Option<(Sort, bool)> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    let mut out = sort;
    let p = ui.painter().clone();
    p.text(r.left_center() + vec2(26.0, 0.0), egui::Align2::RIGHT_CENTER, "#", FontId::proportional(13.0), MUTED);
    let cols =
        [(Sort::Title, "Title", r.left() + 98.0, false), (Sort::Artist, "Artist", r.left() + 158.0, false), (Sort::Time, icon::CLOCK, r.right() - 88.0, true)];
    for (col, label, x, right) in cols {
        let arrow = match sort {
            Some((c, true)) if c == col => icon::CARET_UP,
            Some((c, false)) if c == col => icon::CARET_DOWN,
            _ => "",
        };
        let label = if arrow.is_empty() { label.to_string() } else { format!("{label} {arrow}") };
        let g = p.layout_no_wrap(label, FontId::proportional(13.0), MUTED);
        let at = if right { pos2(x - g.size().x, r.center().y - g.size().y / 2.0) } else { pos2(x, r.center().y - g.size().y / 2.0) };
        let hit = Rect::from_min_size(at, g.size()).expand(4.0);
        let resp = ui.interact(hit, ui.id().with(("sort", col as u8)), Sense::click());
        p.galley(at, g, if resp.hovered() || sort.is_some_and(|(c, _)| c == col) { TEXT } else { MUTED });
        if resp.clicked() {
            out = match sort {
                Some((c, true)) if c == col => Some((col, false)),
                Some((c, false)) if c == col => None,
                _ => Some((col, true)),
            };
        }
    }
    p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, HAIR));
    ui.add_space(8.0);
    out
}

/// Order the shown rows by a column; songs without a length go last either way.
fn sort_idx(list: &[Track], idx: &mut [usize], col: Sort, asc: bool) {
    match col {
        Sort::Time => idx.sort_by(|&a, &b| match (list[a].duration, list[b].duration) {
            (Some(x), Some(y)) if asc => x.total_cmp(&y),
            (Some(x), Some(y)) => y.total_cmp(&x),
            (x, y) => x.is_none().cmp(&y.is_none()),
        }),
        _ => {
            let key = |i: &usize| {
                let (title, artist) = shown(&list[*i]);
                if col == Sort::Title { title } else { artist }.to_lowercase()
            };
            idx.sort_by_cached_key(key);
            if !asc {
                idx.reverse();
            }
        }
    }
}

fn track_list(ui: &mut Ui, list: &[Track], idx: &[usize], c: &RowCtx, cache: &mut ArtCache) -> Option<RowAct> {
    let mut act = None;
    let t_now = ui.input(|i| i.time) as f32;
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW_H, idx.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let first = range.start;
        for (n, &i) in idx[range].iter().enumerate() {
            let t = &list[i];
            let is_cur = c.is_current(i, t);
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
            let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
            warm_on_rest(ui, t, hover);
            let p = ui.painter();
            if is_cur {
                p.rect_filled(r, 12, SELECTED);
            } else if hover > 0.0 {
                p.rect_filled(r, 12, white((13.0 * hover) as u8));
            }
            let num = r.left_center() + vec2(26.0, 0.0);
            if is_cur {
                viz::eq(p, num - vec2(4.0, 0.0), t_now, c.level, c.playing, c.accent);
            } else if hover > 0.5 {
                p.text(num, egui::Align2::RIGHT_CENTER, icon::PLAY, FontId::proportional(15.0), TEXT);
            } else {
                p.text(num, egui::Align2::RIGHT_CENTER, format!("{}", first + n + 1), FontId::monospace(12.0), MUTED);
            }
            let thumb = Rect::from_min_size(r.min + vec2(44.0, 8.0), Vec2::splat(40.0));
            art_img(p, cache, t, thumb, 8);
            let text_w = r.width() - 240.0;
            let title_col = if is_cur { c.accent } else { TEXT };
            let (title, artist) = shown(t);
            text(p, thumb.right_top() + vec2(14.0, 1.0), &title, 15.0, title_col, text_w, semibold());
            text(p, thumb.right_top() + vec2(14.0, 21.0), &artist, 13.0, TEXT2, text_w, FontFamily::Proportional);
            if let Some(d) = t.duration {
                p.text(pos2(r.right() - 88.0, r.center().y), egui::Align2::RIGHT_CENTER, fmt_time(d), FontId::monospace(12.0), MUTED);
            }
            let fav = c.lib.is_fav(t);
            let heart = Rect::from_center_size(pos2(r.right() - 56.0, r.center().y), Vec2::splat(28.0));
            let plus = Rect::from_center_size(pos2(r.right() - 24.0, r.center().y), Vec2::splat(28.0));
            let pointer = ui.input(|i| i.pointer.hover_pos()).unwrap_or_default();
            let hl = |rect: Rect| if rect.contains(pointer) { TEXT } else { TEXT2 };
            if fav || hover > 0.0 {
                heart_icon(p, heart.center(), 17.0, fav, hl(heart).gamma_multiply(hover));
            }
            if hover > 0.0 {
                p.text(plus.center(), egui::Align2::CENTER_CENTER, icon::PLUS, FontId::proportional(17.0), hl(plus).gamma_multiply(hover));
            }
            if resp.clicked() {
                let at = resp.interact_pointer_pos().unwrap_or_default();
                act = Some(if heart.contains(at) {
                    RowAct::Fav(i)
                } else if plus.contains(at) {
                    RowAct::Enqueue(i)
                } else {
                    RowAct::Play(i)
                });
            }
            let resp = if heart.contains(pointer) {
                resp.on_hover_text(if fav { "Remove from favorites" } else { "Add to favorites" })
            } else if plus.contains(pointer) {
                resp.on_hover_text("Add to queue")
            } else {
                resp
            };
            context_menu(&resp, i, fav, c, &mut act);
        }
    });
    act
}

/// Artwork cards: 16:9 for YouTube videos, square for radio stations.
fn card_grid(ui: &mut Ui, list: &[Track], c: &RowCtx, cache: &mut ArtCache, square: bool) -> Option<RowAct> {
    let mut act = None;
    let gap = 20.0;
    let width = ui.available_width() - 12.0;
    let (cols, cw) = card_columns(width, if square { 176.0 } else { 248.0 }, gap);
    let ih = if square { cw } else { cw * 9.0 / 16.0 };
    let ch = ih + 64.0;
    let rows = list.len().div_ceil(cols);
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ch + gap, rows, |ui, range| {
        for row in range {
            let (band, _) = ui.allocate_exact_size(vec2(width, ch + gap), Sense::hover());
            for col in 0..cols {
                let i = row * cols + col;
                let Some(t) = list.get(i) else { break };
                let rect = Rect::from_min_size(band.min + vec2(col as f32 * (cw + gap), 0.0), vec2(cw, ch));
                if let Some(a) = card(ui, rect, ih, i, t, c, cache, "grid") {
                    act = Some(a);
                }
            }
        }
    });
    act
}

/// How many cards of about `target` width fit, and their exact width.
fn card_columns(width: f32, target: f32, gap: f32) -> (usize, f32) {
    let cols = ((width + gap) / (target + gap)).floor().max(1.0) as usize;
    (cols, (width - gap * (cols - 1) as f32) / cols as f32)
}

/// One artwork card: image of height `ih`, title and artist under it. `salt` keeps cards with the
/// same index in different shelves apart.
const WARM: &str = "warm-youtube";
const SEARCH: &str = "search-box";

const SHORTCUTS: [(&str, &str); 11] = [
    ("Space", "Play or pause"),
    ("← →", "Back or forward 5 seconds"),
    ("↑ ↓", "Volume"),
    ("N  P", "Next, previous"),
    ("F", "Favorite the current song"),
    ("L", "Lyrics"),
    ("Q", "Queue"),
    ("Ctrl K  /", "Search"),
    ("Alt ← →", "Back or forward a page"),
    ("Esc", "Close a menu or this sheet"),
    ("?", "These shortcuts"),
];

/// Once the hover has fully faded in, the pointer is resting on a song, not passing over it:
/// ask the app to look up its audio address so a click plays at once.
fn warm_on_rest(ui: &Ui, t: &Track, hover: f32) {
    if let Source::YouTube(id) = &t.source
        && hover >= 1.0
    {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new(WARM), id.clone()));
    }
}

#[allow(clippy::too_many_arguments)]
fn card(ui: &mut Ui, card: Rect, ih: f32, i: usize, t: &Track, c: &RowCtx, cache: &mut ArtCache, salt: &str) -> Option<RowAct> {
    let mut act = None;
    let cw = card.width();
    let resp = ui.interact(card, ui.id().with(("card", salt, i)), Sense::click());
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.18);
    warm_on_rest(ui, t, hover);
    let is_cur = c.is_current(i, t);
    let img = Rect::from_min_size(card.min, vec2(cw, ih));
    let p = ui.painter();
    art_img(p, cache, t, img, 14);
    if hover > 0.0 {
        p.rect_filled(img, 14, black((70.0 * hover) as u8));
        let btn = img.right_bottom() - vec2(30.0, 30.0) + vec2(0.0, 6.0 * (1.0 - hover));
        p.circle_filled(btn, 22.0, c.accent.gamma_multiply(hover));
        p.text(btn + vec2(1.0, 0.0), egui::Align2::CENTER_CENTER, icon::PLAY, FontId::proportional(18.0), INK.gamma_multiply(hover));
    }
    if is_cur {
        p.rect_stroke(img, 14, Stroke::new(2.0, c.accent), egui::StrokeKind::Inside);
        let tag = Rect::from_min_size(img.min + vec2(10.0, 10.0), vec2(28.0, 24.0));
        p.rect_filled(tag, 8, black(170));
        viz::eq(p, tag.center() + vec2(1.0, 0.0), ui.input(|i| i.time) as f32, c.level, c.playing, c.accent);
    }
    if let Some(d) = t.duration {
        let s = fmt_time(d);
        let tag = Rect::from_min_size(img.min + vec2(10.0, ih - 30.0), vec2(8.0 + 7.0 * s.len() as f32, 20.0));
        p.rect_filled(tag, 6, black(170));
        p.text(tag.center(), egui::Align2::CENTER_CENTER, s, FontId::monospace(11.0), TEXT);
    }
    let fav = c.lib.is_fav(t);
    let heart = Rect::from_center_size(img.right_top() + vec2(-24.0, 24.0), Vec2::splat(32.0));
    if fav || hover > 0.0 {
        let a = if fav { 1.0 } else { hover };
        p.circle_filled(heart.center(), 16.0, black((150.0 * a) as u8));
        heart_icon(p, heart.center(), 16.0, fav, TEXT.gamma_multiply(a));
    }
    let (title, artist) = shown(t);
    text(p, img.left_bottom() + vec2(2.0, 12.0), &title, 15.0, if is_cur { c.accent } else { TEXT }, cw - 4.0, semibold());
    text(p, img.left_bottom() + vec2(2.0, 33.0), &artist, 13.0, TEXT2, cw - 4.0, FontFamily::Proportional);
    if resp.clicked() {
        let at = resp.interact_pointer_pos().unwrap_or_default();
        act = Some(if heart.contains(at) { RowAct::Fav(i) } else { RowAct::Play(i) });
    }
    let resp = match c.why.and_then(|w| w.get(&t.key())) {
        Some(reason) if !heart.contains(resp.hover_pos().unwrap_or_default()) => resp.on_hover_text(reason),
        _ => resp,
    };
    context_menu(&resp, i, fav, c, &mut act);
    act
}

fn text(p: &egui::Painter, pos: egui::Pos2, s: &str, size: f32, color: Color32, max_w: f32, family: FontFamily) {
    let mut job = egui::text::LayoutJob::single_section(s.to_string(), egui::TextFormat::simple(FontId::new(size, family), color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(20.0));
    p.galley(pos, p.layout_job(job), color);
}

fn nav_item(ui: &mut Ui, ic: &str, label: &str, count: Option<usize>, selected: bool, dot: Option<Color32>) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let sel = ui.ctx().animate_bool_with_time(resp.id.with("sel"), selected, 0.2);
    let p = ui.painter();
    p.rect_filled(r, 12, white((13.0 * hov + 14.0 * sel) as u8));
    let col = lerp(TEXT2, TEXT, sel.max(hov));
    p.text(r.left_center() + vec2(12.0, 0.0), egui::Align2::LEFT_CENTER, ic, FontId::proportional(18.0), col);
    let right_pad = if count.is_some() || dot.is_some() { 44.0 } else { 12.0 };
    let family = if selected { semibold() } else { FontFamily::Proportional };
    text(p, r.left_center() + vec2(42.0, -10.0), label, 15.0, col, r.width() - 42.0 - right_pad, family);
    if let Some(c) = dot {
        p.circle_filled(r.right_center() - vec2(16.0, 0.0), 4.0, c);
    } else if let Some(n) = count.filter(|&n| n > 0) {
        p.text(r.right_center() - vec2(12.0, 0.0), egui::Align2::RIGHT_CENTER, n.to_string(), FontId::monospace(11.0), MUTED);
    }
    resp.clicked()
}

/// A compact song row for the queue panel; `current` paints it as playing, in that color.
fn queue_row(ui: &mut Ui, cache: &mut ArtCache, t: &Track, current: Option<Color32>) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click_and_drag());
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let p = ui.painter();
    p.rect_filled(r, 8, white((12.0 * hov) as u8));
    let art = Rect::from_min_size(r.min + vec2(6.0, 6.0), Vec2::splat(40.0));
    art_img(p, cache, t, art, 6);
    let (title, artist) = shown(t);
    let w = r.right() - art.right() - 48.0;
    text(p, art.right_top() + vec2(12.0, 2.0), &title, 14.0, current.unwrap_or(TEXT), w, semibold());
    text(p, art.right_top() + vec2(12.0, 21.0), &artist, 12.0, TEXT2, w, FontFamily::Proportional);
    resp
}

/// A row in Your library: a cover (the first song's art, or an icon on a tile), the name, and what it is.
fn lib_item(ui: &mut Ui, cache: &mut ArtCache, tile: (&str, Color32), cover: Option<&Track>, name: &str, meta: &str, selected: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let p = ui.painter();
    p.rect_filled(r, 8, white((12.0 * hov + 18.0 * selected as u8 as f32) as u8));
    let art = Rect::from_min_size(r.min + vec2(8.0, 8.0), Vec2::splat(40.0));
    match cover {
        Some(t) => art_img(p, cache, t, art, 6),
        None => {
            p.rect_filled(art, 6, tile.1);
            p.text(art.center(), egui::Align2::CENTER_CENTER, tile.0, FontId::proportional(18.0), TEXT);
        }
    }
    let w = r.right() - art.right() - 20.0;
    text(p, art.right_top() + vec2(12.0, 2.0), name, 14.0, TEXT, w, if selected { semibold() } else { FontFamily::Proportional });
    text(p, art.right_top() + vec2(12.0, 22.0), meta, 12.0, MUTED, w, FontFamily::Proportional);
    resp.clicked()
}

fn pill(ui: &mut Ui, label: &str, fill: Color32, color: Color32) -> egui::Response {
    let font = FontId::new(15.0, semibold());
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), color);
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 40.0, 44.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let r2 = if resp.is_pointer_button_down_on() { r.shrink(1.0) } else { r };
    let p = ui.painter();
    p.rect_filled(r2, 10, fill);
    p.rect_filled(r2, 10, white((16.0 * h) as u8));
    p.text(r2.center(), egui::Align2::CENTER_CENTER, label, font, color);
    resp
}

fn chip(ui: &mut Ui, label: &str, selected: bool) -> bool {
    let font = FontId::proportional(14.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), TEXT);
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 34.0), Sense::click());
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let p = ui.painter();
    if selected {
        p.rect_filled(r, 8, TEXT);
    } else {
        p.rect_filled(r, 8, white((16.0 + 14.0 * hov) as u8));
    }
    p.text(r.center(), egui::Align2::CENTER_CENTER, label, font, if selected { INK } else { TEXT });
    resp.clicked()
}

/// Favorites get a filled red heart so they stand out on any background; others an outline.
fn heart_icon(p: &egui::Painter, center: egui::Pos2, size: f32, fav: bool, idle: Color32) {
    if fav {
        p.text(center, egui::Align2::CENTER_CENTER, egui_phosphor::fill::HEART, FontId::new(size, filled()), HEART_RED);
    } else {
        p.text(center, egui::Align2::CENTER_CENTER, icon::HEART, FontId::proportional(size), idle);
    }
}

fn heart_btn(ui: &mut Ui, fav: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let pop = ui.ctx().animate_bool_with_time(resp.id.with("fav"), fav, 0.2);
    let p = ui.painter();
    p.circle_filled(r.center(), 16.0, white((18.0 * h) as u8));
    // a small pop when it turns red
    let size = 19.0 * (1.0 + 0.25 * (pop * std::f32::consts::PI).sin());
    heart_icon(p, r.center(), size, fav, lerp(TEXT2, TEXT, h));
    resp
}

fn icon_btn(ui: &mut Ui, ic: &str, active: Option<Color32>, size: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let p = ui.painter();
    p.circle_filled(r.center(), size / 2.0, white((18.0 * h) as u8));
    let col = active.unwrap_or(lerp(TEXT2, TEXT, h));
    let press = if resp.is_pointer_button_down_on() { 0.94 } else { 1.0 };
    p.text(r.center(), egui::Align2::CENTER_CENTER, ic, FontId::proportional(19.0 * press), col);
    resp
}

fn play_btn(ui: &mut Ui, playing: bool, loading: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let press = if resp.is_pointer_button_down_on() { 0.95 } else { 1.0 };
    let p = ui.painter();
    p.circle_filled(r.center(), (21.0 + 1.0 * h) * press, TEXT);
    if loading {
        let t = ui.input(|i| i.time) as f32;
        let pts: Vec<egui::Pos2> = (0..20).map(|i| r.center() + Vec2::angled(t * 5.0 + i as f32 * 0.22) * 8.0).collect();
        p.add(egui::Shape::line(pts, Stroke::new(2.0, INK)));
    } else {
        let ic = if playing { icon::PAUSE } else { icon::PLAY };
        let nudge = if playing { 0.0 } else { 1.0 }; // optical centering of the triangle
        p.text(r.center() + vec2(nudge, 0.0), egui::Align2::CENTER_CENTER, ic, FontId::proportional(20.0), INK);
    }
    resp.on_hover_text("Play / pause  Space")
}

/// Thin slider. Reports while dragging if `live`, otherwise only on click / release
/// (used for seeking, which restarts the decoder).
fn slider(ui: &mut Ui, w: f32, value: f32, live: bool, fill_col: Color32) -> Option<f32> {
    let (r, resp) = ui.allocate_exact_size(vec2(w, 16.0), Sense::click_and_drag());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.dragged(), 0.15);
    let pointer = resp.interact_pointer_pos().map(|p| ((p.x - r.left()) / r.width()).clamp(0.0, 1.0));
    let shown = if resp.dragged() { pointer.unwrap_or(value) } else { value.clamp(0.0, 1.0) };
    let track = Rect::from_center_size(r.center(), vec2(r.width(), 3.0 + 2.0 * h));
    let p = ui.painter();
    p.rect_filled(track, 3, white(34));
    let fill = Rect::from_min_max(track.min, pos2(track.left() + track.width() * shown, track.bottom()));
    p.rect_filled(fill, 3, fill_col);
    if h > 0.0 {
        p.circle_filled(pos2(fill.right(), track.center().y), 6.0 * h, TEXT);
    }
    if live && resp.dragged() || resp.clicked() || resp.drag_stopped() { pointer } else { None }
}

fn input<'a>(s: &'a mut String, hint: &str, w: f32, size: f32) -> egui::TextEdit<'a> {
    let pad = (size * 0.7) as i8;
    egui::TextEdit::singleline(s)
        .hint_text(RichText::new(hint).color(MUTED))
        .font(FontId::proportional(size))
        .desired_width(w)
        .margin(Margin::symmetric(pad + 4, pad))
}

fn filter_box(ui: &mut Ui, s: &mut String) {
    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
        ui.add(input(s, &format!("{}  Filter", icon::MAGNIFYING_GLASS), 220.0, 14.0));
    });
}

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

fn logo_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let n = 96;
    ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([n, n], &logo::rgba(n)), egui::TextureOptions::LINEAR)
}

#[cfg(target_os = "linux")]
/// Wayland takes window icons from a desktop entry, not from the app: install one (and the
/// icon) the first time, which also puts Sonavelt in the app launcher.
fn install_desktop_entry() {
    let (Some(data), Ok(exe)) = (dirs::data_dir(), std::env::current_exe()) else { return };
    let icon = data.join("icons/hicolor/256x256/apps/sonavelt.png");
    if !icon.exists() {
        let _ = std::fs::create_dir_all(icon.parent().unwrap());
        let _ = image::save_buffer(&icon, &logo::rgba(256), 256, 256, image::ExtendedColorType::Rgba8);
    }
    let entry = data.join("applications/sonavelt.desktop");
    let body = format!(
        "[Desktop Entry]\nType=Application\nName=Sonavelt\nComment=Music from YouTube, radio and your files\nExec={}\nIcon=sonavelt\nCategories=Audio;Music;Player;\nStartupWMClass=sonavelt\n",
        desktop_exec(&exe.display().to_string())
    );
    if std::fs::read_to_string(&entry).ok().as_deref() != Some(body.as_str()) {
        let _ = std::fs::create_dir_all(entry.parent().unwrap());
        let _ = std::fs::write(&entry, body);
    }
}

/// A path quoted for a desktop entry's Exec line: unquoted, a space in the folder name breaks the
/// launcher. The spec escapes `"` `$` `` ` `` and `\` inside quotes, and the file format doubles backslashes.
#[cfg(target_os = "linux")]
fn desktop_exec(path: &str) -> String {
    let inner: String = path.chars().flat_map(|c| if matches!(c, '"' | '$' | '`' | '\\') { vec!['\\', c] } else { vec![c] }).collect();
    format!("\"{}\"", inner.replace('\\', "\\\\"))
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        ("bricolage", &include_bytes!("../assets/fonts/Bricolage-Regular.ttf")[..]),
        ("bricolage-sb", &include_bytes!("../assets/fonts/Bricolage-SemiBold.ttf")[..]),
        ("instrument", &include_bytes!("../assets/fonts/InstrumentSerif.ttf")[..]),
        ("dmmono", &include_bytes!("../assets/fonts/DMMono.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), egui::FontData::from_static(bytes).into());
    }
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "bricolage".into());
    fonts.families.get_mut(&FontFamily::Monospace).unwrap().insert(0, "dmmono".into());
    fonts.families.insert(semibold(), [vec!["bricolage-sb".into()], fallback.clone()].concat());
    fonts.families.insert(serif(), [vec!["instrument".into()], fallback].concat());
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts.font_data.insert("phosphor-fill".into(), egui::FontData::from_static(egui_phosphor::Variant::Fill.font_bytes()).into());
    fonts.families.insert(filled(), vec!["phosphor-fill".into()]);
    fonts.families.get_mut(&semibold()).unwrap().insert(1, "phosphor".into());
    ctx.set_fonts(fonts);

    ctx.options_mut(|o| o.theme_preference = egui::ThemePreference::Dark);
    let mut v = egui::Visuals::dark();
    v.panel_fill = Color32::TRANSPARENT;
    v.window_fill = MENU;
    v.extreme_bg_color = white(16);
    v.faint_bg_color = white(8);
    v.selection.bg_fill = white(60);
    v.selection.stroke = Stroke::new(1.0, white(90));
    v.hyperlink_color = TEXT;
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(14);
    v.window_stroke = Stroke::new(1.0, HAIR);
    v.window_shadow = egui::Shadow { offset: [0, 12], blur: 32, spread: 0, color: black(120) };
    v.popup_shadow = v.window_shadow;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open, &mut v.widgets.noninteractive] {
        w.corner_radius = CornerRadius::same(8);
        w.bg_stroke = Stroke::NONE;
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.fg_stroke.color = TEXT2;
    // the line between the sidebar, the page and the queue
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, HAIR);
    v.widgets.inactive.weak_bg_fill = white(20);
    v.widgets.inactive.bg_fill = white(20);
    v.widgets.inactive.fg_stroke.color = TEXT;
    v.widgets.hovered.weak_bg_fill = white(34);
    v.widgets.hovered.bg_fill = white(34);
    v.widgets.hovered.fg_stroke.color = TEXT;
    v.widgets.active.weak_bg_fill = white(44);
    v.widgets.active.fg_stroke.color = TEXT;
    v.widgets.open.weak_bg_fill = white(28);
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = vec2(8.0, 8.0);
        s.spacing.button_padding = vec2(16.0, 10.0);
        s.spacing.interact_size.y = 36.0;
        s.spacing.menu_margin = Margin::same(8);
        // egui's default draws a bright bar plus a full-height track whenever the pointer is over a page
        s.spacing.scroll.foreground_color = false;
        s.spacing.scroll.active_background_opacity = 0.0;
        s.animation_time = 0.18;
        for (ts, size) in [
            (egui::TextStyle::Body, 14.0),
            (egui::TextStyle::Button, 14.0),
            (egui::TextStyle::Heading, 28.0),
            (egui::TextStyle::Small, 12.0),
            (egui::TextStyle::Monospace, 12.0),
        ] {
            if let Some(f) = s.text_styles.get_mut(&ts) {
                f.size = size;
            }
        }
    });
}

// ---------- settings, no-lyrics spectrum, picker, tray ----------

impl App {
    fn paint_background(&mut self, ui: &mut Ui) {
        let s = self.lib.settings.clone();
        let t = if s.motion { ui.input(|i| i.time) as f32 } else { 0.0 };
        let gain = s.brightness + 0.12 * self.level;
        let r = ui.max_rect();
        let p = ui.painter();
        match s.background {
            Background::Solid => {
                p.rect_filled(r, 0, INK);
            }
            Background::BlurredCover => match self.current.clone().and_then(|c| self.art.get(&c).map(|a| a.blur.clone())) {
                Some(tex) => viz::blurred_cover(p, r, &tex, t, gain),
                None => self.aura.paint(p, r, t, gain),
            },
            Background::Aura => self.aura.paint(p, r, t, gain),
        }
    }

    /// Songs without lyrics: a big heading and a spectrum analyzer of what's playing, bass to
    /// treble, with peak caps that hang a moment and fall, like on a hi-fi.
    fn no_lyrics(&mut self, ui: &mut Ui) {
        let Some(t) = self.current.clone() else { return };
        let (heading, sub) = if t.is_radio() {
            ("Live radio", self.radio_now.clone().map_or_else(|| t.title.clone(), |s| format!("On air: {s}")))
        } else if t.title.to_lowercase().contains("instrumental") {
            ("Instrumental", "The music by pitch: bass on the left, treble on the right".to_string())
        } else if self.busy.contains("lyrics") {
            ("Looking for lyrics", "The music by pitch: bass on the left, treble on the right".to_string())
        } else {
            ("No lyrics for this one", "The music by pitch: bass on the left, treble on the right".to_string())
        };
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let h = (area.height() * 0.42).clamp(120.0, 300.0);
        let top = area.center().y - (h * 1.4 + 120.0) / 2.0;
        let p = ui.painter().clone();
        text(&p, pos2(area.left(), top), heading, 56.0, TEXT, area.width(), serif());
        text(&p, pos2(area.left(), top + 72.0), &sub, 14.0, TEXT2, area.width() - 16.0, FontFamily::Proportional);

        let width = area.width() - 16.0;
        let n = (((width + 4.0) / 16.0).floor() as usize).clamp(12, 64);
        let live = match &self.engine {
            Ok(e) if self.playing() => {
                let (samples, rate) = e.scope();
                viz::bands(&samples, rate, n)
            }
            _ => vec![0.0; n],
        };
        self.bars.resize(n, 0.0);
        self.peaks.resize(n, (0.0, 0.0));
        let dt = ui.input(|i| i.stable_dt).min(0.1);
        for ((bar, peak), v) in self.bars.iter_mut().zip(self.peaks.iter_mut()).zip(live) {
            // up at once, down smoothly, so beats punch and the rest settles
            *bar = if v > *bar { v } else { *bar + (v - *bar) * (1.0 - (-dt / 0.12).exp()) };
            if *bar >= peak.0 {
                *peak = (*bar, 0.5);
            } else if peak.1 > 0.0 {
                peak.1 -= dt;
            } else {
                peak.0 = (peak.0 - dt * 0.7).max(0.0);
            }
        }

        let gap = 4.0;
        let bw = (width - gap * (n - 1) as f32) / n as f32;
        let base = top + 120.0 + h;
        let accent = self.aura.accent;
        for (i, (bar, peak)) in self.bars.iter().zip(&self.peaks).enumerate() {
            let x = area.left() + i as f32 * (bw + gap);
            let bh = 4.0 + (h - 4.0) * bar;
            p.rect_filled(Rect::from_min_max(pos2(x, base - bh), pos2(x + bw, base)), 3, accent);
            // the bars mirrored faintly below, as on a glossy shelf
            p.rect_filled(Rect::from_min_max(pos2(x, base + 4.0), pos2(x + bw, base + 4.0 + bh * 0.3)), 3, accent.gamma_multiply(0.16));
            if peak.0 > 0.02 {
                let y = base - 4.0 - (h - 4.0) * peak.0 - 8.0;
                p.rect_filled(Rect::from_min_size(pos2(x, y), vec2(bw, 4.0)), 2, TEXT.gamma_multiply(0.85));
            }
        }
        if self.bars.iter().chain(self.peaks.iter().map(|p| &p.0)).any(|v| *v > 0.001) {
            ui.ctx().request_repaint();
        }
    }

    fn check_update(&mut self, quiet: bool) {
        self.update = Update::Checking;
        self.spawn("update", move || Msg::UpdateChecked(quiet, updater::check()));
    }

    fn install_update(&mut self) {
        let Update::Available(rel) = &self.update else { return };
        let (rel, exe) = (rel.clone(), self.exe.clone());
        self.update = Update::Installing(rel.version.clone());
        self.spawn("update", move || Msg::UpdateInstalled(updater::install(&rel, &exe).map(|_| rel.version)));
    }

    /// Start the freshly installed build, then quit this one.
    fn restart(&mut self, ctx: &egui::Context) {
        self.lib.save();
        match std::process::Command::new(&self.exe).spawn() {
            Ok(_) => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => self.update = Update::Failed(format!("Couldn't restart: {e}")),
        }
    }

    fn refresh_home(&mut self) {
        if !self.busy.contains("home") {
            let taste = recommend::taste(&self.lib);
            self.spawn("home", move || Msg::Home(recommend::build(taste)));
        }
    }

    fn home_page(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                self.header(ui, "Home", "");
            });
            ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                ui.add_space(8.0);
                if self.busy.contains("home") {
                    ui.spinner();
                } else if icon_btn(ui, icon::ARROWS_CLOCKWISE, None, 36.0).on_hover_text(format!("Find new picks ({})", self.home.age())).clicked() {
                    self.refresh_home();
                }
            });
        });
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.quick_tiles(ui);
            let mut shelves = self.home.shelves.clone();
            if !self.lib.recent.is_empty() {
                // live, not cached: always your latest plays, right after the top picks
                let jump_back = recommend::Shelf {
                    title: "Jump back in".into(),
                    subtitle: "What you played lately".into(),
                    tracks: self.lib.recent.iter().take(12).cloned().collect(),
                };
                shelves.insert(shelves.len().min(1), jump_back);
            }
            // feedback applies at once, before the next rebuild
            for shelf in &mut shelves {
                shelf.tracks.retain(|t| !self.lib.dismissed(t));
            }
            let mixes_at = shelves.len().min(2);
            for (n, shelf) in shelves.iter().enumerate() {
                if n == mixes_at {
                    self.mix_shelf(ui);
                }
                if !shelf.tracks.is_empty() {
                    self.shelf(ui, n, shelf);
                }
            }
            if mixes_at == shelves.len() {
                self.mix_shelf(ui);
            }
            if self.home.shelves.is_empty() && self.busy.contains("home") {
                ui.add_space(24.0);
                ui.label(RichText::new("Updating picks").size(15.0).color(MUTED));
            }
            ui.add_space(24.0);
        });
    }

    /// One row of cards under a title, as many as fit the width.
    fn shelf(&mut self, ui: &mut Ui, n: usize, shelf: &recommend::Shelf) {
        ui.add_space(28.0);
        ui.label(RichText::new(&shelf.title).font(FontId::new(22.0, semibold())).color(TEXT));
        ui.add_space(12.0);
        let gap = 20.0;
        let width = ui.available_width() - 12.0;
        let (cols, cw) = card_columns(width, 176.0, gap);
        let (band, _) = ui.allocate_exact_size(vec2(width, cw + 64.0), Sense::hover());
        let names: Vec<String> = self.lib.playlists.keys().cloned().collect();
        let row = RowCtx {
            lib: &self.lib,
            current: self.current.as_ref(),
            playing_idx: None,
            names: &names,
            removable: false,
            suggested: true,
            why: Some(&self.home.why),
            playing: self.playing(),
            level: self.level,
            accent: self.aura.accent,
        };
        let mut act = None;
        for (i, t) in shelf.tracks.iter().take(cols).enumerate() {
            let rect = Rect::from_min_size(band.min + vec2(i as f32 * (cw + gap), 0.0), vec2(cw, cw + 64.0));
            if let Some(a) = card(ui, rect, cw, i, t, &row, &mut self.art, &format!("shelf{n}")) {
                act = Some(a);
            }
        }
        if let Some(a) = act {
            self.apply(a, &shelf.tracks);
        }
    }

    /// Playlists made for you, as cards with a cover of their first four songs; a click opens one.
    fn mix_shelf(&mut self, ui: &mut Ui) {
        if self.home.mixes.is_empty() {
            return;
        }
        ui.add_space(28.0);
        ui.label(RichText::new("Playlists for you").font(FontId::new(22.0, semibold())).color(TEXT));
        ui.add_space(12.0);
        let gap = 20.0;
        let width = ui.available_width() - 12.0;
        let (cols, cw) = card_columns(width, 176.0, gap);
        let (band, _) = ui.allocate_exact_size(vec2(width, cw + 64.0), Sense::hover());
        let mut open = None;
        for (i, mix) in self.home.mixes.iter().take(cols).enumerate() {
            let rect = Rect::from_min_size(band.min + vec2(i as f32 * (cw + gap), 0.0), vec2(cw, cw + 64.0));
            let resp = ui.interact(rect, ui.id().with(("mix", i)), Sense::click());
            let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
            let img = Rect::from_min_size(rect.min, vec2(cw, cw));
            let p = ui.painter();
            let half = (cw - 4.0) / 2.0;
            for (k, t) in mix.tracks.iter().take(4).enumerate() {
                let cell = Rect::from_min_size(img.min + vec2((k % 2) as f32 * (half + 4.0), (k / 2) as f32 * (half + 4.0)), Vec2::splat(half));
                art_img(p, &mut self.art, t, cell, 8);
            }
            if hover > 0.0 {
                p.rect_filled(img, 8, black((60.0 * hover) as u8));
            }
            text(p, img.left_bottom() + vec2(2.0, 12.0), &mix.title, 15.0, TEXT, cw - 4.0, semibold());
            text(p, img.left_bottom() + vec2(2.0, 33.0), &format!("{} songs", mix.tracks.len()), 13.0, TEXT2, cw - 4.0, FontFamily::Proportional);
            if resp.on_hover_text(&mix.subtitle).clicked() {
                open = Some(i);
            }
        }
        if let Some(i) = open {
            self.set_view(View::Mix(i));
        }
    }

    /// Songs your stations played while you listened, ready to play or keep from YouTube.
    fn heard_page(&mut self, ui: &mut Ui) {
        let names: HashMap<String, String> =
            self.lib.recent.iter().chain(&self.lib.favorites).filter(|t| t.is_radio()).map(|t| (t.key(), t.title.clone())).collect();
        let mut seen = HashSet::new();
        let songs: Vec<(String, String)> = self.lib.radio_songs.iter().filter(|(_, s)| seen.insert(s.to_lowercase())).cloned().collect();
        self.cover_header(ui, (icon::BROADCAST, white(24)), None, "From the radio", "Heard on radio", &format!("{} songs", songs.len()));
        if songs.is_empty() {
            ui.label(RichText::new("Play a station and its songs show up here").size(15.0).color(MUTED));
            return;
        }
        let mut act: Option<(String, u8)> = None; // 0 play, 1 heart, 2 search
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW_H, songs.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (station, song) in &songs[range] {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
                let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
                let p = ui.painter();
                p.rect_filled(r, 12, white((13.0 * hover) as u8));
                p.text(r.left_center() + vec2(26.0, 0.0), egui::Align2::RIGHT_CENTER, icon::BROADCAST, FontId::proportional(16.0), MUTED);
                text(p, r.left_top() + vec2(44.0, 9.0), song, 15.0, TEXT, r.width() - 200.0, semibold());
                let from = names.get(station).map_or("A station you played".to_string(), |n| format!("On {n}"));
                text(p, r.left_top() + vec2(44.0, 29.0), &from, 13.0, TEXT2, r.width() - 200.0, FontFamily::Proportional);
                let buttons = [(icon::PLAY, "Play from YouTube"), (icon::HEART, "Add to favorites"), (icon::MAGNIFYING_GLASS, "Search on YouTube")];
                let pointer = ui.input(|i| i.pointer.hover_pos()).unwrap_or_default();
                for (n, (ic, _)) in buttons.iter().enumerate() {
                    let c = pos2(r.right() - 24.0 - 36.0 * (2 - n) as f32, r.center().y);
                    let col = if pointer.distance(c) < 16.0 { TEXT } else { TEXT2.gamma_multiply(0.4 + 0.6 * hover) };
                    p.text(c, egui::Align2::CENTER_CENTER, *ic, FontId::proportional(17.0), col);
                }
                let pick = buttons.iter().enumerate().find(|(n, _)| pointer.distance(pos2(r.right() - 24.0 - 36.0 * (2 - n) as f32, r.center().y)) < 16.0);
                let resp = match pick {
                    Some((_, (_, tip))) => resp.on_hover_text(*tip),
                    None => resp,
                };
                if resp.clicked() {
                    act = Some((song.clone(), pick.map_or(0, |(n, _)| n as u8)));
                }
            }
        });
        match act {
            Some((song, 2)) => {
                self.yt_query = song;
                self.search_youtube();
                self.set_view(View::YouTube);
            }
            Some((song, n)) => {
                let fav = n == 1;
                self.spawn("heard", move || {
                    let found =
                        sources::youtube_search(&song, 3).ok().and_then(|r| r.into_iter().find(|t| t.duration.is_some_and(|d| (60.0..=600.0).contains(&d))));
                    Msg::HeardFound(song, found, fav)
                });
            }
            None => {}
        }
    }

    /// Spotify-style quick picks: favorites, playlists and recent plays as wide tiles.
    fn quick_tiles(&mut self, ui: &mut Ui) {
        enum Tile {
            Favorites,
            Playlist(String),
            Track(Track),
        }
        let mut tiles = vec![];
        if !self.lib.favorites.is_empty() {
            tiles.push(Tile::Favorites);
        }
        tiles.extend(self.lib.playlists.iter().filter(|(_, v)| !v.is_empty()).map(|(k, _)| Tile::Playlist(k.clone())).take(3));
        let room = 8 - tiles.len();
        let mut seen = HashSet::new();
        tiles.extend(self.lib.recent.iter().filter(|t| !self.lib.dismissed(t) && seen.insert(tile_group(t))).take(room).cloned().map(Tile::Track));
        if tiles.is_empty() {
            return;
        }
        ui.add_space(8.0);
        let gap = 12.0;
        let width = ui.available_width() - 12.0;
        let cols = if width > 760.0 { 4 } else { 2 };
        let tw = (width - gap * (cols - 1) as f32) / cols as f32;
        let th = 64.0;
        let rows = tiles.len().div_ceil(cols);
        let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (th + gap)), Sense::hover());
        let mut go: Option<(&Tile, bool)> = None;
        for (i, tile) in tiles.iter().enumerate() {
            let r = Rect::from_min_size(area.min + vec2((i % cols) as f32 * (tw + gap), (i / cols) as f32 * (th + gap)), vec2(tw, th));
            let resp = ui.interact(r, ui.id().with(("tile", i)), Sense::click());
            let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
            let art = Rect::from_min_size(r.min, Vec2::splat(th));
            let p = ui.painter();
            p.rect_filled(r, 10, white((18.0 + 14.0 * h) as u8));
            let label = match tile {
                Tile::Favorites => {
                    p.rect_filled(art, egui::CornerRadius { nw: 10, sw: 10, ne: 0, se: 0 }, FAVORITES_TILE);
                    p.text(art.center(), egui::Align2::CENTER_CENTER, egui_phosphor::fill::HEART, FontId::new(26.0, filled()), TEXT);
                    "Favorites".to_string()
                }
                Tile::Playlist(name) => {
                    match self.lib.playlists.get(name).and_then(|v| v.first()) {
                        Some(first) => art_img(p, &mut self.art, first, art, 10),
                        None => viz::fallback_cover(p, art, name, name, 10),
                    }
                    name.clone()
                }
                Tile::Track(t) => {
                    art_img(p, &mut self.art, t, art, 10);
                    shown(t).0
                }
            };
            text(p, r.left_center() + vec2(th + 14.0, -10.0), &label, 15.0, TEXT, tw - th - 70.0, semibold());
            let btn = r.right_center() - vec2(30.0, 0.0);
            if h > 0.0 {
                p.circle_filled(btn, 18.0, self.aura.accent.gamma_multiply(h));
                p.text(btn + vec2(1.0, 0.0), egui::Align2::CENTER_CENTER, icon::PLAY, FontId::proportional(16.0), INK.gamma_multiply(h));
            }
            if resp.clicked() {
                let on_play = resp.interact_pointer_pos().is_some_and(|at| at.distance(btn) < 20.0);
                go = Some((tile, on_play));
            }
        }
        // the play button plays; the rest of a tile opens it, like Spotify
        match go {
            Some((Tile::Favorites, true)) => self.play_list(self.lib.favorites.clone(), 0),
            Some((Tile::Favorites, false)) => self.set_view(View::Favorites),
            Some((Tile::Playlist(name), true)) => {
                if let Some(list) = self.lib.playlists.get(name).cloned() {
                    self.play_list(list, 0);
                }
            }
            Some((Tile::Playlist(name), false)) => self.set_view(View::Playlist(name.clone())),
            Some((Tile::Track(t), _)) => self.play_now(t.clone()),
            None => {}
        }
    }

    /// Keep media keys, lock screens and desktop widgets in step with what's playing.
    fn mpris_tick(&mut self) {
        if self.mpris.is_none() && self.discord.is_none() {
            return;
        }
        let status = match (&self.engine, &self.current) {
            (Ok(e), Some(_)) if e.active() && !e.paused() => "Playing",
            (_, Some(_)) => "Paused", // a loaded song is resumable, so media keys can start it
            _ => "Stopped",
        };
        let now = match &self.current {
            None => mpris::Now { status, volume: self.lib.volume as f64, ..Default::default() },
            Some(t) => {
                let (title, artist, album) = match (&t.source, &self.radio_now) {
                    (Source::Radio(_), Some(song)) => match song.split_once(" - ") {
                        Some((a, s)) => (s.to_string(), a.to_string(), t.title.clone()),
                        None => (song.clone(), t.title.clone(), t.title.clone()),
                    },
                    (Source::Radio(_), None) => (t.title.clone(), t.artist.clone(), String::new()),
                    _ => {
                        let (title, artist) = shown(t);
                        (title, artist, String::new())
                    }
                };
                let art = match &t.source {
                    Source::YouTube(id) => Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
                    // the logo the app found and shows; `art` itself lists the logo and website, space-separated
                    Source::Radio(_) => art::logo_url(t).or_else(|| {
                        // not loaded yet: the listed logo, if it is a picture rather than the website
                        let first = t.art.as_deref()?.split_whitespace().next()?;
                        let path = first.split(['?', '#']).next().unwrap_or(first).to_lowercase();
                        [".png", ".jpg", ".jpeg", ".webp", ".gif", ".ico"].iter().any(|e| path.ends_with(e)).then(|| first.to_string())
                    }),
                    Source::Local(_) => None,
                };
                let length = if t.is_radio() { None } else { self.duration() };
                mpris::Now { status, id: self.play_gen, title, artist, album, art, length, volume: self.lib.volume as f64 }
            }
        };
        let position = self.position();
        if let Some(d) = &mut self.discord {
            let start_ms = discord::now_ms().saturating_sub((position * 1000.0) as u64);
            // YouTube titles carry "Artist - Song [Music Video]"; Discord gets them cleaned, like the lyrics search does
            let (artist, title) = match &self.current {
                Some(t) if matches!(t.source, Source::YouTube(_)) => sources::clean_title(t),
                // a station's "artist" is its tags; Discord gets "Live radio" instead
                Some(t) if t.is_radio() && self.radio_now.is_none() => (String::new(), now.title.clone()),
                _ => (now.artist.clone(), now.title.clone()),
            };
            d.update((self.lib.settings.discord && now.status == "Playing").then(|| discord::Song {
                title,
                artist,
                album: now.album.clone(),
                // hqdefault is 4:3 with black bars baked in; mqdefault is the same frame at 16:9, which Discord crops to a clean square
                art: now.art.as_ref().map(|a| a.replace("/hqdefault.jpg", "/mqdefault.jpg")),
                start_ms,
                end_ms: now.length.map(|l| start_ms + (l * 1000.0) as u64),
            }));
        }
        if let Some(m) = &mut self.mpris {
            m.update(now, position);
        }
    }

    /// While a station plays, ask it what song is on about every 20 seconds.
    fn poll_radio_now(&mut self) {
        let Some(Source::Radio(url)) = self.current.as_ref().map(|t| t.source.clone()) else { return };
        if !self.playing() || self.busy.contains("icy") || self.radio_polled.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) {
            return;
        }
        self.radio_polled = Some(Instant::now());
        let generation = self.play_gen;
        self.spawn("icy", move || Msg::RadioNow(generation, sources::radio_now(&url)));
    }

    fn tray_tick(&mut self) {
        while let Ok(cmd) = self.tray_rx.try_recv() {
            self.tray_cmd(cmd);
        }
        let now = match (&self.current, &self.radio_now) {
            (Some(t), Some(song)) if t.is_radio() => format!("{song} — {}", t.title),
            (Some(t), _) => format!("{} — {}", t.title, t.artist),
            _ => "Nothing playing".into(),
        };
        let state = (now, self.playing());
        if state != self.tray_state {
            if let Some(h) = &self.tray {
                let (n, p) = state.clone();
                h.update(|t| {
                    t.now = n;
                    t.playing = p;
                });
            }
            self.tray_state = state;
        }
    }

    /// A new window opened on the existing state: rebind everything tied to the old context.
    fn attach(&mut self, cc: &eframe::CreationContext) {
        self.ctx = cc.egui_ctx.clone();
        style(&self.ctx);
        self.ctx.set_zoom_factor(self.lib.settings.ui_scale);
        self.art = ArtCache::new(&self.ctx); // textures belonged to the old renderer
        self.logo = logo_texture(&self.ctx);
        self.view_since = 0.0;
        self.last_time = 0.0;
        #[cfg(windows)]
        {
            self.title_color = None; // a new window has the default title bar
        }
        if let Some(h) = &self.tray {
            let ctx = self.ctx.clone();
            h.update(|t| t.ctx = ctx);
        }
        if let Some(m) = &self.mpris {
            m.set_ctx(&self.ctx);
        }
    }

    /// Windows 11 draws the title bar in a color the app picks: follow the top of the background
    /// so the bar and the app read as one surface. Windows 10 keeps a plain dark bar.
    #[cfg(windows)]
    fn color_title_bar(&mut self, frame: &eframe::Frame) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
        };
        let s = &self.lib.settings;
        let c = match s.background {
            Background::Solid => INK,
            _ => self.aura.top(s.brightness),
        };
        // the aura eases between songs: repaint the bar only when the change is visible
        if self.title_color.is_some_and(|old| (0..3).all(|i| old.to_array()[i].abs_diff(c.to_array()[i]) < 3)) {
            return;
        }
        let Ok(handle) = frame.window_handle() else { return };
        let RawWindowHandle::Win32(w) = handle.as_raw() else { return };
        let hwnd = w.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        let colorref = |c: Color32| c.r() as u32 | (c.g() as u32) << 8 | (c.b() as u32) << 16;
        for (attr, value) in
            [(DWMWA_USE_IMMERSIVE_DARK_MODE, 1), (DWMWA_CAPTION_COLOR, colorref(c)), (DWMWA_BORDER_COLOR, colorref(c)), (DWMWA_TEXT_COLOR, colorref(TEXT))]
        {
            // SAFETY: hwnd is this window's live handle; each attribute takes one 4-byte value
            unsafe { DwmSetWindowAttribute(hwnd, attr as u32, (&value as *const u32).cast(), 4) };
        }
        self.title_color = Some(c);
    }

    /// Runs while the window is closed: keeps the queue moving and answers the tray.
    /// Returns true when the window should reopen.
    fn background(&mut self) -> bool {
        loop {
            match self.tray_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(tray::TrayCmd::Show) => return true,
                Ok(tray::TrayCmd::Quit) | Err(RecvTimeoutError::Disconnected) => return false,
                Ok(cmd) => self.tray_cmd(cmd),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let ctx = self.ctx.clone();
            self.tick(&ctx);
        }
    }

    fn tray_cmd(&mut self, cmd: tray::TrayCmd) {
        match cmd {
            tray::TrayCmd::Toggle => self.toggle_play(),
            tray::TrayCmd::Next => self.next(false),
            tray::TrayCmd::Prev => self.prev(),
            tray::TrayCmd::SeekTo(t) => self.seek(t),
            tray::TrayCmd::Show => {
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            tray::TrayCmd::Quit => {
                self.quitting = true;
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    /// Without ffmpeg and yt-dlp nothing plays: offer to download them, instead of a list of commands.
    fn tools_modal(&mut self, ctx: &egui::Context) {
        if self.tools_missing.is_empty() || self.tools_later {
            return;
        }
        let missing = self.tools_missing.clone();
        let mut act = 0; // 1 install, 2 later, 3 check again
        egui::Modal::new(egui::Id::new("tools")).frame(egui::Frame::new().fill(MENU).corner_radius(20).inner_margin(28).stroke(Stroke::new(1.0, HAIR))).show(
            ctx,
            |ui| {
                ui.set_width(520.0);
                ui.label(RichText::new("One more step").font(FontId::new(24.0, semibold())).color(TEXT));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(
                        "Sonavelt plays music through a few free, open-source programs. Sonavelt can download them for you from their official releases, about 200 MB",
                    )
                    .color(TEXT2),
                );
                ui.add_space(16.0);
                for name in NEEDED_TOOLS.iter().filter(|(n, _)| missing.contains(n)) {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
                    let p = ui.painter();
                    let current = self.tools_install.as_ref().filter(|(n, _)| *n.lock().unwrap() == name.0).map(|(_, at)| at.load(Relaxed));
                    p.text(r.left_center() + vec2(10.0, 0.0), egui::Align2::LEFT_CENTER, icon::DOWNLOAD_SIMPLE, FontId::proportional(18.0), TEXT2);
                    text(p, r.left_top() + vec2(40.0, 4.0), name.0, 15.0, TEXT, 200.0, semibold());
                    text(p, r.left_top() + vec2(40.0, 24.0), name.1, 12.0, TEXT2, r.width() - 120.0, FontFamily::Proportional);
                    if let Some(at) = current {
                        p.text(r.right_center() - vec2(8.0, 0.0), egui::Align2::RIGHT_CENTER, format!("{}%", at / 10), FontId::monospace(12.0), TEXT2);
                        let bar = Rect::from_min_size(r.left_bottom() + vec2(40.0, -2.0), vec2(r.width() - 40.0, 2.0));
                        p.rect_filled(bar, 1, white(20));
                        p.rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * at as f32 / 1000.0, 2.0)), 1, self.aura.accent);
                    }
                }
                if let Some(e) = &self.tools_error {
                    ui.add_space(8.0);
                    ui.label(RichText::new(e).color(TEXT2));
                }
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    if self.tools_install.is_some() {
                        ui.spinner();
                        ui.label(RichText::new("Installing").color(TEXT2));
                    } else {
                        let label = if self.tools_error.is_some() { "Try again" } else { "Install" };
                        if pill(ui, &format!("{}  {label}", icon::DOWNLOAD_SIMPLE), self.aura.accent, INK).clicked() {
                            act = 1;
                        }
                        if pill(ui, "I installed them", white(26), TEXT).on_hover_text("Look for them again").clicked() {
                            act = 3;
                        }
                        if pill(ui, "Later", white(14), TEXT2).clicked() {
                            act = 2;
                        }
                    }
                });
            },
        );
        match act {
            1 => {
                let (current, at) = (Arc::new(Mutex::new(missing[0])), Arc::new(AtomicU32::new(0)));
                self.tools_install = Some((current.clone(), at.clone()));
                self.tools_error = None;
                self.spawn("tools", move || {
                    for name in missing {
                        *current.lock().unwrap() = name;
                        at.store(0, Relaxed);
                        if let Err(e) = tools::install(name, &at) {
                            return Msg::ToolsInstalled(Err(e));
                        }
                    }
                    Msg::ToolsInstalled(Ok(()))
                });
            }
            2 => self.tools_later = true,
            3 => self.spawn("tools", || Msg::ToolsMissing(tools::missing())),
            _ => {}
        }
        if self.tools_install.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn picker_modal(&mut self, ctx: &egui::Context) {
        let Some(name) = self.picker.clone() else { return };
        let in_list: HashSet<String> = self.lib.playlists.get(&name).map(|v| v.iter().map(Track::key).collect()).unwrap_or_default();
        let mut seen = HashSet::new();
        let q = self.pick_query.to_lowercase();
        let pool: Vec<Track> = [&self.yt, &self.lib.favorites, &self.lib.recent, &self.local]
            .into_iter()
            .flatten()
            .filter(|t| !t.is_radio() && seen.insert(t.key()))
            .filter(|t| q.is_empty() || format!("{} {}", t.title, t.artist).to_lowercase().contains(&q))
            .take(300)
            .cloned()
            .collect();
        let mut add = None;
        let resp = egui::Modal::new(egui::Id::new("picker"))
            .frame(egui::Frame::new().fill(MENU).corner_radius(20).inner_margin(24).stroke(Stroke::new(1.0, HAIR)))
            .show(ctx, |ui| {
                ui.set_width(600.0);
                ui.label(RichText::new(format!("Add to {name}")).font(FontId::new(24.0, semibold())).color(TEXT));
                ui.label(RichText::new("From your favorites, history, files and YouTube").color(TEXT2));
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    let r = ui.add(input(&mut self.pick_query, &format!("{}  Filter, or search YouTube", icon::MAGNIFYING_GLASS), 420.0, 15.0));
                    let go = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if (ui.button(format!("{}  YouTube", icon::YOUTUBE_LOGO)).clicked() || go) && !self.pick_query.trim().is_empty() {
                        self.yt_query = self.pick_query.clone();
                        self.search_youtube();
                        self.pick_query.clear();
                    }
                    if self.busy.contains("yt") {
                        ui.spinner();
                    }
                });
                ui.add_space(12.0);
                egui::ScrollArea::vertical().max_height(440.0).auto_shrink([false, true]).show(ui, |ui| {
                    if pool.is_empty() {
                        ui.label(RichText::new("Nothing matches. Press Enter to search YouTube").color(MUTED));
                    }
                    for t in &pool {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                        let added = in_list.contains(&t.key());
                        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
                        let p = ui.painter();
                        p.rect_filled(r, 10, white((12.0 * h) as u8));
                        art_img(p, &mut self.art, t, Rect::from_min_size(r.min + vec2(8.0, 8.0), Vec2::splat(36.0)), 6);
                        let (title, artist) = shown(t);
                        text(p, r.min + vec2(56.0, 8.0), &title, 14.0, TEXT, r.width() - 120.0, semibold());
                        text(p, r.min + vec2(56.0, 27.0), &artist, 12.0, TEXT2, r.width() - 120.0, FontFamily::Proportional);
                        let (ic, col) = if added { (icon::CHECK, self.aura.accent) } else { (icon::PLUS, lerp(TEXT2, TEXT, h)) };
                        p.text(r.right_center() - vec2(24.0, 0.0), egui::Align2::CENTER_CENTER, ic, FontId::proportional(18.0), col);
                        if resp.clicked() && !added {
                            add = Some(t.clone());
                        }
                    }
                });
                ui.add_space(16.0);
                ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| pill(ui, "Done", TEXT, INK).clicked()).inner
            });
        if let Some(t) = add {
            self.lib.playlists.entry(name).or_default().push(t);
            self.lib.save();
        }
        if resp.inner || resp.should_close() {
            self.picker = None;
        }
    }

    fn settings(&mut self, ui: &mut Ui) {
        self.header(ui, "Settings", &format!("Version {}", updater::VERSION));
        let before = self.lib.settings.clone();
        let accent = self.aura.accent;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(880.0));
            group(ui, "Look");
            let s = &mut self.lib.settings;
            row(ui, "Background", "What fills the window behind everything", |ui| {
                segmented(ui, &mut s.background, &[(Background::Aura, "Aura"), (Background::BlurredCover, "Blurred cover"), (Background::Solid, "Solid")]);
            });
            row(ui, "Colors", "Follow each song's artwork, or keep one mood", |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (pal, label) in [
                        (Palette::Artwork, "Artwork"),
                        (Palette::Midnight, "Midnight"),
                        (Palette::Ember, "Ember"),
                        (Palette::Forest, "Forest"),
                        (Palette::Rose, "Rose"),
                        (Palette::Mono, "Mono"),
                    ] {
                        let dot = if pal == Palette::Artwork { accent } else { viz::palette(pal).1 };
                        if swatch(ui, label, dot, s.palette == pal) {
                            s.palette = pal;
                        }
                    }
                });
            });
            row(ui, "Brightness", "How strongly the background glows", |ui| {
                if let Some(v) = slider(ui, 220.0, (s.brightness - 0.2) / 0.8, true, accent) {
                    s.brightness = 0.2 + v * 0.8;
                }
            });
            row(ui, "Moving background", "Let the colors drift slowly", |ui| toggle(ui, &mut s.motion));
            row(ui, "React to the beat", "Background and cover pulse with the music", |ui| toggle(ui, &mut s.beat));
            row(ui, "Interface size", "Scale everything up or down", |ui| {
                segmented(ui, &mut s.ui_scale, &[(0.9, "90%"), (1.0, "100%"), (1.1, "110%"), (1.25, "125%")]);
            });

            group(ui, "Sound");
            row(ui, "Even out loudness", "Loud and quiet songs play at a similar level", |ui| toggle(ui, &mut s.level));
            row(ui, "Crossfade", "The end of a song overlaps the start of the next", |ui| {
                segmented(ui, &mut s.crossfade, &[(0.0, "Off"), (3.0, "3 s"), (6.0, "6 s"), (10.0, "10 s")]);
            });
            row(ui, "Equalizer", "Shape the sound", |ui| {
                segmented(ui, &mut s.eq, &[(Eq::Off, "Off"), (Eq::Bass, "Bass"), (Eq::Vocal, "Vocal"), (Eq::Bright, "Bright")]);
            });

            group(ui, "Playback");
            let tray = self.tray.is_some();
            let s = &mut self.lib.settings;
            let desc = if tray { "Closing the window keeps the music going. Quit from the tray" } else { "No tray found on your desktop, so closing quits" };
            row(ui, "Close to tray", desc, |ui| toggle(ui, &mut s.close_to_tray));
            row(ui, "Skip non-music parts", "Jump over intros, skits and outros in music videos, as marked on SponsorBlock", |ui| {
                toggle(ui, &mut s.skip_offtopic)
            });
            row(ui, "Show on Discord", "Friends see the song you're listening to on your profile", |ui| toggle(ui, &mut s.discord));
            let mut rescan = false;
            row(ui, "Music folder", "Where Your files looks for songs", |ui| {
                let r = ui.add(input(&mut self.lib.music_dir, &format!("{}  Folder", icon::FOLDER_SIMPLE), 260.0, 14.0));
                rescan = ui.button("Rescan").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
            });
            if rescan {
                self.lib.save();
                self.scan();
                self.toast("Rescanning your music folder");
            }

            group(ui, "Updates");
            let accent = self.aura.accent;
            let mut action = None;
            let desc = match &self.update {
                Update::Idle => format!("You're on {}", updater::VERSION),
                Update::Checking => "Checking GitHub for a new release".into(),
                Update::UpToDate => format!("{} is the latest version", updater::VERSION),
                Update::Available(r) => format!("{} is out. You're on {}", r.version, updater::VERSION),
                Update::Installing(v) => format!("Downloading {v}"),
                Update::Ready(v) => format!("{v} is installed. Restart to start using it"),
                Update::Failed(e) => e.clone(),
            };
            row(ui, "Sonavelt", &desc, |ui| match &self.update {
                Update::Checking | Update::Installing(_) => {
                    ui.spinner();
                }
                Update::Available(r) => {
                    if pill(ui, &format!("{}  Update to {}", icon::DOWNLOAD_SIMPLE, r.version), accent, INK).clicked() {
                        action = Some(1);
                    }
                }
                Update::Ready(_) => {
                    if pill(ui, &format!("{}  Restart now", icon::ARROW_CLOCKWISE), accent, INK).clicked() {
                        action = Some(2);
                    }
                }
                _ => {
                    if ui.button("Check for updates").clicked() {
                        action = Some(0);
                    }
                }
            });
            match action {
                Some(0) => self.check_update(false),
                Some(1) => self.install_update(),
                Some(2) => self.restart(ui.ctx()),
                _ => {}
            }

            group(ui, "Recommendations");
            let fb = &self.lib.feedback;
            let desc = format!("{} songs and {} artists hidden from Home, {} songs un-hearted", fb.hidden.len(), fb.hidden_artists.len(), fb.unliked.len());
            let mut reset = false;
            row(ui, "What you've hidden", &desc, |ui| {
                reset = ui.button("Reset").clicked();
            });
            if reset {
                // keep blocked genres: that's a setting, not something the picks learned
                let genres = std::mem::take(&mut self.lib.feedback.hidden_genres);
                self.lib.feedback = library::Feedback { hidden_genres: genres, ..Default::default() };
                self.lib.save();
                self.refresh_home();
                self.toast("Recommendations reset");
            }
            let mut genres_changed = false;
            row(ui, "Blocked genres", "Never recommended, and hidden from radio lists", |ui| {
                ui.horizontal_wrapped(|ui| {
                    let mut remove = None;
                    for (i, g) in self.lib.feedback.hidden_genres.iter().enumerate() {
                        if chip(ui, &format!("{g}  {}", icon::X), false) {
                            remove = Some(i);
                        }
                    }
                    if let Some(i) = remove {
                        self.lib.feedback.hidden_genres.remove(i);
                        genres_changed = true;
                    }
                    let r = ui.add(input(&mut self.genre_input, &format!("{}  Block a genre", icon::PROHIBIT), 180.0, 13.0));
                    let g = self.genre_input.trim().to_lowercase();
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && g.len() >= 2 {
                        if !self.lib.feedback.hidden_genres.contains(&g) {
                            self.lib.feedback.hidden_genres.push(g);
                            genres_changed = true;
                        }
                        self.genre_input.clear();
                    }
                });
            });
            if genres_changed {
                self.lib.save();
                self.refresh_home();
            }

            group(ui, "Storage");
            let dir = dirs::cache_dir().unwrap_or_default().join("sonavelt").join("youtube");
            let size = *self.cache_size.get_or_insert_with(|| {
                walkdir::WalkDir::new(&dir).into_iter().filter_map(Result::ok).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
            });
            let mut clear = false;
            row(ui, "YouTube downloads", &format!("{:.0} MB of songs saved for instant replay", size as f64 / 1e6), |ui| {
                clear = ui.button("Clear").clicked();
            });
            if clear {
                let _ = std::fs::remove_dir_all(&dir);
                self.cache_size = None;
                self.toast("Cleared YouTube downloads");
            }

            group(ui, "Shortcuts");
            for (keys, what) in SHORTCUTS {
                ui.horizontal(|ui| {
                    ui.add_sized([120.0, 28.0], egui::Label::new(RichText::new(keys).font(FontId::monospace(12.0)).color(TEXT)).halign(Align::Min));
                    ui.label(RichText::new(what).color(TEXT2));
                });
            }
            ui.add_space(40.0);
        });
        if self.lib.settings != before {
            self.apply_sound();
            if self.lib.settings.ui_scale != before.ui_scale {
                ui.ctx().set_zoom_factor(self.lib.settings.ui_scale);
            }
            if !ui.input(|i| i.pointer.any_down()) {
                self.lib.save();
            }
        }
        if ui.input(|i| i.pointer.any_released()) {
            self.lib.save();
        }
    }
}

fn group(ui: &mut Ui, title: &str) {
    ui.add_space(28.0);
    ui.label(RichText::new(title).font(FontId::new(20.0, semibold())).color(TEXT));
    ui.add_space(4.0);
}

/// One settings line: title and description on the left, the control on the right.
fn row(ui: &mut Ui, title: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        // fixed-width label column so every control starts on the same line
        let label_w = (ui.available_width() * 0.42).clamp(220.0, 360.0);
        ui.allocate_ui_with_layout(vec2(label_w, 56.0), egui::Layout::top_down(Align::Min), |ui| {
            ui.set_min_width(label_w);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(8.0);
            ui.add(egui::Label::new(RichText::new(title).font(FontId::new(15.0, semibold())).color(TEXT)).truncate());
            ui.add(egui::Label::new(RichText::new(desc).size(13.0).color(TEXT2)).wrap());
        });
        ui.add_space(16.0);
        let w = ui.available_width();
        ui.vertical(|ui| {
            ui.set_max_width(w);
            ui.add_space(12.0);
            control(ui);
        });
    });
    let r = ui.min_rect();
    ui.painter().hline(r.x_range(), ui.cursor().top() + 4.0, Stroke::new(1.0, HAIR));
    ui.add_space(8.0);
}

fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    let font = FontId::proportional(14.0);
    let widths: Vec<f32> = options.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x + 28.0).collect();
    let (r, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 8.0, 40.0), Sense::hover());
    ui.painter().rect_filled(r, 10, white(18));
    let mut x = r.left() + 4.0;
    for ((v, label), w) in options.iter().zip(widths) {
        let cell = Rect::from_min_size(pos2(x, r.top() + 4.0), vec2(w, 32.0));
        let resp = ui.interact(cell, ui.id().with(label), Sense::click());
        let selected = *v == *value;
        let sel = ui.ctx().animate_bool_with_time(resp.id, selected, 0.18);
        let p = ui.painter();
        if sel > 0.0 {
            p.rect_filled(cell, 6, TEXT.gamma_multiply(sel));
        } else if resp.hovered() {
            p.rect_filled(cell, 6, white(14));
        }
        p.text(cell.center(), egui::Align2::CENTER_CENTER, *label, font.clone(), lerp(TEXT, INK, sel));
        if resp.clicked() {
            *value = *v;
        }
        x += w;
    }
}

fn swatch(ui: &mut Ui, label: &str, dot: Color32, selected: bool) -> bool {
    let font = FontId::proportional(14.0);
    let w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), TEXT).size().x + 48.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let p = ui.painter();
    p.rect_filled(r, 8, white((18.0 + 12.0 * h) as u8));
    if selected {
        p.rect_stroke(r, 8, Stroke::new(1.5, TEXT), egui::StrokeKind::Inside);
    }
    p.circle_filled(r.left_center() + vec2(18.0, 0.0), 6.0, dot);
    p.text(r.left_center() + vec2(32.0, 0.0), egui::Align2::LEFT_CENTER, label, font, if selected { TEXT } else { TEXT2 });
    resp.clicked()
}

fn toggle(ui: &mut Ui, on: &mut bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(48.0, 28.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.18);
    let p = ui.painter();
    p.rect_filled(r, 14, lerp(white(40), TEXT, t));
    let knob = pos2(r.left() + 14.0 + t * 20.0, r.center().y);
    p.circle_filled(knob, 10.0, lerp(TEXT, INK, t));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_tiles_group_station_networks_and_artists() {
        let radio =
            |name: &str| Track { title: name.into(), artist: "DE · house".into(), source: Source::Radio(format!("http://{name}")), duration: None, art: None };
        let yt = |title: &str, ch: &str| Track { title: title.into(), artist: ch.into(), source: Source::YouTube(title.into()), duration: None, art: None };
        assert_eq!(tile_group(&radio("Sunshine Live - House")), tile_group(&radio("Sunshine Live")));
        assert_ne!(tile_group(&radio("Sunshine Live")), tile_group(&radio("Radio Paradise")));
        assert_eq!(tile_group(&yt("AURORA - Runaway (Official Video)", "AURORAVEVO")), tile_group(&yt("Murder Song", "AURORA - Topic")));
    }

    #[test]
    fn search_and_sort() {
        let t = |title: &str, artist: &str, d: Option<f64>| Track {
            title: title.into(),
            artist: artist.into(),
            source: Source::Radio(title.into()),
            duration: d,
            art: None,
        };
        let list =
            [t("Runaway", "AURORA", Some(250.0)), t("Hello", "Adele", None), t("Murder Song", "AURORA", Some(190.0)), t("Runaway", "AURORA", Some(250.0))];
        let found = find_in(list.iter(), "aurora RUN");
        assert_eq!(found.len(), 1, "every word must match, and each song shows once");
        let mut idx = vec![0, 1, 2];
        sort_idx(&list, &mut idx, Sort::Title, true);
        assert_eq!(idx, [1, 2, 0]);
        sort_idx(&list, &mut idx, Sort::Time, true);
        assert_eq!(idx, [2, 0, 1], "no length goes last");
        sort_idx(&list, &mut idx, Sort::Time, false);
        assert_eq!(idx, [0, 2, 1], "no length goes last when reversed too");
    }

    #[test]
    fn youtube_titles_are_shown_without_upload_notes() {
        let yt =
            |title: &str, ch: &str| shown(&Track { title: title.into(), artist: ch.into(), source: Source::YouTube("x".into()), duration: None, art: None });
        assert_eq!(yt("AURORA - Runaway (Official Video)", "AURORAVEVO"), ("Runaway".into(), "AURORA".into()));
        assert_eq!(yt("Runaway", "AURORA - Topic"), ("Runaway".into(), "AURORA".into()));
        assert_eq!(yt("Top 40 Songs This Week - November 28th", "Top Hits"), ("Top 40 Songs This Week - November 28th".into(), "Top Hits".into()));
        assert_eq!(yt("Song (Remix) [Lyrics]", "Fan"), ("Song (Remix)".into(), "Fan".into()));
        assert_eq!(yt("(Official Video)", "Band"), ("(Official Video)".into(), "Band".into()));
        assert_eq!(yt("Queen – Bohemian Rhapsody (Official Video Remastered)", "Queen Official"), ("Bohemian Rhapsody".into(), "Queen".into()));
        assert_eq!(yt("Numb (Official Music Video) [4K UPGRADE] – Linkin Park", "Linkin Park"), ("Numb".into(), "Linkin Park".into()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn launcher_paths_are_quoted() {
        assert_eq!(super::desktop_exec("/home/u/My Apps/sonavelt"), r#""/home/u/My Apps/sonavelt""#);
        // `$` is escaped for the Exec line, then that backslash doubled for the file format
        assert_eq!(super::desktop_exec("/opt/a$b/sonavelt"), r#""/opt/a\\$b/sonavelt""#);
    }
}
