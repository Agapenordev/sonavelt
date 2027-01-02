#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")] // no console window behind the app

mod align;
mod art;
mod artist;
mod audio;
mod awake;
mod channel;
mod channels;
mod clips;
mod comments;
mod discord;
mod discover;
mod ear;
mod edge;
mod elsewhere;
mod empty;
mod eq;
mod history;
mod home;
mod icon;
mod library;
mod listens;
mod lists;
mod live;
mod logo;
mod mpris;
mod output;
mod outside;
mod picker;
mod pieces;
mod recommend;
mod relay;
mod rtl;
mod side;
mod single;
mod sources;
mod subsonic;
mod subtitles;
mod sync;
mod takeout;
mod theme;
mod tools;
mod tour;
mod tray;
mod tube;
mod updater;
mod video;
mod viz;
mod when;
mod words;
mod youtube;

use art::ArtCache;
use base64::prelude::{BASE64_STANDARD as BASE64, Engine as _};
use eframe::egui::{self, Align, Color32, CornerRadius, FontFamily, FontId, Key, Margin, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2, vec2};
use egui_phosphor::fill;
use library::{Action, Background, Binding, Eq, Library, Palette, Source, Track};
use sources::Lyrics;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use theme::*;

// Keep the directory tags separate from the names shown in the menu.
const GENRES: &[(&str, &str)] = &[
    ("afrobeat", "Afrobeat"),
    ("ambient", "Ambient"),
    ("chillout", "Chillout"),
    ("classical", "Classical"),
    ("hiphop", "Hip-hop"),
    ("house", "House"),
    ("jazz", "Jazz"),
    ("kpop", "K-pop"),
    ("lofi", "Lo-fi"),
    ("metal", "Metal"),
    ("reggae", "Reggae"),
    ("rock", "Rock"),
    ("synthwave", "Synthwave"),
    ("techno", "Techno"),
];
const ROW_H: f32 = 56.0;
/// A song's line under its album's cover.
const COMPACT_H: f32 = 30.0;
/// The line of buttons in a collection's header.
const HEAD_BUTTONS: f32 = 40.0;
/// Seconds from which a track counts as a mix or set, whose place is remembered.
const LONG: f64 = 20.0 * 60.0;
/// What each program Sonavelt plays through does, for the install screen.
const NEEDED_TOOLS: [(&str, &str); 3] =
    [("ffmpeg", "Decodes every song and station"), ("yt-dlp", "Finds and streams YouTube songs"), ("deno", "Lets yt-dlp open YouTube's player")];

fn main() -> eframe::Result {
    give_memory_back();
    library::migrate_from_rustwave();
    let Some(_running) = single::claim(&library::dir()) else { return Ok(()) };
    #[cfg(target_os = "linux")]
    install_desktop_entry();
    let mut app: Option<App> = None;
    loop {
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_title("Sonavelt")
                .with_app_id("sonavelt")
                .with_icon(std::sync::Arc::new(window_icon()))
                .with_decorations(!edge::OWN)
                .with_inner_size([1320.0, 860.0])
                .with_min_inner_size([980.0, 640.0]),
            glow_options: eframe::egui_glow::GlowConfiguration { vsync: !on_wayland(), ..Default::default() },
            ..Default::default()
        };
        let slot = &mut app;
        let closed = eframe::run_native(
            "sonavelt",
            options,
            Box::new(move |cc| {
                match slot {
                    Some(a) => a.attach(cc),
                    None => *slot = Some(App::new(cc)),
                }
                Ok(Box::new(Window(Option::as_mut(slot).unwrap(), Instant::now())))
            }),
        );
        library::flush();
        closed?;
        // Window closed. With a tray, keep playing in the background until "Show" or "Quit".
        let Some(a) = app.as_mut() else { break };
        if a.quitting || a.tray.is_none() || !a.lib.settings.close_to_tray || !a.background() {
            break;
        }
    }
    if let Some(a) = app.as_mut().filter(|_| !cfg!(target_os = "macos")) {
        a.leave();
    }
    Ok(())
}

/// macOS shows the app's own icon, square like its others, when given an empty one.
fn window_icon() -> egui::IconData {
    if cfg!(target_os = "macos") { egui::IconData::default() } else { egui::IconData { rgba: logo::rgba(256), width: 256, height: 256 } }
}

/// glibc keeps what a thread frees for that thread, and large blocks after a few of them: a dozen picture loaders and a
/// video held on to over 100 MB. This way pictures and frames go back to the system once they're done with.
fn give_memory_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        const M_MMAP_THRESHOLD: i32 = -3;
        const M_ARENA_MAX: i32 = -8;
        unsafe extern "C" {
            fn mallopt(what: i32, value: i32) -> i32;
        }
        // SAFETY: called before any other thread is started, with values the manual allows
        unsafe {
            mallopt(M_ARENA_MAX, 2);
            mallopt(M_MMAP_THRESHOLD, 256 * 1024);
        }
    }
}

/// The eframe app for one window's lifetime; the `App` outlives it so playback survives closing.
/// With when its last frame was due.
struct Window<'a>(&'a mut App, Instant);

/// Wayland asks for frames only while the window can be seen. Waiting for that, as vsync does, stops everything in a hidden
/// window but the sound: the picture, the next song, the media keys.
fn on_wayland() -> bool {
    cfg!(target_os = "linux") && ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
}

/// When a frame is due on a screen of `hz`, after one that was due at `last`: now, when that's already past.
fn frame_due(last: Instant, now: Instant, hz: f64) -> Instant {
    now.max(last + Duration::from_secs_f64(1.0 / hz))
}

impl eframe::App for Window<'_> {
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // nothing else holds the next frame back without vsync
        if on_wayland() {
            let rate = frame.winit_window().and_then(|w| w.current_monitor()?.refresh_rate_millihertz()).filter(|r| *r > 0);
            let now = Instant::now();
            self.1 = frame_due(self.1, now, rate.map_or(60.0, |r| r as f64 / 1000.0));
            std::thread::sleep(self.1 - now);
        }
        eframe::App::logic(self.0, ctx, frame);
        #[cfg(windows)]
        self.0.color_title_bar(frame);
    }
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        eframe::App::ui(self.0, ui, frame);
        edge::show(ui.ctx());
    }
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        edge::resize(ctx, raw);
    }
    /// Quitting with Cmd-Q ends the program here, without going back to `main`.
    #[cfg(target_os = "macos")]
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.0.leave();
    }
}

/// An import in Your library: its name once known, how many songs it has and how many are looked up.
struct Importing {
    name: String,
    total: usize,
    done: Arc<std::sync::atomic::AtomicUsize>,
    cover: Option<String>,
    /// When it started, for the row sliding in
    since: f64,
}

impl Importing {
    fn new(name: &str, total: usize, since: f64) -> Self {
        Importing { name: name.into(), total, done: Arc::default(), cover: None, since }
    }
}

enum Msg {
    /// The list of headphones, or the correction for a pair of them.
    Eq(eq::News),
    /// The Radio page's picks, and why each station for you is there.
    Picks(Vec<Track>, HashMap<String, String>),
    /// ffmpeg, yt-dlp or deno that couldn't be found.
    ToolsMissing(Vec<&'static str>),
    ToolsInstalled(Result<(), String>),
    YtDlpRefreshed(Result<bool, String>),
    /// Songs like the one playing, and the play they were looked up for.
    Similar(u64, Vec<Track>),
    Local(Vec<Track>, Vec<discover::Group>),
    YouTube(String, Result<Vec<Track>, String>),
    Radio(String, Result<Vec<Track>, String>),
    SearchStations(String, Result<Vec<Track>, String>),
    /// The list saved from the last visit, for the list named by the label.
    RadioCached(String, Option<Vec<Track>>),
    Downloaded(Track, Result<(), String>),
    Removed(Track, Result<(), String>),
    MissingDownloads(Vec<String>),
    /// How long songs kept without their length are, by `Track::key`.
    Lengths(HashMap<String, f64>),
    Cache(Result<u64, String>),
    Lyrics(Track, Result<Lyrics, String>),
    /// Where the lyrics fall in this upload, by its sound.
    LyricFit(String, Option<align::Fit>),
    ArtistTracks(String, Result<Vec<Track>, String>, bool),
    ArtistAlbums(String, Result<Vec<sources::AlbumPick>, String>),
    /// The songs of an album opened on an artist's page, by the artist's key and its name.
    ArtistAlbum(String, String, Result<Vec<Track>, String>),
    ArtistsFound(String, Vec<sources::ArtistInfo>),
    /// Songs you played before the ones in your history.
    PlayedBefore(Vec<(String, Option<Track>)>),
    /// Whose they are, their releases, and whether there are more artists to ask for
    Albums(Vec<String>, Vec<sources::AlbumPick>, bool),
    AlbumTracks(String, Result<Vec<Track>, String>),
    /// The most loved stations were saved for the first time
    RadioLoved,
    /// Photos by `artist_key`, and the names there was no time for yet.
    ArtistPhotos(Vec<(String, sources::ArtistPhoto)>, Vec<String>),
    ArtistIdeas(Vec<(sources::ArtistInfo, String)>),
    /// The picture chosen for your profile, saved; None when the dialog was cancelled
    /// The picture chosen for the profile, as it is kept in the library; `None` when the dialog was closed.
    Avatar(Option<Result<String, String>>),
    /// Whether YouTube could be reached.
    Online(bool),
    /// Songs to suggest under a playlist.
    Suggest(String, Vec<Track>),
    /// A video's parts without music, as (start, end) seconds.
    Offtopic(String, Vec<(f64, f64)>),
    RadioNow(u64, Option<String>),
    StationMoved(u64, String, Option<Track>),
    Imported(Option<String>, Vec<Track>),
    /// A Spotify playlist's songs, read; next they are looked up on YouTube
    ImportListed(sources::SpotifyList),
    ImportFailed(String),
    /// A radio song looked up on YouTube: play it, or heart it when the flag is set.
    HeardFound(String, Option<Track>, bool),
    Home(recommend::Home),
    UpdateChecked(bool, Result<Option<updater::Release>, String>),
    UpdateInstalled(Result<String, String>),
    /// The synced docs the relays hold (json by doc name), and the relays that answered.
    /// What another device plays, looked up alone
    Elsewhere(Option<String>),
    SyncFetched(Result<relay::Fetched, String>),
    /// The relays that took every doc sent.
    SyncPublished(Vec<String>),
    /// Songs sent to ListenBrainz and whose token was checked there, with the token.
    Listens(String, listens::Sent),
    ListensJoined(String, Result<String, String>),
    /// The music server was read, and whether its songs changed; one was connected.
    Server(Result<bool, String>),
    ServerJoined(Result<(), String>),
    /// Videos for a list, and whether they go after the ones already shown.
    Videos(tube::List, bool, Result<youtube::Found, String>),
    VideoPage(String, Result<youtube::Page, String>),
    Dislikes(String, Option<String>),
    Channel(String, Result<youtube::ChannelPage, String>),
    ChannelPart((String, youtube::Tab), bool, Result<youtube::Shelf, String>),
    ChannelAbout(String, Result<youtube::About, String>),
    /// New videos by channel, and channels with their name and picture.
    News(Vec<(String, Vec<youtube::Clip>)>),
    Channels(Vec<youtube::Channel>),
    /// What's in a file from YouTube or another app; None when no file was chosen.
    Brought(Option<Result<takeout::Brought, String>>),
    /// The ids that were asked for, and those videos with their names.
    VideoNames(Vec<String>, Option<Vec<youtube::Clip>>),
    LinkedList(String, Result<library::VideoList, String>),
    /// Subtitles, by the video and their language.
    Subtitles(String, String, Option<Vec<subtitles::Cue>>),
    /// Comments of a video, and which.
    Comments(String, comments::Part, Result<youtube::Comments, String>),
}

#[derive(Clone, PartialEq)]
enum View {
    Home,
    NowPlaying,
    YouTube,
    Radio,
    Favorites,
    Recent,
    Heard,
    Queue,
    Playlist(String),
    /// A playlist made for you, by its place in `Home::mixes`.
    Mix(usize),
    Artist(String),
    Settings,
    /// Your own songs matching the search (a list source, not a page: they show on the Search page).
    Found,
    /// Discover: everything you listen to, by song, artist and album.
    Songs,
    Artists,
    Albums,
    Album(String),
    /// An album among your files, by the key of its first song.
    OwnAlbum(String),
    /// The YouTube side: search, and a video's page.
    Videos,
    VideoSearch(String),
    Watched,
    Watch(Box<youtube::Clip>),
    Subscriptions,
    Channel(String),
    Later,
    Liked,
    /// Every playlist of videos, one by its id, and one on YouTube by its id there.
    VideoLists,
    VideoList(String),
    LinkedList(String),
}

/// What the Search page shows for a query.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Songs,
    Stations,
    Library,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Category {
    Profile,
    Appearance,
    Music,
    YouTube,
    General,
    Shortcuts,
}

const CATEGORIES: [(Category, &str, &str); 6] = [
    (Category::Profile, icon::USER, "Profile and sync"),
    (Category::Appearance, icon::PALETTE, "Appearance"),
    (Category::Music, icon::WAVEFORM, "Music"),
    (Category::YouTube, icon::YOUTUBE_LOGO, "YouTube"),
    (Category::General, icon::SLIDERS_HORIZONTAL, "General"),
    (Category::Shortcuts, icon::KEYBOARD, "Shortcuts"),
];

enum Update {
    Idle,
    Checking,
    UpToDate,
    Available(updater::Release),
    Installing(String),
    Ready(String),
    Failed(String),
}

/// How sync is going, for Settings.
#[derive(Default)]
struct SyncStatus {
    /// Unix seconds of the last sync that left the relays agreeing with this device
    last_ok: u64,
    /// Relays that answered the last fetch, and took the docs when it sent any, of how many are set
    answered: usize,
    relays: usize,
    running: bool,
    error: Option<String>,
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
    Download(usize),
    Next(usize),
    Enqueue(usize),
    Similar(usize),
    AddTo(usize, String),
    Remove(usize),
    Hide(usize),
    HideArtist(usize),
    Artist(usize),
}

#[derive(Clone)]
struct DragTracks {
    tracks: Vec<Track>,
    from: Option<usize>,
}

/// Songs that follow the last one in the queue on their own.
#[derive(Default)]
struct Follow {
    /// The play (`play_gen`) they were last looked up for.
    asked: u64,
    finding: bool,
    /// The music ran out before they came: play the first one when it's here.
    waiting: bool,
    /// Keys of the ones added, which give way to what you pick yourself.
    added: HashSet<String>,
}

struct App {
    ctx: egui::Context,
    engine: Result<audio::Engine, String>,
    lib: Library,
    art: ArtCache,
    aura: viz::Aura,
    level: f32,
    view: View,
    station_retried: bool,
    /// The failed save you were told about.
    save_error: Option<String>,
    downloads: std::collections::VecDeque<Track>,
    download_failures: usize,
    warm: HashMap<String, (sources::Address, Instant)>,
    shown: HashSet<String>,
    hovered_song: Option<String>,
    seek_hover: Option<f64>,
    /// Song the current station is playing, from its stream metadata.
    radio_now: Option<String>,
    radio_polled: Option<Instant>,
    home: recommend::Home,
    /// The Stage layout's cover in front, and where its turn has got to.
    stage: (usize, f32),
    /// A shape reserved under the page, and the page's area: a collection header fills it with its cover's colors.
    backdrop: Option<(egui::layers::ShapeIdx, Rect)>,
    /// When the station list last changed, for its cards' entrance.
    radio_since: f64,
    /// Why each station in Our picks is there, for the ones picked for you.
    radio_why: HashMap<String, String>,
    follow: Follow,
    tube: tube::Tube,
    home_checked: Instant,
    tools_checked: Instant,
    /// A sync brought songs the picks should follow: rebuild Home as soon as it isn't being built already.
    home_again: bool,
    /// No connection: only downloaded songs and your files play, the rest is greyed out.
    offline: bool,
    net_checked: Instant,
    /// When the page's entrance began; 0 for a page already seen since the window opened, which shows at once.
    view_since: f64,
    /// Pages (and Home tabs) seen since the window opened.
    seen: HashSet<(std::mem::Discriminant<View>, usize)>,
    /// When the switch to this page began, and where it slides in from: 1 deeper, -1 back, 0 another place.
    page_since: f64,
    page_dir: f32,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    local: Vec<Track>,
    local_albums: Vec<discover::Group>,
    /// Your library by artist, and the artist on screen
    yours: Rc<discover::Yours>,
    /// The library whose songs without a length were looked up, and the ones already asked about.
    lengths_of: u64,
    lengths_asked: HashSet<String>,
    artist: Rc<artist::ArtistSongs>,
    opened: artist::Opened,
    yt: Vec<Track>,
    radios: Vec<Track>,
    found_stations: Vec<Track>,
    queue_name: String,
    radio_label: String,
    busy: HashSet<&'static str>,
    yt_query: String,
    submitted: String,
    radio_query: String,
    filter: String,
    new_playlist: String,
    /// The New playlist button was clicked: its name field shows in its place. `Some(true)` on
    /// the first frame, to put the cursor in it.
    naming: Option<bool>,
    /// Playlist being renamed from the context menu: (current name, draft, focus on first frame).
    renaming: Option<(String, String, bool)>,
    /// An import under way, shown in Your library until its playlist is ready
    importing: Option<Importing>,
    /// The playlist an import just made and when, so its row lights up
    fresh: Option<(String, f64)>,
    /// Multi-selected song keys and range anchor in the current list.
    selected: HashSet<String>,
    sel_anchor: Option<usize>,
    /// Artist page YouTube results cached by normalized artist key.
    artist_tracks: HashMap<String, Vec<Track>>,
    /// Their albums as Deezer lists them, each with its songs once it was opened
    artist_albums: HashMap<String, Vec<sources::AlbumPick>>,
    /// Songs you played before the ones in your history, by key; none for one that is gone
    heard: HashMap<String, Option<Track>>,
    artist_search: discover::ArtistSearch,
    /// What is being looked up for artists' pages: "artist", "artist/" for the albums, "artist/album"
    finding: HashSet<String>,
    /// The artists whose photo was asked for since this page was opened
    photos_asked: HashSet<String>,
    /// Songs suggested under each playlist, how many sets have been asked for (each from another of its songs)
    /// and when the last set came.
    suggest: HashMap<String, (Vec<Track>, usize, f64)>,
    /// Modal path inputs for playlist import and library restore.
    import_modal: Option<(String, bool)>,
    restore_modal: Option<(String, bool)>,
    reset_modal: bool,
    queue: Vec<Track>,
    qpos: usize,
    current: Option<Track>,
    play_gen: u64,
    buffering: bool,
    repeat: Repeat,
    /// Shuffle on: lists play in a random order; the queue as it was, to put back when it goes off
    shuffle: Option<Vec<Track>>,
    lyrics: HashMap<String, Result<Lyrics, String>>,
    lyric_line: Option<usize>,
    toast: Option<(String, f64)>,
    last_time: f64,
    last_audio: f64,
    /// Seconds heard of the current song, and whether that has already counted as a play.
    session_heard: (f64, bool),
    /// Smoothed spectrum when there are no lyrics.
    bars: Vec<f32>,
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
    /// Both sides were picked, and which one opens first is being asked
    ask_first: bool,
    /// Seconds to start the restored last song at, until something is played.
    resume: Option<f64>,
    /// The song that's ending while the next one fades in, and when the fade started.
    fading: Option<(audio::Engine, Instant)>,
    /// The keyboard shortcuts sheet is open.
    keys_open: bool,
    /// Action waiting for a new key press in Settings -> Shortcuts.
    recording_shortcut: Option<Action>,
    shortcut_note: Option<String>,
    /// Pages to go back and forward to.
    back: Vec<View>,
    fwd: Vec<View>,
    /// The queue panel on the right is open.
    panel: bool,
    tab: Tab,
    /// Home's tab: Overview, Made for you, Discover.
    home_tab: usize,
    category: Category,
    /// Your own songs matching the last search.
    found: Vec<Track>,
    /// The songs Discover's Songs page (or an album) lists, gathered when it opens.
    songs: Vec<Track>,
    song_picks: discover::SongPicks,
    /// Albums for you on the Albums page, by the artists you play most.
    album_picks: Vec<sources::AlbumPick>,
    /// The same as the Albums page shows them, until they change
    album_shelves: Option<discover::AlbumShelves>,
    /// Who they were asked for, and when
    albums_of: Option<(Vec<String>, Instant)>,
    /// Why the songs of the release on screen couldn't be read
    album_problem: Option<String>,
    tour: Option<tour::Tour>,
    /// Notifications opened since the update notice came
    bell_seen: bool,
    /// This build's lines from CHANGELOG.md
    whats_new: Vec<String>,
    /// Where the places the tour lights up were drawn this frame
    marks: HashMap<&'static str, Rect>,
    /// Artists' names and photos, by `artist_key`; None when there is no photo to show
    artist_photos: HashMap<String, sources::ArtistPhoto>,
    /// Artists like the ones you play, each with the one of yours that led to it
    artist_ideas: Vec<(sources::ArtistInfo, String)>,
    /// Your profile picture, from the library's profile
    avatar: Option<egui::TextureHandle>,
    /// Non-music parts per YouTube video, looked up when it starts.
    offtopic: HashMap<String, Vec<(f64, f64)>>,
    /// The equalizer's window.
    desk: eq::Desk,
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
    /// Sync's key, relays and last agreed state; None while sync is off.
    sync: Option<sync::SyncState>,
    elsewhere: elsewhere::Elsewhere,
    listens: listens::Listens,
    server: subsonic::Form,
    sync_status: SyncStatus,
    /// When the next sync starts.
    sync_due: Instant,
    /// The next sync was asked for with the refresh button.
    sync_asked: bool,
    /// The library's sync fingerprint, and when it was last checked.
    sync_print: (u64, Instant),
    /// Asking whether to remove this many songs everywhere; the answer is checked against a fresh fetch.
    sync_confirm: Option<usize>,
    /// Removing this many songs was agreed to, for the fetch that follows.
    sync_answer: Option<usize>,
    /// A pasted link that would replace the key this device syncs with, waiting for a yes.
    sync_replace: Option<(String, Vec<String>)>,
    /// The docs on their way to the relays are the weekly full set.
    sync_full: bool,
    /// The pairing code is showing in Settings > Profile and sync.
    sync_pair: bool,
    /// The link or key pasted to join, and why it didn't work.
    sync_join: String,
    sync_join_note: Option<String>,
    /// The relays being edited, one per line; None shows the saved ones.
    sync_relays: Option<String>,
    sync_relays_note: Option<String>,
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
        eq::apply(&lib.settings, false);
        ctx.set_zoom_factor(lib.settings.ui_scale);
        let (tray_tx, tray_rx) = channel();
        let mpris = mpris::Mpris::spawn(tray_tx.clone(), ctx.clone());
        single::answer(library::dir(), tray_tx.clone());
        let tray = tray::spawn(tray_tx, ctx.clone());
        let mut aside_note = None;
        let mut sync_note = None;
        let mut sync = match sync::SyncState::load() {
            Ok(st) => st,
            Err(e) => {
                sync_note = Some(e);
                None
            }
        };
        let mut sync_status = SyncStatus { relays: sync.as_ref().map_or(0, |st| st.relays.len()), ..Default::default() };
        // an empty library beside the last synced snapshot would read as every song removed
        if lib.load_failed || lib.setup_pending && sync.is_some() {
            let unreadable = lib.load_failed;
            let reset = || {
                sync.as_mut().map_or(Ok(()), |st| {
                    st.snapshot = sync::Docs::default();
                    st.save()
                })
            };
            match lib.set_aside(reset) {
                Ok(kept) if unreadable => aside_note = Some(format!("Couldn't read your library. A copy was kept as {kept}")),
                Ok(_) => {}
                Err(e) if unreadable => {
                    sync_status.error = Some(format!("Your library couldn't be read, so sync is paused: {e}"));
                    aside_note = Some("Couldn't read your library. Changes won't be saved".into());
                }
                Err(e) => {
                    sync_status.error = Some(format!("Couldn't save sync state, so sync is paused: {e}"));
                    aside_note = Some(format!("Couldn't save sync state: {e}"));
                }
            }
        }
        if let Some(st) = &sync {
            sync::restore_dropped(&mut lib, &st.snapshot);
        }
        let mut app = Self {
            sync_print: (sync::fingerprint(&lib), Instant::now()),
            sync,
            elsewhere: Default::default(),
            listens: listens::Listens::load(),
            server: Default::default(),
            sync_status,
            sync_due: Instant::now() + Duration::from_secs(3),
            sync_confirm: None,
            sync_answer: None,
            sync_replace: None,
            sync_full: false,
            sync_pair: false,
            sync_join: String::new(),
            sync_join_note: None,
            sync_relays: None,
            sync_relays_note: None,
            bars: vec![],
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
            ask_first: false,
            resume: None,
            offtopic: HashMap::new(),
            desk: Default::default(),
            fading: None,
            keys_open: false,
            recording_shortcut: None,
            shortcut_note: None,
            renaming: None,
            importing: None,
            fresh: None,
            selected: HashSet::new(),
            sel_anchor: None,
            artist_tracks: HashMap::new(),
            artist_albums: HashMap::new(),
            heard: HashMap::new(),
            artist_search: Default::default(),
            finding: HashSet::new(),
            photos_asked: HashSet::new(),
            suggest: HashMap::new(),
            import_modal: None,
            restore_modal: None,
            reset_modal: false,
            back: vec![],
            fwd: vec![],
            panel: false,
            tab: Tab::Songs,
            home_tab: 0,
            category: Category::Appearance,
            found: vec![],
            songs: vec![],
            song_picks: Default::default(),
            album_picks: vec![],
            album_shelves: None,
            albums_of: None,
            album_problem: None,
            tour: None,
            bell_seen: false,
            whats_new: updater::whats_new(),
            marks: HashMap::new(),
            artist_photos: HashMap::new(),
            artist_ideas: vec![],
            avatar: None,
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
            station_retried: false,
            save_error: None,
            downloads: Default::default(),
            download_failures: 0,
            warm: HashMap::new(),
            shown: HashSet::new(),
            hovered_song: None,
            seek_hover: None,
            radio_now: None,
            radio_polled: None,
            home: recommend::Home::load(),
            stage: (3, 0.0),
            backdrop: None,
            radio_since: 0.0,
            radio_why: HashMap::new(),
            follow: Follow::default(),
            tube: tube::Tube::default(),
            home_checked: Instant::now(),
            tools_checked: Instant::now(),
            home_again: false,
            sync_asked: false,
            offline: false,
            net_checked: Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now),
            view_since: 0.0,
            seen: HashSet::from([(std::mem::discriminant(&View::Home), 0)]),
            page_since: 0.0,
            page_dir: 0.0,
            tx,
            rx,
            local: vec![],
            local_albums: vec![],
            yours: Default::default(),
            lengths_of: u64::MAX,
            lengths_asked: HashSet::new(),
            artist: Default::default(),
            opened: Default::default(),
            yt: vec![],
            radios: sources::curated_radios(),
            found_stations: vec![],
            queue_name: String::new(),
            radio_label: "Our picks".into(),
            busy: HashSet::new(),
            yt_query: String::new(),
            submitted: String::new(),
            radio_query: String::new(),
            filter: String::new(),
            new_playlist: String::new(),
            naming: None,
            queue: vec![],
            qpos: 0,
            current: None,
            play_gen: 0,
            buffering: false,
            repeat: Repeat::Off,
            shuffle: None,
            lyrics: HashMap::new(),
            lyric_line: None,
            toast: None,
            last_time: 0.0,
            last_audio: 0.0,
            session_heard: (0.0, false),
            lib,
        };
        if let Some(note) = aside_note.or(sync_note) {
            app.toast(note);
        }
        subsonic::load();
        app.scan();
        app.server_refresh();
        if !app.lib.downloads.is_empty() {
            let saved = app.lib.downloads.clone();
            app.spawn("check-downloads", move || check_downloads(saved));
        }
        // before syncing profiles, the picture was a file of its own; one there now was chosen in that older version
        if (app.lib.profile.picture.is_empty() || app.lib.profile_dropped)
            && !app.lib.load_failed
            && let Ok(picture) = profile_picture(&old_avatar_path())
        {
            app.lib.profile.picture = picture;
            if app.lib.try_save().is_ok() {
                let _ = std::fs::remove_file(old_avatar_path());
            }
        }
        app.avatar = avatar_texture(&app.ctx, &app.lib.profile.picture);
        app.spawn("tools", || Msg::ToolsMissing(tools::missing()));
        app.spawn("yt-dlp", || Msg::YtDlpRefreshed(tools::refresh_ytdlp()));
        app.check_update(true);
        // resume where you left off: restore queue if saved, else last song, paused and ready
        if !app.lib.queue.is_empty() {
            app.queue = app.lib.queue.clone();
            app.qpos = app.lib.qpos.min(app.queue.len() - 1);
            let t = app.queue[app.qpos].clone();
            app.current = Some(t.clone());
            app.resume = (app.lib.resume > 0.0 && app.lib.recent.iter().any(|r| r.source == t.source)).then_some(app.lib.resume);
            if app.lib.settings.music() {
                app.fetch_lyrics();
                app.warm_up(&[t]);
            }
        } else if let Some(t) = app.lib.recent.first().cloned() {
            app.queue = vec![t.clone()];
            app.current = Some(t.clone());
            app.resume = (app.lib.resume > 0.0).then_some(app.lib.resume);
            if app.lib.settings.music() {
                app.fetch_lyrics();
                app.warm_up(&[t]);
            }
        }
        app.wake_music();
        if app.lib.settings.starts_on_youtube() {
            app.set_side(tube::Side::YouTube);
        }
        app
    }

    /// What the music side reads ahead, so its pages open ready. Nothing while it isn't used.
    fn wake_music(&mut self) {
        if !self.lib.settings.music() {
            return;
        }
        if self.home.stale() && !self.busy.contains("home") {
            self.refresh_home();
        }
        self.warm_home();
        self.load_picks();
        self.find_albums();
        // once a day, every station list and its logos, saved so the Radio page opens ready
        if sources::radio_lists_stale() {
            // on a first run Our picks has only the built-in stations until the most loved list is in
            let first = sources::radio_cached("", false).is_none();
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            std::thread::spawn(move || {
                for (q, by_tag) in std::iter::once(("", false)).chain(GENRES.iter().map(|&(tag, _)| (tag, true))) {
                    if let Ok(list) = sources::radio_search(q, by_tag) {
                        art::warm_disk(list);
                        if first && q.is_empty() {
                            let _ = tx.send(Msg::RadioLoved);
                            ctx.request_repaint();
                        }
                    }
                }
            });
        }
    }

    fn spawn(&mut self, tag: &'static str, f: impl FnOnce() -> Msg + Send + 'static) {
        self.busy.insert(tag);
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
    }

    /// Looks up the length of the songs you keep that came without it, a hundred at a time.
    fn find_lengths(&mut self) {
        if self.lengths_of == library::changes() || self.busy.contains("lengths") || self.offline || sources::refused_lately() || !self.lib.settings.music() {
            return;
        }
        let ids: Vec<String> = self.lib.without_length().into_iter().filter(|id| !self.lengths_asked.contains(*id)).take(100).map(str::to_owned).collect();
        if ids.is_empty() {
            self.lengths_of = library::changes();
            return;
        }
        self.lengths_asked.extend(ids.iter().cloned());
        self.spawn("lengths", move || Msg::Lengths(youtube::lengths(&ids).into_iter().map(|(id, secs)| (format!("y:{id}"), secs)).collect()));
    }

    fn learn_lengths(&mut self, found: &HashMap<String, f64>) {
        for t in self.queue.iter_mut().chain(&mut self.current).filter(|t| t.duration.is_none()) {
            t.duration = found.get(&t.key()).copied();
        }
        if self.lib.learn_lengths(found) {
            self.lib.save();
        }
    }

    fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), self.ctx.input(|i| i.time)));
    }

    fn scan(&mut self) {
        let dir = self.lib.music_dir.clone();
        self.spawn("local", move || {
            let mut files = sources::scan_folder(&dir);
            files.extend(subsonic::songs());
            let albums = discover::own_albums(&files);
            Msg::Local(files.into_iter().map(|f| f.track).collect(), albums)
        });
    }

    fn search_youtube(&mut self) {
        let q = self.yt_query.trim().to_string();
        if !q.is_empty() {
            if !self.private {
                self.lib.searched(&q);
            }
            self.submitted = q.clone();
            self.yt.clear();
            self.spawn("yt", move || Msg::YouTube(q.clone(), sources::youtube_search(&q, 24)));
        }
    }

    fn search_radio(&mut self, query: String, by_tag: bool, label: String) {
        if label != self.radio_label {
            self.radios.clear();
        }
        self.radio_label = label.clone();
        self.radio_query = if by_tag { String::new() } else { query.clone() };
        let (q, cached_label) = (query.clone(), label.clone());
        self.spawn("radio-cached", move || Msg::RadioCached(cached_label, sources::radio_cached(&q, by_tag)));
        self.spawn("radio", move || Msg::Radio(label, sources::radio_search(&query, by_tag)));
    }

    fn fetch_lyrics(&mut self) {
        let Some(t) = self.current.clone() else { return };
        if t.is_radio() || self.lyrics.contains_key(&t.key()) {
            return;
        }
        self.lyrics.insert(t.key(), Err("Looking for lyrics".into()));
        self.spawn("lyrics", move || {
            let l = sources::lyrics(&t);
            Msg::Lyrics(t, l)
        });
    }

    // ---------- playback ----------

    /// Play a whole list (library, favorites, playlist) starting at `i`.
    fn play_list(&mut self, list: Vec<Track>, i: usize) {
        if list.is_empty() {
            return;
        }
        let (list, i) = if self.offline {
            match playable(list, i, |t| self.lib.offline_ok(t)) {
                Some(found) => found,
                None => return self.toast("Not downloaded. It plays again once you're online"),
            }
        } else {
            (list, i)
        };
        self.queue = list;
        self.qpos = i;
        self.follow.added.clear();
        if self.shuffle.is_some() {
            // the chosen song first, then everything else in a random order
            self.shuffle = Some(self.queue.clone());
            let first = self.queue.remove(i);
            shuffle(&mut self.queue, seed());
            self.queue.insert(0, first);
            self.qpos = 0;
        }
        self.start();
    }

    /// Whether this list is what's playing, in whatever order.
    fn plays(&self, list: &[Track]) -> bool {
        self.current.as_ref().is_some_and(|c| list.iter().any(|t| t.source == c.source))
            && same_songs(list, self.queue.iter().filter(|t| self.follow.added.is_empty() || !self.follow.added.contains(&t.key())))
    }

    fn toggle_shuffle(&mut self) {
        match self.shuffle.take() {
            None => {
                self.shuffle = Some(self.queue.clone());
                if self.qpos + 1 < self.queue.len() {
                    shuffle(&mut self.queue[self.qpos + 1..], seed());
                }
            }
            // back to the order it had, keeping the edits made while shuffling
            Some(order) => self.queue = library::unshuffle(&order, &self.queue, self.qpos),
        }
    }

    /// Play one track now (search results, stations) without replacing the queue.
    fn play_now(&mut self, t: Track) {
        if self.current.is_none() || self.queue.is_empty() {
            self.queue = vec![t];
            self.qpos = 0;
        } else {
            // the songs that were to follow belong to the one you're leaving
            let tail = self.queue.split_off((self.qpos + 1).min(self.queue.len()));
            let (gone, kept): (Vec<_>, Vec<_>) = tail.into_iter().partition(|t| self.follow.added.contains(&t.key()));
            self.queue.extend(kept);
            if let Some(order) = &mut self.shuffle {
                order.retain(|t| !gone.contains(t));
            }
            self.follow.added.remove(&t.key());
            self.qpos = (self.qpos + 1).min(self.queue.len());
            self.queue.insert(self.qpos, t);
        }
        self.start();
    }

    /// Look up songs like the one playing, to go on with when the queue ends.
    fn find_similar(&mut self) {
        let Some(t) = self.current.clone().filter(|t| !t.is_radio()) else { return };
        let generation = self.play_gen;
        (self.follow.asked, self.follow.finding) = (generation, true);
        self.spawn("similar", move || Msg::Similar(generation, recommend::similar(&t)));
    }

    /// Start from one song and go on with songs like it, in place of the queue.
    fn play_similar(&mut self, t: Track) {
        if self.offline {
            return self.toast("Finding similar songs needs a connection");
        }
        if self.current.as_ref().is_some_and(|c| c.source == t.source)
            && let Ok(e) = self.engine.as_ref()
            && e.active()
        {
            e.set_paused(false);
            self.shuffle = self.shuffle.take().map(|_| vec![t.clone()]);
            self.queue = vec![t];
            self.qpos = 0;
            self.follow.added.clear();
        } else {
            self.play_list(vec![t], 0);
        }
        self.pause_video();
        self.toast("Finding similar songs");
        self.find_similar();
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
        self.pause_video();
        self.end_fade();
        if self.current.as_ref().is_some_and(|c| c.source != t.source) {
            self.remember_position();
        }
        self.play_gen += 1;
        (self.follow.finding, self.follow.waiting) = (false, false);
        self.seek_hover = None;
        self.lyric_line = None;
        self.buffering = false;
        self.last_audio = 0.0;
        let at = self.resume.take().filter(|_| self.current.as_ref().is_some_and(|c| c.source == t.source));
        let at = at.or_else(|| self.lib.positions.get(&t.key()).copied()).unwrap_or(0.0);
        if at > 0.0 && t.duration.is_some_and(|d| d >= LONG) {
            self.toast(format!("Picking up at {}", fmt_time(at)));
        }
        let Ok(engine) = &mut self.engine else { return };
        engine.filter = self.lib.settings.audio_filter(!t.is_radio());
        engine.speed = if t.is_radio() { 1.0 } else { self.lib.settings.speed as f64 };
        let input = song_input(&self.lib, &mut self.warm, &t);
        match input {
            Some(input) => engine.start(input, if t.is_radio() { 0.0 } else { at }),
            None => {
                engine.stop();
                // saved before stations had to be on the web
                self.toast(if t.is_radio() { "This station has no web address" } else { "Your music server isn't connected" });
            }
        }
        self.station_retried = false;
        self.radio_now = None;
        self.radio_polled = None;
        if !self.private {
            self.lib.played(&t);
        }
        self.session_heard = (0.0, false);
        if let Source::YouTube(id) = &t.source
            && self.lib.settings.skip_offtopic
            && !self.offtopic.contains_key(id)
        {
            let id = id.clone();
            self.spawn("offtopic", move || Msg::Offtopic(id.clone(), sources::offtopic(&id)));
        }
        self.current = Some(t);
        self.fetch_lyrics();
    }

    /// Look up the audio addresses of YouTube songs you're likely to play next (the top picks, the
    /// top search results, the next in the queue, the one under the pointer), so they start at once.
    fn warm_up<'a>(&mut self, tracks: impl IntoIterator<Item = &'a Track>) {
        self.warm.retain(|_, (url, at)| at.elapsed().as_secs() < if url.failed() { 60 } else { 3600 });
        if sources::refused_lately() {
            return;
        }
        let mut slots = 2usize.saturating_sub(self.warm.values().filter(|(url, _)| url.resolving()).count());
        for t in tracks {
            if slots == 0 {
                break;
            }
            let Source::YouTube(id) = &t.source else { continue };
            if self.warm.contains_key(id) || self.lib.download_path(t).is_some() {
                continue;
            }
            let address = sources::Address::default();
            self.warm.insert(id.clone(), (address.clone(), Instant::now()));
            let id = id.clone();
            std::thread::spawn(move || {
                sources::youtube_urls(&id, &address);
            });
            slots -= 1;
        }
    }

    fn prepare(&mut self, t: &Track) {
        if let Source::YouTube(id) = &t.source
            && self.lib.download_path(t).is_none()
            && self.current.as_ref().is_none_or(|cur| cur.source != t.source || !self.engine.as_ref().is_ok_and(|e| e.active()))
            && let Ok(engine) = &mut self.engine
        {
            let (address, since) = self.warm.entry(id.clone()).or_insert_with(|| (Default::default(), Instant::now()));
            if since.elapsed().as_secs() >= 3600 {
                *address = Default::default();
                *since = Instant::now();
            }
            engine.prepare(id, address.clone());
        }
    }

    /// The picks at the top of Home, the likeliest to be clicked.
    fn warm_home(&mut self) {
        let top: Vec<Track> = self.home.shelves.first().map(|s| s.tracks.iter().take(2).cloned().collect()).unwrap_or_default();
        self.warm_up(&top);
        if self.view == View::Home
            && let Some(t) = top.first()
        {
            self.prepare(t);
        }
    }

    /// A station stopped answering: look for where it moved, once per play.
    fn station_fallback(&mut self) -> bool {
        let Some(t) = self.current.clone().filter(|t| t.is_radio()) else { return false };
        let Source::Radio(dead) = t.source else { return false };
        if std::mem::replace(&mut self.station_retried, true) {
            return false;
        }
        self.buffering = true;
        let generation = self.play_gen;
        self.spawn("moved", move || Msg::StationMoved(generation, dead.clone(), sources::station_moved(&t.title, &dead)));
        true
    }

    fn next(&mut self, auto: bool) {
        // skipping in the first 30 seconds says you didn't want it
        if let Some(t) = self
            .current
            .clone()
            .filter(|t| !self.private && !auto && !t.is_radio() && self.playing() && self.session_heard.0 >= 1.0 && self.session_heard.0 < 30.0)
        {
            self.lib.skipped(&t);
        }
        if let Some(i) = self.after(auto) {
            self.qpos = i;
            self.start();
        } else {
            if !auto && !self.follow.finding && self.keeps_playing() {
                self.find_similar();
            }
            self.follow.waiting = self.follow.finding;
            if let Ok(e) = &mut self.engine {
                e.stop();
            }
        }
    }

    /// The place in the queue of what plays after this song; `auto` when it ends by itself.
    fn after(&self, auto: bool) -> Option<usize> {
        let last = self.qpos + 1 >= self.queue.len();
        match self.repeat {
            _ if self.queue.is_empty() => None,
            Repeat::One if auto => Some(self.qpos.min(self.queue.len() - 1)),
            Repeat::All if last => Some(0),
            _ => (!last).then_some(self.qpos + 1),
        }
    }

    /// Whether similar songs are to follow the last one in the queue.
    fn keeps_playing(&self) -> bool {
        self.lib.settings.keep_playing && !self.offline && self.repeat == Repeat::Off && self.current.as_ref().is_some_and(|t| !t.is_radio())
    }

    fn prev(&mut self) {
        if self.position() > 3.0 || self.qpos == 0 {
            self.seek(0.0);
        } else {
            self.qpos -= 1;
            self.start();
        }
    }

    /// The last things to do before the program ends.
    fn leave(&mut self) {
        self.save_position();
        library::flush();
        self.share_leaving();
        output::stop();
    }

    /// On quit: remember how far into the last song you were, so the next launch picks up there.
    fn save_position(&mut self) {
        let Ok(e) = &self.engine else { return };
        let last = self.current.as_ref().filter(|c| !c.is_radio() && self.lib.recent.iter().any(|r| r.source == c.source));
        let at = match last {
            None => 0.0,
            Some(_) if e.active() => e.position(),
            Some(_) => self.resume.unwrap_or(0.0),
        };
        // a song that was ending starts over next time instead of finishing at once
        self.lib.resume = if e.duration().is_some_and(|d| at > d - 5.0) { 0.0 } else { at };
        // a queue that keeps going grows long: keep the part around the song you're at
        let from = self.qpos.saturating_sub(100);
        self.lib.queue = self.queue.iter().skip(from).take(200).cloned().collect();
        self.lib.qpos = (self.qpos - from).min(self.lib.queue.len().saturating_sub(1));
        self.remember_position();
        self.lib.save();
    }

    /// Keep the spot in a long mix or set you're leaving, to pick up there next time; forget it once it's done.
    fn remember_position(&mut self) {
        let Some(t) = self.current.as_ref().filter(|t| !t.is_radio() && !self.private) else { return };
        let Some(d) = self.duration().filter(|d| *d >= LONG) else { return };
        let at = self.position();
        if at > 60.0 && at < d - 60.0 {
            self.lib.positions.insert(t.key(), at);
        } else {
            self.lib.positions.remove(&t.key());
        }
        self.lib.save();
    }

    fn skip_tick(&mut self) {
        let Some(Source::YouTube(id)) = self.current.as_ref().map(|t| &t.source) else { return };
        if !self.lib.settings.skip_offtopic || !self.playing() || self.loading() {
            return;
        }
        let pos = self.position();
        let Some(&(_, to)) = self.offtopic.get(id).and_then(|v| v.iter().find(|(a, b)| pos >= *a && pos < b - 1.0)) else { return };
        self.toast("Skipped a part without music");
        if self.duration().is_some_and(|d| to >= d - 1.0) {
            self.next(true);
        } else {
            self.seek(to);
        }
    }

    /// Hear changed sound settings now: restart from the same spot.
    fn apply_sound(&mut self) {
        eq::apply(&self.lib.settings, false);
        let live = self.current.as_ref().is_some_and(|t| t.is_radio());
        let Ok(e) = &mut self.engine else { return };
        let (filter, speed) = (self.lib.settings.audio_filter(!live), if live { 1.0 } else { self.lib.settings.speed as f64 });
        if filter == e.filter && speed == e.speed {
            return;
        }
        let at = if live { 0.0 } else { e.position() }; // a live stream just reconnects
        e.filter = filter;
        e.speed = speed;
        if e.active() {
            e.restart(at);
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
        let Ok(mut fresh) = audio::Engine::new() else { return };
        if let Ok(current) = &mut self.engine {
            fresh.take_prepared(current);
        }
        fresh.set_volume(0.0);
        let old = std::mem::replace(&mut self.engine, Ok(fresh));
        self.next(true);
        self.fading = old.ok().map(|e| (e, Instant::now()));
    }

    /// Without a crossfade the next song follows this one's last sample, as on an album that runs on.
    fn follow_tick(&mut self) {
        let last_seconds = self.fading.is_none() && self.lib.settings.crossfade <= 0.0 && self.engine.as_ref().is_ok_and(|e| e.finishing());
        let next = if last_seconds { self.after(true).and_then(|i| self.queue.get(i)) } else { None };
        // one that picks up in the middle starts there on its own
        let next = next.filter(|t| !t.is_radio() && !self.lib.positions.contains_key(&t.key()) && self.current.as_ref().is_some_and(|c| !c.is_radio()));
        let input = next.cloned().and_then(|t| song_input(&self.lib, &mut self.warm, &t));
        if let Ok(e) = &mut self.engine {
            e.follow_with(input);
        }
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
        self.pause_video();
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
        if self.current.as_ref().is_some_and(|t| !t.is_radio())
            && let Ok(e) = &mut self.engine
        {
            e.seek(t);
        }
    }

    /// Waiting for the first audio: a download, a stream starting up, a radio connecting.
    fn loading(&self) -> bool {
        self.buffering || self.follow.waiting || (self.playing() && self.engine.as_ref().is_ok_and(|e| e.elapsed_audio() < 0.05))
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
        if self.side_of(&v) && self.view != v {
            self.page_dir = if matches!(v, View::Mix(_) | View::Artist(_) | View::Album(_) | View::OwnAlbum(_)) { 1.0 } else { 0.0 };
            self.fwd.clear();
            self.back.push(std::mem::replace(&mut self.view, v));
            if self.back.len() > 50 {
                self.back.remove(0);
            }
            // videos lead back one by one to where they started; at Home that's done
            if self.view == View::Videos {
                self.back.clear();
            }
            self.entered();
        }
    }

    /// Back (or forward) one page, like a browser.
    fn go(&mut self, forward: bool) {
        let (from, to) = if forward { (&mut self.fwd, &mut self.back) } else { (&mut self.back, &mut self.fwd) };
        let gone = |v: &View| match v {
            View::Playlist(n) => !self.lib.playlists.contains_key(n),
            View::VideoList(id) => !self.lib.video_lists.iter().any(|l| l.id == *id),
            View::OwnAlbum(first) => discover::own_album(&self.local_albums, first).is_none(),
            _ => false,
        };
        while let Some(v) = from.pop() {
            if !gone(&v) {
                to.push(std::mem::replace(&mut self.view, v));
                self.page_dir = if forward { 1.0 } else { -1.0 };
                self.entered();
                return;
            }
        }
    }

    fn entered(&mut self) {
        let now = self.ctx.input(|i| i.time);
        self.page_since = now;
        let first = self.seen.insert((std::mem::discriminant(&self.view), 0));
        self.view_since = if first { now } else { 0.0 };
        if self.view == View::Home && first {
            // the stage sweeps back from the fourth song to the one you played last
            self.stage = (0, 3.0);
        }
        self.filter.clear();
        self.selected.clear();
        self.sel_anchor = None;
        match self.view.clone() {
            View::Watch(clip) => self.play_clip(*clip),
            View::Channel(id) => {
                if self.tube.shelf.news.saw(&id, unix_now()) {
                    self.tube.shelf.news.save();
                }
            }
            View::VideoSearch(q) => self.tube.query = q,
            View::Videos => self.feed_again(),
            View::Songs => self.find_songs(),
            View::Album(name) => {
                self.songs = self.album_songs(&name);
                self.album_problem = None;
                self.find_album_songs();
            }
            View::OwnAlbum(first) => self.songs = discover::own_album(&self.local_albums, &first).map(|a| a.tracks.clone()).unwrap_or_default(),
            View::Albums => {
                self.album_shelves = None;
                self.find_albums();
            }
            View::Artists => {
                self.photos_asked.clear();
                self.find_heard();
                let names = self.artist_names();
                self.find_artist_photos(names);
                self.find_artist_ideas();
            }
            _ => {}
        }
        if let View::Artist(name) = self.view.clone() {
            self.photos_asked.clear();
            self.find_artist_photos(vec![name.clone()]);
            self.find_heard();
            self.find_artist(&name);
            self.warm_artist(&library::artist_key(&name));
        }
        if matches!(self.view, View::Playlist(_) | View::Mix(_) | View::Favorites | View::Recent | View::Album(_) | View::OwnAlbum(_)) {
            let list = track_source(&self.view, &self.yt, &self.radios, &self.lib, &self.queue, &self.home, &self.found, &self.songs);
            let first: Vec<_> = list.iter().take(2).cloned().collect();
            self.warm_up(&first);
            if let Some(t) = first.first() {
                self.prepare(t);
            }
        }
    }

    /// The search box: YouTube, stations and your own songs at once.
    fn run_search(&mut self) {
        let q = self.yt_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        if sources::spotify_link(&q).is_some() {
            self.yt_query.clear();
            return self.import_spotify(&q);
        }
        self.search_youtube();
        self.found_stations.clear();
        self.busy.remove("search-stations");
        if !q.starts_with("http") {
            let query = q.clone();
            self.spawn("search-stations", move || Msg::SearchStations(query.clone(), sources::radio_search(&query, false)));
        }
        let lib = &self.lib;
        self.found = find_in(lib.favorites.iter().chain(lib.playlists.values().flatten()).chain(&lib.downloads).chain(&lib.recent).chain(&self.local), &q);
        if self.view != View::YouTube {
            self.tab = Tab::Songs;
        }
        self.set_view(View::YouTube);
    }

    fn toggle_favorite(&mut self, t: &Track) {
        self.lib.toggle_fav(t);
    }

    fn download(&mut self, tracks: &[Track]) {
        let before = self.downloads.len();
        let new = new_downloads(tracks, self.lib.downloads.iter().chain(&self.downloads));
        self.downloads.extend(new);
        if self.downloads.len() == before {
            self.toast("No new YouTube songs to download");
        } else {
            self.toast(format!("Queued {} for offline listening", self.downloads.len() - before));
            if before == 0 {
                self.download_failures = 0;
                self.download_next();
            }
        }
    }

    fn download_next(&mut self) {
        if let Some(t) = self.downloads.front().cloned() {
            self.spawn("download", move || {
                let Source::YouTube(id) = &t.source else { unreachable!() };
                let result = sources::download(id);
                Msg::Downloaded(t, result)
            });
        }
    }

    fn apply(&mut self, act: RowAct, list: &[Track]) {
        match act {
            RowAct::Play(i) if self.view == View::Queue => {
                self.qpos = i;
                self.start();
            }
            RowAct::Play(i) if self.offline && !self.lib.offline_ok(&list[i]) => self.toast("Not downloaded. It plays again once you're online"),
            RowAct::Play(i) if matches!(self.view, View::YouTube | View::Radio | View::NowPlaying) || list[i].is_radio() => self.play_now(list[i].clone()),
            RowAct::Play(i) => self.play_list(list.to_vec(), i),
            RowAct::Download(i) => {
                let t = list[i].clone();
                if self.lib.download_path(&t).is_some() {
                    self.spawn("remove", move || {
                        let Source::YouTube(id) = &t.source else { unreachable!() };
                        let result = sources::remove_download(id);
                        Msg::Removed(t, result)
                    });
                } else {
                    self.download(&[t]);
                }
            }
            RowAct::Fav(i) => {
                self.toggle_favorite(&list[i]);
            }
            RowAct::Hide(i) => {
                self.lib.hide(&list[i]);
                self.toast("Hidden from your picks");
            }
            RowAct::HideArtist(i) => {
                self.lib.hide_artist(&list[i]);
                self.toast(format!("No more {} in your picks", list[i].artist));
            }
            RowAct::Artist(i) => {
                let (_, artist) = shown(&list[i]);
                if !artist.trim().is_empty() {
                    self.set_view(View::Artist(artist));
                }
            }
            RowAct::Next(i) => {
                let at = if self.current.is_some() { (self.qpos + 1).min(self.queue.len()) } else { 0 };
                self.queue.insert(at, list[i].clone());
                self.follow.added.remove(&list[i].key());
                self.toast(format!("Playing next: {}", list[i].title));
            }
            RowAct::Enqueue(i) => {
                let next = (self.qpos + 1).min(self.queue.len());
                let at = self.queue[next..].iter().position(|t| self.follow.added.contains(&t.key())).map_or(self.queue.len(), |n| next + n);
                self.queue.insert(at, list[i].clone());
                self.follow.added.remove(&list[i].key());
                self.toast(format!("Added to queue: {}", list[i].title));
            }
            RowAct::Similar(i) => self.play_similar(list[i].clone()),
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
                View::Favorites => self.toggle_favorite(&list[i]),
                View::Recent => self.lib.forget(&list[i..=i]),
                _ => {}
            },
        }
    }

    // ---------- sync ----------

    /// Starts a sync when one is due: soon after launch, 5 s after the library last changed, and every 5 min.
    fn sync_tick(&mut self) {
        if self.sync.is_none() || self.lib.load_failed {
            return;
        }
        if self.sync_print.1.elapsed() >= Duration::from_secs(2) {
            let print = sync::fingerprint(&self.lib);
            if print != self.sync_print.0 {
                self.sync_due = Instant::now() + Duration::from_secs(5);
            }
            self.sync_print = (print, Instant::now());
        }
        if Instant::now() >= self.sync_due && !self.busy.contains("sync") && self.sync_confirm.is_none() {
            self.sync_start();
        }
    }

    fn sync_start(&mut self) {
        let Some(st) = &self.sync else { return };
        let (nsec, relays) = (st.nsec.clone(), st.relays.clone());
        self.sync_due = Instant::now() + Duration::from_secs(300);
        self.sync_status.running = true;
        self.sync_status.relays = relays.len();
        self.elsewhere.asked = Some(Instant::now());
        self.spawn("sync", move || Msg::SyncFetched(relay::Identity::from_nsec(&nsec).map(|id| relay::read(&relays, &id))));
    }

    /// Merges what the relays hold into the library, saves both, and sends the docs the relays lack to the relays that
    /// answered: one that didn't may hold a doc from a newer Sonavelt.
    fn sync_run(&mut self, remote: relay::Fetched, answer: Option<usize>) {
        let Some(st) = self.sync.as_mut().filter(|_| !self.lib.load_failed) else { return };
        let now = unix_now();
        let full = sync::full_due(st, now);
        let saved = st.snapshot.clone();
        let picture = self.lib.profile.picture.clone();
        let taste = sync::Taste::of(&self.lib);
        let channels = self.lib.channels.len();
        // a Confirm changes nothing, so the removals are counted afresh here; an answer covers only that same count
        let mut outcome = sync::cycle(&mut self.lib, st, &remote.docs, now, false);
        if matches!(outcome, sync::Cycle::Confirm(n) if answer == Some(n)) {
            outcome = sync::cycle(&mut self.lib, st, &remote.docs, now, true);
        }
        let publish = match outcome {
            sync::Cycle::Confirm(n) => {
                self.sync_confirm = Some(n);
                self.ctx.request_repaint();
                return;
            }
            sync::Cycle::Done { publish } => publish,
        };
        if self.lib.profile.picture != picture {
            self.avatar = avatar_texture(&self.ctx, &self.lib.profile.picture);
        }
        if self.lib.channels.len() != channels {
            self.tube.shelf.ask_at = Instant::now();
        }
        self.home_again |= taste.wants_new_picks(&sync::Taste::of(&self.lib), std::mem::take(&mut self.sync_asked));
        // the library first: a snapshot ahead of the file would turn the songs the file lacks into removals
        if let Err(e) = self.lib.try_save() {
            // back to what sync.json holds, so saving the relays later can't put this snapshot beside the old file
            st.snapshot = saved;
            self.sync_status.error = Some(format!("Couldn't save your library: {e}"));
            return;
        }
        // the merge's own changes aren't edits to sync again
        self.sync_print.0 = sync::fingerprint(&self.lib);
        if let Err(e) = st.save() {
            self.sync_status.error = Some(format!("Couldn't save sync state: {e}"));
            return;
        }
        let playing = self.share_playing(&remote.docs);
        let Some(st) = self.sync.as_mut() else { return };
        if publish.is_empty() && playing.is_none() {
            st.last_sync = now;
            self.sync_status.last_ok = now;
            self.sync_status.error = None;
            return;
        }
        let docs: Vec<(String, String)> = publish
            .into_iter()
            .filter_map(|name| {
                let json = st.snapshot.doc_json(&name, now)?;
                Some((name, json))
            })
            .chain(playing.map(|json| (elsewhere::DOC.to_string(), json)))
            .collect();
        let (nsec, at, relays) = (st.nsec.clone(), remote.stamp(now), remote.answered);
        self.sync_full = full;
        self.sync_status.running = true;
        self.spawn("sync", move || {
            let Ok(id) = relay::Identity::from_nsec(&nsec) else { return Msg::SyncPublished(Vec::new()) };
            let events: Vec<_> = docs.iter().flat_map(|(name, json)| relay::seal(&id, name, json, at)).collect();
            Msg::SyncPublished(relay::publish(&relays, &events))
        });
    }

    /// Turns sync on with this key and these relays, from nothing on this device, and syncs right away.
    fn sync_begin(&mut self, nsec: String, relays: Vec<String>) -> Result<(), String> {
        let st = sync::SyncState { nsec, relays, ..Default::default() };
        st.save().map_err(|e| format!("Couldn't save the sync key: {e}"))?;
        self.sync_status = SyncStatus { relays: st.relays.len(), ..Default::default() };
        if self.lib.load_failed {
            self.sync_status.error = Some("Your library couldn't be read, so sync is paused".into());
        }
        self.sync = Some(st);
        self.sync_confirm = None;
        self.sync_answer = None;
        self.sync_replace = None;
        self.sync_relays = None;
        self.sync_due = Instant::now();
        Ok(())
    }

    /// Forgets the key and the relays; the library stays as it is. Sync stays on when the key file can't be removed,
    /// since it would come back at the next launch.
    fn sync_stop(&mut self) -> bool {
        if let Err(e) = sync::SyncState::forget() {
            self.sync_status.error = Some(format!("Couldn't turn off sync: {e}"));
            return false;
        }
        self.sync = None;
        self.sync_confirm = None;
        self.sync_answer = None;
        self.sync_status = SyncStatus::default();
        self.sync_pair = false;
        self.sync_relays = None;
        self.sync_relays_note = None;
        true
    }

    /// Asks before a sync removes many songs from every device; further syncs wait for the answer.
    fn sync_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(n) = self.sync_confirm.take() else { return };
        let mut remove = None;
        egui::Modal::new("sync_confirm".into()).frame(lists::window_frame()).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(format!("Remove {n} items from all your devices?")).font(FontId::new(20.0, semibold())).color(TEXT));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Remove").clicked() {
                    remove = Some(true);
                }
                if ui.button("Keep them").clicked() {
                    remove = Some(false);
                }
            });
        });
        // the relays may have changed while this was asked, so both answers sync again rather than reuse that fetch
        match remove {
            Some(true) => {
                self.sync_answer = Some(n);
                self.sync_start();
            }
            Some(false) => {
                if let Some(st) = &self.sync {
                    sync::keep_removed(&mut self.lib, &st.snapshot, unix_now());
                }
                self.sync_start();
            }
            None => self.sync_confirm = Some(n),
        }
    }

    /// Asks before a pasted link replaces the key this device syncs with: the library goes to the new group.
    fn sync_replace_modal(&mut self, ctx: &egui::Context) {
        let Some((nsec, relays)) = self.sync_replace.take() else { return };
        let mut answer = None;
        let m = egui::Modal::new("sync_replace".into()).frame(lists::window_frame()).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new("Join another sync group?").font(FontId::new(20.0, semibold())).color(TEXT));
            ui.add_space(12.0);
            let note = "This device leaves its current group and sends its library to the new one. The old group keeps what it has";
            ui.label(RichText::new(note).size(13.0).color(TEXT2));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Join").clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        match answer {
            Some(true) => match self.sync_begin(nsec, relays) {
                Ok(()) => {
                    self.sync_join.clear();
                    self.sync_join_note = None;
                    self.sync_pair = false;
                    self.toast("Joined your other device");
                }
                Err(e) => self.sync_join_note = Some(e),
            },
            Some(false) => {}
            None if m.should_close() => {}
            None => self.sync_replace = Some((nsec, relays)),
        }
    }

    // ---------- per-frame logic ----------

    fn tick(&mut self, ctx: &egui::Context) {
        self.art.find_covers(self.lib.settings.find_covers);
        self.art.poll(ctx);
        // checked often while offline, so songs come back soon after the connection does
        let every = if self.offline { 5 } else { 30 };
        if self.net_checked.elapsed().as_secs() >= every && !self.busy.contains("net") {
            self.net_checked = Instant::now();
            self.spawn("net", || Msg::Online(sources::online()));
        }
        self.sync_tick();
        self.eq_tick(ctx);
        let hover = ctx.data_mut(|d| d.remove_temp::<String>(egui::Id::new(WARM)));
        let hover = hover.filter(|id| !matches!(self.current.as_ref().map(|t| &t.source), Some(Source::YouTube(cur)) if cur == id && self.playing()));
        if hover != self.hovered_song {
            self.hovered_song = hover.clone();
            if let Some(id) = hover {
                let t = Track { title: String::new(), artist: String::new(), source: Source::YouTube(id), duration: None, art: None, album: None };
                self.prepare(&t);
            }
        } else if self.hovered_song.is_none()
            && self.seek_hover.is_none()
            && self.playing()
            && self.duration().is_some_and(|d| d - self.position() < 30.0)
            && self.repeat != Repeat::One
            && let Some(next) = self.queue.get(self.qpos + 1).cloned()
        {
            self.prepare(&next);
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Local(v, albums) => {
                    self.busy.remove("local");
                    self.local_albums = albums;
                    self.local = v;
                    self.album_shelves = None;
                    library::changed();
                }
                Msg::YouTube(q, r) => {
                    if q != self.submitted {
                        continue;
                    }
                    self.busy.remove("yt");
                    match r {
                        Ok(v) => {
                            self.yt = v;
                            let top: Vec<Track> = self.yt.iter().take(2).cloned().collect();
                            self.warm_up(&top);
                            if let Some(first) = top.first() {
                                self.prepare(first);
                            }
                        }
                        Err(e) => self.toast(e),
                    }
                }
                Msg::ToolsMissing(m) => {
                    self.busy.remove("tools");
                    self.tools_missing = m;
                }
                Msg::YtDlpRefreshed(r) => {
                    self.busy.remove("yt-dlp");
                    match r {
                        // addresses the old one couldn't find are worth another try
                        Ok(true) => self.warm.retain(|_, (url, _)| !url.failed()),
                        Ok(false) => {}
                        Err(e) => eprintln!("sonavelt: yt-dlp wasn't checked for a newer version: {e}"),
                    }
                }
                Msg::Similar(generation, mix) => {
                    self.busy.remove("similar");
                    if generation != self.play_gen {
                        continue; // you've moved on
                    }
                    self.follow.finding = false;
                    let songs = recommend::follow_ups(mix, &self.lib, &self.queue);
                    let waiting = std::mem::take(&mut self.follow.waiting);
                    if songs.is_empty() {
                        if waiting {
                            self.toast("No similar songs found");
                        }
                        continue;
                    }
                    self.follow.added.extend(songs.iter().map(Track::key));
                    if let Some(order) = &mut self.shuffle {
                        order.extend(songs.iter().cloned());
                    }
                    self.warm_up(songs.first());
                    self.queue.extend(songs);
                    if waiting {
                        self.qpos += 1;
                        self.start();
                    }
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
                Msg::SearchStations(query, result) => {
                    if query == self.submitted {
                        self.busy.remove("search-stations");
                        match result {
                            Ok(stations) => self.found_stations = stations,
                            Err(e) if self.tab == Tab::Stations => self.toast(e),
                            Err(_) => {}
                        }
                    }
                }
                Msg::Radio(label, r) => {
                    if label != self.radio_label {
                        continue;
                    }
                    self.busy.remove("radio");
                    match r {
                        Ok(v) => {
                            // every logo starts loading now, not only once its card scrolls into view
                            for t in &v {
                                self.art.get(t);
                            }
                            self.set_radios(v);
                        }
                        Err(e) => self.toast(format!("Radio directory unreachable: {e}")),
                    }
                }
                Msg::Picks(list, why) => {
                    self.busy.remove("radio");
                    if self.radio_label == "Our picks" {
                        self.radio_why = why;
                        self.set_radios(list);
                    }
                }
                Msg::RadioCached(label, list) => {
                    self.busy.remove("radio-cached");
                    // only while the fresh list is still on its way, and still the one asked for
                    if let Some(v) = list.filter(|_| self.busy.contains("radio") && self.radio_label == label) {
                        for t in &v {
                            self.art.get(t);
                        }
                        self.set_radios(v);
                    }
                }
                Msg::Downloaded(t, result) => {
                    self.busy.remove("download");
                    self.downloads.pop_front();
                    match result {
                        Ok(()) => {
                            self.lib.downloads.push(t);
                            self.lib.save();
                        }
                        Err(e) => {
                            self.download_failures += 1;
                            self.toast(format!("{} · {e}", t.title));
                        }
                    }
                    if self.downloads.is_empty() {
                        match self.download_failures {
                            0 => self.toast("Saved for offline listening"),
                            n => self.toast(format!("{n} failed to download · Try again from the song or playlist")),
                        }
                    }
                    self.download_next();
                }
                Msg::MissingDownloads(missing) => {
                    self.busy.remove("check-downloads");
                    if !missing.is_empty() {
                        self.lib.downloads.retain(|t| !missing.contains(&t.key()));
                        self.lib.save();
                    }
                }
                Msg::Lengths(found) => {
                    self.busy.remove("lengths");
                    self.learn_lengths(&found);
                }
                Msg::Cache(result) => {
                    self.busy.remove("cache");
                    match result {
                        Ok(size) => self.cache_size = Some(size),
                        Err(e) => self.toast(format!("Couldn't clear playback cache · {e}")),
                    }
                }
                Msg::Removed(t, result) => {
                    self.busy.remove("remove");
                    match result {
                        Ok(()) => {
                            self.lib.downloads.retain(|d| d.source != t.source);
                            self.lib.save();
                            self.toast("Download removed");
                        }
                        Err(e) => self.toast(format!("Couldn't remove download · {e}")),
                    }
                }
                Msg::Eq(news) => self.eq_news(news),
                Msg::Offtopic(id, parts) => {
                    self.busy.remove("offtopic");
                    self.offtopic.insert(id, parts);
                }
                Msg::Lyrics(t, r) => {
                    self.busy.remove("lyrics");
                    // shown at once by length alone, then lined up by sound
                    if let Some(l) = r.as_ref().ok().filter(|l| align::needed(&t, l)) {
                        let l = Lyrics { length: l.length, artist: l.artist.clone(), title: l.title.clone(), ..Default::default() };
                        let t = t.clone();
                        self.spawn("lyric-fit", move || Msg::LyricFit(t.key(), align::lyric_fit(&t, &l)));
                    }
                    self.lyrics.insert(t.key(), r);
                }
                Msg::LyricFit(k, fit) => {
                    self.busy.remove("lyric-fit");
                    let edit = self.current.as_ref().is_some_and(|t| t.key() == k && sources::speed_edit(&t.title));
                    match (fit, self.lyrics.get_mut(&k)) {
                        (Some(fit), Some(Ok(l))) => {
                            l.lines = l.raw.iter().map(|(at, s)| ((at * fit.ratio + fit.offset).max(0.0), s.clone())).collect();
                            l.pace = fit.ratio;
                            l.synced = true;
                        }
                        // the words alone rather than a line lit seconds too early or late
                        (None, Some(Ok(l))) if edit => l.synced = false,
                        _ => {}
                    }
                }
                Msg::UpdateChecked(quiet, r) => {
                    self.busy.remove("update");
                    self.update = match r {
                        Ok(Some(rel)) => {
                            self.toast(format!("Sonavelt {} is out. See what's new under Notifications", rel.version));
                            self.bell_seen = false;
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
                    self.busy.remove("home");
                    // the first picks come in like a page opening, in place of their placeholders
                    if self.home.shelves.is_empty() && matches!(self.view, View::Home | View::Songs) {
                        self.view_since = self.ctx.input(|i| i.time);
                    }
                    if !home.has_songs() && self.home.has_songs() {
                        continue;
                    }
                    if !self.home.newer_than(1800) {
                        self.shown.clear();
                    }
                    if self.lib.feedback.impressions.len() > 3000 {
                        self.lib.feedback.impressions.retain(|_, n| *n > 1);
                    }
                    home.save();
                    self.home = home;
                    if self.view == View::Songs {
                        self.find_songs();
                    }
                    self.warm_home();
                }
                Msg::HeardFound(song, found, fav) => {
                    self.busy.remove("heard");
                    match found {
                        Some(t) if fav => {
                            if !self.lib.is_fav(&t) {
                                self.toggle_favorite(&t);
                            }
                            self.toast(format!("Added to favorites: {}", t.title));
                        }
                        Some(t) => self.play_now(t),
                        None => self.toast(format!("Couldn't find {song} on YouTube")),
                    }
                }
                Msg::Suggest(name, v) => {
                    self.busy.remove("suggest");
                    let now = self.ctx.input(|i| i.time);
                    let entry = self.suggest.entry(name).or_default();
                    (entry.0, entry.2) = (v, now);
                }
                Msg::Online(up) => {
                    self.busy.remove("net");
                    if self.offline == up {
                        self.toast(if up { "Back online" } else { "Offline: downloaded songs and your files still play" });
                    }
                    let back = up && self.offline;
                    self.offline = !up;
                    if back && self.home.stale() && self.lib.settings.music() {
                        self.refresh_home();
                    } else if back && self.view == View::Songs && self.lib.settings.music() {
                        self.more_songs(None);
                    }
                }
                Msg::Avatar(saved) => {
                    self.busy.remove("avatar");
                    match saved {
                        Some(Ok(picture)) => {
                            self.lib.profile.picture = picture;
                            self.lib.save();
                            self.avatar = avatar_texture(&self.ctx, &self.lib.profile.picture);
                        }
                        Some(Err(e)) => self.toast(e),
                        None => {}
                    }
                }
                Msg::ArtistPhotos(found, later) => {
                    self.busy.remove("photos");
                    later.iter().for_each(|n| _ = self.photos_asked.remove(&library::artist_key(n)));
                    self.artist_photos.extend(found);
                    library::changed();
                    if self.view == View::Artists {
                        let names = self.artist_names();
                        self.find_artist_photos(names);
                        self.find_artist_ideas();
                    } else if let View::Artist(name) = self.view.clone() {
                        self.find_artist_photos(vec![name]);
                    }
                }
                Msg::ArtistIdeas(ideas) => {
                    self.busy.remove("ideas");
                    // so their pages have the photo and the name as they write it
                    for (a, _) in &ideas {
                        self.artist_photos.entry(library::artist_key(&a.name)).or_insert_with(|| Some(a.clone()));
                    }
                    self.artist_ideas = ideas;
                }
                Msg::RadioLoved => {
                    if self.radio_label == "Our picks" {
                        self.load_picks();
                    }
                }
                Msg::AlbumTracks(name, r) => {
                    self.busy.remove("album");
                    if self.view == View::Album(name.clone()) {
                        self.album_problem = r.as_ref().err().cloned();
                    }
                    let tracks = r.unwrap_or_default();
                    if let Some(a) = self.album_picks.iter_mut().find(|a| a.title == name) {
                        a.tracks = tracks.clone();
                        self.album_shelves = None;
                    }
                    if self.view != View::Album(name) {
                        // another release was opened meanwhile
                        self.find_album_songs();
                    } else if self.songs.is_empty() {
                        self.songs = tracks;
                    }
                }
                Msg::Albums(artists, mut albums, more) => {
                    self.busy.remove("albums");
                    // the one on screen stays, also when its artist isn't among them anymore
                    if let View::Album(name) = &self.view
                        && let Some(open) = self.album_picks.iter().find(|a| &a.title == name)
                    {
                        albums.retain(|a| &a.title != name);
                        albums.push(open.clone());
                    }
                    if !albums.is_empty() {
                        self.album_picks = albums;
                        self.album_shelves = None;
                        self.albums_of = (!more).then(|| (artists, Instant::now()));
                    }
                    if more && matches!(self.view, View::Albums | View::Album(_)) {
                        self.find_albums();
                    }
                    if let View::Album(name) = self.view.clone()
                        && self.songs.is_empty()
                    {
                        self.songs = self.album_songs(&name);
                    }
                }
                Msg::ArtistTracks(key, r, complete) => {
                    if complete {
                        self.busy.remove("artist");
                        self.finding.remove(&key);
                    }
                    self.opened.found(&key, None, r.as_ref().map(|t| t.is_empty()));
                    self.artist_tracks.insert(key.clone(), r.unwrap_or_default());
                    library::changed();
                    if matches!(&self.view, View::Artist(name) if library::artist_key(name) == key) {
                        self.warm_artist(&key);
                    } else if self.view == View::Songs && self.lib.settings.music() {
                        self.more_songs(Some(&key));
                    }
                }
                Msg::ArtistAlbums(key, r) => {
                    self.busy.remove("artist albums");
                    self.finding.remove(&format!("{key}/"));
                    self.artist_albums.insert(key, r.unwrap_or_default());
                    library::changed();
                }
                Msg::ArtistAlbum(key, title, r) => {
                    self.busy.remove("artist album");
                    self.finding.remove(&format!("{key}/{title}"));
                    self.opened.found(&key, Some(&title), r.as_ref().map(|t| t.is_empty()));
                    if let (Ok(tracks), Some(a)) = (r, self.artist_albums.get_mut(&key).and_then(|all| all.iter_mut().find(|a| a.title == title))) {
                        a.tracks = tracks.clone();
                        library::changed();
                        if self.opened.shows(&key, &title) {
                            self.warm_first(&tracks);
                        }
                    }
                }
                Msg::ArtistsFound(words, found) => {
                    self.busy.remove("find artists");
                    if self.artist_search.asked(&words) {
                        (self.artist_search.of, self.artist_search.found) = (words, found);
                    }
                }
                Msg::PlayedBefore(songs) => {
                    self.busy.remove("heard");
                    self.heard.extend(songs.into_iter().map(|(id, t)| (format!("y:{id}"), t)));
                    library::changed();
                    if self.view == View::Artists {
                        let names = self.artist_names();
                        self.find_artist_photos(names);
                    }
                }
                Msg::ImportFailed(e) => {
                    self.busy.remove("import");
                    self.importing = None;
                    self.toast(e);
                }
                Msg::ImportListed(list) => {
                    self.busy.remove("import");
                    let since = self.importing.as_ref().map_or(self.ctx.input(|i| i.time), |j| j.since);
                    let mut job = Importing::new(&list.name, list.songs.len(), since);
                    job.cover = list.cover;
                    let done = job.done.clone();
                    self.importing = Some(job);
                    let (name, album) = (list.name, list.album);
                    self.spawn("import", move || {
                        let mut tracks = sources::find_on_youtube(list.songs, &done);
                        if album {
                            for t in &mut tracks {
                                t.album = Some(name.clone());
                            }
                        }
                        Msg::Imported(Some(name), tracks)
                    });
                }
                Msg::Imported(title, tracks) => {
                    self.busy.remove("import");
                    let job = self.importing.take();
                    if tracks.is_empty() {
                        self.toast("None of those songs were found on YouTube");
                    } else {
                        let base = title.unwrap_or_else(|| "YouTube playlist".into());
                        let name =
                            (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} {n}") }).find(|n| !self.lib.playlists.contains_key(n)).unwrap();
                        let wanted = job.as_ref().map_or(0, |j| j.total);
                        self.toast(if wanted > tracks.len() {
                            format!("Added {name} · found {} of {wanted} songs", tracks.len())
                        } else {
                            format!("Added {name} · {}", count(tracks.len(), "song"))
                        });
                        if let Some(cover) = job.and_then(|j| j.cover) {
                            self.lib.covers.insert(name.clone(), cover);
                        }
                        self.lib.playlists.insert(name.clone(), tracks);
                        self.lib.save();
                        self.fresh = Some((name.clone(), self.ctx.input(|i| i.time)));
                        self.set_view(View::Playlist(name));
                    }
                }
                Msg::StationMoved(generation, dead, found) => {
                    self.busy.remove("moved");
                    self.buffering = false;
                    match found.filter(|_| generation == self.play_gen && !self.tube.lead) {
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
                            self.station_retried = true; // one move per play
                        }
                        None if generation == self.play_gen => self.toast("This station is offline right now"),
                        None => {}
                    }
                }
                Msg::Elsewhere(json) => {
                    self.busy.remove("elsewhere");
                    self.found_elsewhere(json);
                }
                Msg::SyncFetched(r) => {
                    self.busy.remove("sync");
                    self.sync_status.running = false;
                    // an answer is for the fetch that followed it, whatever that fetch brings back
                    let answer = self.sync_answer.take();
                    match r {
                        Ok(remote) => {
                            self.sync_status.answered = remote.answered.len();
                            if remote.answered.is_empty() {
                                self.sync_status.error = Some("Waiting for a connection".into());
                            } else {
                                self.sync_run(remote, answer);
                            }
                        }
                        Err(e) => self.sync_status.error = Some(e),
                    }
                }
                Msg::Listens(token, sent) => self.listens_sent(&token, sent),
                Msg::Server(changed) => self.server_read(changed),
                Msg::ServerJoined(joined) => self.server_joined(joined),
                Msg::ListensJoined(token, user) => self.listens_joined(token, user),
                Msg::SyncPublished(accepted) => {
                    self.busy.remove("sync");
                    self.sync_status.running = false;
                    // a relay that answered the fetch but refused the docs isn't keeping this device's changes
                    self.sync_status.answered = accepted.len();
                    if let Some(st) = self.sync.as_mut().filter(|_| !accepted.is_empty()) {
                        let now = unix_now();
                        st.last_sync = now;
                        if self.sync_full {
                            st.last_full = now;
                        }
                        self.sync_status.last_ok = now;
                        self.elsewhere.sent = self.elsewhere.sent.max(self.elsewhere.sending);
                        self.sync_status.error = st.save().err().map(|e| format!("Couldn't save sync state: {e}"));
                    } else {
                        // the relays still differ, so the next sync sends the same docs again
                        self.sync_status.error = Some("No relay took the changes".into());
                    }
                }
                Msg::Videos(q, more, r) => self.videos_found(q, more, r),
                Msg::VideoPage(id, r) => self.video_page_ready(&id, r),
                Msg::Dislikes(id, n) => self.dislikes_found(&id, n),
                Msg::Channel(id, r) => self.channel_found(id, r),
                Msg::ChannelPart(key, further, r) => self.channel_part_found(key, further, r),
                Msg::ChannelAbout(id, r) => self.channel_about_found(id, r),
                Msg::News(found) => self.news_found(found),
                Msg::Channels(found) => self.named_channels(found),
                Msg::Subtitles(id, key, cues) => self.subtitles_ready(&id, &key, cues),
                Msg::Brought(r) => self.brought(r),
                Msg::VideoNames(ids, found) => self.names_found(ids, found),
                Msg::LinkedList(id, r) => self.linked_found(id, r),
                Msg::Comments(id, part, r) => {
                    self.busy.remove("comments");
                    if let Some((_, _, talk)) = self.tube.talk().filter(|t| t.0 == id) {
                        talk.answer(part, r);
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
        // Count frames the device consumed. Buffering, pauses and seeking earn no listening time.
        let elapsed = self.engine.as_ref().map_or(0.0, |e| e.elapsed_audio());
        let heard = (elapsed - self.last_audio).max(0.0);
        self.last_audio = elapsed;
        self.heard_here();
        if let Some(t) = self.current.as_ref().filter(|_| !self.private && heard > 0.0) {
            *self.lib.listened.entry(t.key()).or_default() += heard;
            // a play counts after 30 s, or half of a shorter song; a quick test listen doesn't
            self.session_heard.0 += heard;
            let needed = t.duration.map_or(30.0, |d| (d / 2.0).min(30.0));
            if !self.session_heard.1 && self.session_heard.0 >= needed {
                self.session_heard.1 = true;
                let t = t.clone();
                self.lib.listened_to(&t);
                if let Source::Server(id) = &t.source {
                    subsonic::played(id);
                }
            }
            if let Some(t) = self.current.clone() {
                self.listen_tick(&t, self.session_heard.0);
            }
        }
        // a song that came without its length has it from now on
        if heard > 0.0
            && let Some(secs) = self.duration().filter(|d| *d > 0.0)
            && let Some(t) = self.current.as_ref().filter(|t| t.duration.is_none() && !t.is_radio())
        {
            self.learn_lengths(&HashMap::from([(t.key(), secs)]));
        }
        self.find_lengths();
        self.listens_send();
        if self.home_again && !self.busy.contains("home") && self.lib.settings.music() {
            self.home_again = false;
            self.refresh_home();
        }
        if self.view == View::Home && self.home_checked.elapsed() >= Duration::from_secs(900) {
            self.home_checked = Instant::now();
            if self.home.stale() {
                self.refresh_home();
            }
        }
        // it only asks once a day; an app left open for weeks gets there too
        if self.tools_checked.elapsed() >= Duration::from_secs(3600) {
            self.tools_checked = Instant::now();
            self.spawn("yt-dlp", || Msg::YtDlpRefreshed(tools::refresh_ytdlp()));
        }
        if elapsed >= 1.0 && self.follow.asked != self.play_gen && self.qpos + 1 >= self.queue.len() && self.playing() && self.keeps_playing() {
            self.find_similar();
        }
        // Give the clicked song the network first, then resolve the next one while it plays.
        if elapsed >= 1.0
            && elapsed - heard < 1.0
            && let Some(next) = self.queue.get(self.qpos + 1).cloned()
        {
            self.warm_up([&next]);
        }
        self.last_time = now;

        if let Ok(e) = &mut self.engine {
            e.expire_prepared();
            if let Some(err) = e.take_error() {
                e.stop();
                if !self.station_fallback() {
                    // what ffmpeg says of a server has its address in it, with the sign-in
                    let server = matches!(self.current.as_ref().map(|t| &t.source), Some(Source::Server(_)));
                    self.toast(if server { "Your music server didn't play it".into() } else { format!("Can't play: {err}") });
                }
            } else if e.ended() && !self.tube.lead {
                let station = self.current.as_ref().is_some_and(Track::is_radio);
                if !e.resume(station) {
                    if station {
                        e.stop();
                        if !self.station_fallback() {
                            self.toast("The station stopped sending");
                        }
                    } else {
                        self.next(true);
                    }
                }
            }
        }
        self.tube_tick();
        self.skip_tick();
        self.crossfade_tick();
        self.follow_tick();
        let playing = self.playing();
        let rms = self.engine.as_ref().ok().filter(|_| playing).map(|e| e.levels().iter().sum::<f32>() / 2.0).unwrap_or(0.0);
        let target = ((20.0 * rms.max(1e-5).log10() + 36.0) / 30.0).clamp(0.0, 1.0);
        self.level += (target - self.level) * (1.0 - (-dt / 0.08).exp());

        // sharp covers of this song and the next, ready before Now playing is opened
        for t in [self.song().cloned(), self.after(true).and_then(|i| self.queue.get(i).cloned())].into_iter().flatten() {
            self.art.get_hi(&t);
        }
        let cur = self.face();
        let palette = self.lib.settings.palette;
        let (grid, accent) = match cur.as_ref().and_then(|t| self.art.get(t)) {
            Some(a) if palette == Palette::Artwork => (a.grid, a.accent),
            _ => viz::palette(palette),
        };
        let fading = self.aura.update(&grid, accent, dt);
        self.tray_tick();
        self.poll_radio_now();
        self.mpris_tick();
        // the aura drifts continuously; when idle it only needs a few frames a second, and the YouTube side has none
        if self.tube.side == tube::Side::YouTube && self.view != View::Settings {
            ctx.request_repaint_after(Duration::from_millis(500));
        } else if playing || self.buffering {
            lively(ctx);
        } else {
            // the background drifts less than a shade in a quarter of a second
            let drifts = self.lib.settings.motion && self.lib.settings.background != Background::Solid && ctx.input(|i| i.focused);
            ctx.request_repaint_after(Duration::from_millis(if fading {
                33
            } else if drifts {
                250
            } else {
                500
            }));
        }
    }

    fn toggle_mute(&mut self) {
        self.lib.toggle_mute();
        if let Ok(e) = &self.engine {
            e.set_volume(self.lib.volume);
        }
        self.lib.save();
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.recording_shortcut.is_some() && (self.view != View::Settings || self.category != Category::Shortcuts) {
            self.recording_shortcut = None;
        }
        if self.view != View::Settings || self.category != Category::Music {
            self.listens.close();
        }
        if (self.view != View::Settings || self.category != Category::Profile) && (self.sync_pair || self.sync_relays.is_some() || !self.sync_join.is_empty()) {
            // the pairing code and a pasted link are secrets: they go when the section closes
            self.sync_pair = false;
            self.sync_join.clear();
            self.sync_join_note = None;
            self.sync_relays = None;
            self.sync_relays_note = None;
        }
        if let Some(action) = self.recording_shortcut {
            let captured = ctx.input_mut(|i| {
                let pos = i.events.iter().position(|e| matches!(e, egui::Event::Key { pressed: true, repeat: false, .. }))?;
                let egui::Event::Key { key, modifiers, .. } = i.events.remove(pos) else { return None };
                i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
                Some((key, modifiers))
            });
            if let Some((key, m)) = captured {
                if key == Key::Escape {
                    self.recording_shortcut = None;
                } else {
                    let binding = Binding { ctrl: m.ctrl || m.command, alt: m.alt, shift: key != Key::Questionmark && m.shift, key: key.name().to_owned() };
                    let text = binding.label();
                    self.shortcut_note = self.lib.settings.shortcuts.set(action, Some(binding)).map(|other| format!("{text} moved from {}", other.label()));
                    self.lib.save();
                    self.recording_shortcut = None;
                }
            }
            return;
        }
        let typing = ctx.egui_wants_keyboard_input();
        // Run shortcuts with Ctrl/Alt even inside a text box; plain keys wait until nothing is typed.
        let fired = Action::ALL.into_iter().find(|&action| {
            let Some(b) = self.lib.settings.shortcuts.get(action) else { return false };
            if typing && !b.has_mods() {
                return false;
            }
            let allow_repeat = matches!(action, Action::SeekBack | Action::SeekForward | Action::VolumeUp | Action::VolumeDown);
            consume_binding(ctx, b, allow_repeat)
        });
        if let Some(action) = fired {
            self.run_action(ctx, action);
            return;
        }
        // the mouse's side buttons move through pages, like a browser
        let (back, fwd) = ctx.input(|i| (i.pointer.button_pressed(egui::PointerButton::Extra1), i.pointer.button_pressed(egui::PointerButton::Extra2)));
        if back || fwd {
            self.go(fwd);
            return;
        }
        if typing {
            return;
        }
        self.video_keys(ctx);
        if !self.lib.settings.shortcuts.uses_plain_key("Slash") && consume_binding(ctx, &Binding::plain("Slash"), false) {
            self.run_action(ctx, Action::Search);
        }
    }

    fn run_action(&mut self, ctx: &egui::Context, action: Action) {
        if self.tube.side == tube::Side::YouTube && action == Action::Search {
            return self.focus_video_search(ctx);
        }
        if self.on_video() {
            match action {
                Action::PlayPause => return self.toggle_video(),
                Action::SeekBack => return self.skip_video(-5.0),
                Action::SeekForward => return self.skip_video(5.0),
                Action::Next => return self.next_video(),
                Action::Prev => return self.last_video(),
                // about the song, which isn't what you're looking at
                Action::Favorite | Action::Lyrics | Action::Queue => return,
                _ => {}
            }
        }
        let about_songs = matches!(
            action,
            Action::PlayPause | Action::SeekBack | Action::SeekForward | Action::Next | Action::Prev | Action::Favorite | Action::Lyrics | Action::Queue
        );
        if about_songs && !self.lib.settings.music() {
            return;
        }
        match action {
            Action::PlayPause => self.toggle_play(),
            Action::SeekBack => self.seek(self.position() - 5.0),
            Action::SeekForward => self.seek(self.position() + 5.0),
            Action::VolumeUp | Action::VolumeDown => {
                let d = if action == Action::VolumeUp { 0.05 } else { -0.05 };
                self.lib.volume = (self.lib.volume + d).clamp(0.0, 1.0);
                if let Ok(e) = &self.engine {
                    e.set_volume(self.lib.volume);
                }
            }
            Action::Mute => self.toggle_mute(),
            Action::Next => self.next(false),
            Action::Prev => self.prev(),
            Action::Favorite => {
                if let Some(t) = self.current.clone() {
                    self.toggle_favorite(&t);
                }
            }
            Action::Lyrics => self.set_view(View::NowPlaying),
            Action::Queue => self.panel = !self.panel,
            Action::Search => {
                self.set_view(View::YouTube);
                ctx.memory_mut(|m| m.request_focus(egui::Id::new(SEARCH)));
            }
            Action::PageBack => self.go(false),
            Action::PageForward => self.go(true),
            Action::Help => self.keys_open = !self.keys_open,
        }
    }

    // ---------- UI ----------

    fn nav(&mut self, ui: &mut Ui) {
        let accent = self.aura.accent;
        ui.spacing_mut().item_spacing.y = 2.0;
        self.brand(ui);
        ui.add_space(16.0);
        for (ic, label, v) in [(icon::HOUSE, "Home", View::Home), (icon::MAGNIFYING_GLASS, "Search", View::YouTube), (icon::RADIO, "Radio", View::Radio)] {
            let top = ui.cursor().top();
            let go = nav_item(ui, ic, label, None, self.view == v, None, accent);
            let mark = match v {
                View::YouTube => "search",
                View::Radio => "radio",
                _ => "home",
            };
            self.marks.insert(mark, Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top() - 2.0));
            if go {
                if v == View::YouTube {
                    self.yt_query.clear();
                }
                self.set_view(v);
            }
        }
        ui.add_space(14.0);
        let discover = ui.cursor().top();
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new("Discover").font(FontId::new(14.0, semibold())).color(TEXT2));
        });
        ui.add_space(6.0);
        for (ic, label, v) in [(icon::USER, "Artists", View::Artists), (icon::MUSIC_NOTES, "Songs", View::Songs), (icon::VINYL_RECORD, "Albums", View::Albums)]
        {
            let here = self.view == v || (v == View::Albums && matches!(self.view, View::Album(_) | View::OwnAlbum(_)));
            if nav_item(ui, ic, label, None, here, None, accent) {
                self.set_view(v);
            }
        }
        self.marks.insert("discover", Rect::from_x_y_ranges(ui.max_rect().x_range(), discover..=ui.cursor().top() - 2.0));
        ui.add_space(16.0);
        ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, HAIR));
        ui.add_space(14.0);
        let library = Rect::from_x_y_ranges(ui.max_rect().x_range(), ui.cursor().top()..=ui.max_rect().bottom());
        self.marks.insert("library", library);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new("Your library").font(FontId::new(14.0, semibold())).color(TEXT2));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let plus = icon_btn(ui, icon::PLUS, None, 30.0).on_hover_text("New playlist or import");
                egui::Popup::menu(&plus).show(|ui| {
                    if ui.button(format!("{}  New playlist", icon::PLAYLIST)).clicked() {
                        self.naming = Some(true);
                    }
                    if ui.button(format!("{}  Import from Spotify, YouTube or a file", icon::DOWNLOAD_SIMPLE)).clicked() {
                        self.import_modal = Some((String::new(), true));
                    }
                });
            });
        });
        ui.add_space(6.0);
        if self.naming.is_some() {
            self.new_playlist_button(ui);
            ui.add_space(4.0);
        }
        let status = usize::from(self.offline) + usize::from(!self.downloads.is_empty());
        let scroll_h = (ui.available_height() - 16.0 - 32.0 * status as f32).max(0.0);
        egui::ScrollArea::vertical().max_height(scroll_h).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let fav = (icon::HEART, FAVORITES_TILE);
            if lib_item(ui, &mut self.art, fav, &[], "Favorites", &count(self.lib.favorites.len(), "song"), self.view == View::Favorites, false, accent)
                .clicked()
            {
                self.set_view(View::Favorites);
            }
            if let Some(job) = &self.importing {
                import_row(ui, job, accent);
            }
            let fresh = self.fresh.clone().map(|(name, at)| (name, ui.input(|i| i.time) - at)).filter(|(_, age)| *age < 3.0);
            let mut dropped: Option<(String, Vec<Track>)> = None;
            // the rows in sight and the next few: with many playlists, reading them all each frame shows
            let sight = ui.clip_rect().y_range().expand(224.0);
            for name in self.lib.playlist_names() {
                let near = sight.contains(ui.cursor().top());
                let covers = if near { self.lib.playlist_covers(&name) } else { vec![] };
                let n = self.lib.playlists[&name].len();
                let v = View::Playlist(name.clone());
                let pinned = self.lib.pinned.contains(&name);
                let meta = count(n, "song");
                let resp = lib_item(ui, &mut self.art, (icon::PLAYLIST, white(24)), &covers, &name, &meta, self.view == v, pinned, accent);
                // a playlist an import just made glows once and fades, so you see where it went
                if let Some((_, age)) = fresh.as_ref().filter(|(n, _)| *n == name) {
                    if *age < 0.1 {
                        resp.scroll_to_me(None);
                    }
                    ui.painter().rect_filled(resp.rect, 8, accent.gamma_multiply(0.24 * (1.0 - *age as f32 / 3.0)));
                    ui.ctx().request_repaint();
                }
                // the playing marker follows the song into the sidebar
                if near
                    && let Some(cur) = &self.current
                    && self.lib.playlists[&name].iter().any(|t| t.source == cur.source)
                {
                    let x = resp.rect.right() - if pinned { 44.0 } else { 20.0 };
                    viz::eq(ui.painter(), pos2(x, resp.rect.center().y), ui.input(|i| i.time) as f32, self.level, self.playing(), accent);
                }
                if resp.dnd_hover_payload::<DragTracks>().is_some() {
                    ui.painter().rect_stroke(resp.rect, 8, Stroke::new(1.5, accent), egui::StrokeKind::Inside);
                }
                if let Some(payload) = resp.dnd_release_payload::<DragTracks>() {
                    dropped = Some((name.clone(), payload.tracks.clone()));
                }
                if resp.clicked() {
                    self.set_view(v);
                }
                self.playlist_menu(&resp, &name);
            }
            if let Some((name, tracks)) = dropped {
                let n = tracks.len();
                self.lib.playlists.entry(name.clone()).or_default().extend(tracks);
                self.lib.save();
                self.toast(if n == 1 { format!("Added to {name}") } else { format!("Added {n} songs to {name}") });
            }
            let heard = self.lib.radio_songs.iter().map(|(_, s)| s.to_lowercase()).collect::<HashSet<_>>().len();
            for (ic, label, meta, v) in [
                (icon::CLOCK_COUNTER_CLOCKWISE, "Recently played", count(self.lib.recent.len(), "song"), View::Recent),
                (icon::BROADCAST, "Heard on radio", count(heard, "song"), View::Heard),
            ] {
                if lib_item(ui, &mut self.art, (ic, white(24)), &[], label, &meta, self.view == v, false, accent).clicked() {
                    self.set_view(v);
                }
            }
        });
        if status > 0 {
            ui.add_space(6.0);
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, HAIR));
            ui.add_space(8.0);
        }
        // what's going on in the background: no connection, songs downloading
        if self.offline {
            status_line(ui, icon::WIFI_SLASH, "Offline", "Downloaded songs and your files still play");
        }
        if let Some(t) = self.downloads.front() {
            let what = format!("Downloading · {} left", self.downloads.len());
            let title = t.title.clone();
            if status_line(ui, icon::DOWNLOAD_SIMPLE, &what, &format!("{title}\nClick to cancel the rest")).clicked() {
                self.downloads.truncate(1);
            }
        }
    }

    /// The logo and the name, and the way between Music and YouTube beside them.
    fn brand(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.add_space(4.0);
            ui.add(egui::Image::new((self.logo.id(), Vec2::splat(28.0))));
            let mut word = egui::text::LayoutJob::default();
            word.append(
                "Sonavelt",
                0.0,
                egui::TextFormat { font_id: FontId::new(22.0, semibold()), color: TEXT, extra_letter_spacing: -0.4, ..Default::default() },
            );
            ui.label(word);
            self.mode_button(ui);
        });
    }

    fn export_playlist(&mut self, name: &str) {
        let list = self.lib.playlists.get(name).cloned().unwrap_or_default();
        if list.is_empty() {
            return;
        }
        let dir = dirs::audio_dir().or_else(dirs::home_dir).unwrap_or_default();
        // characters Windows doesn't allow in file names, not only path separators
        let stem = name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "-");
        // never overwrite a file that's already there
        let path = (1..).map(|n| dir.join(if n == 1 { format!("{stem}.m3u") } else { format!("{stem} {n}.m3u") })).find(|p| !p.exists()).unwrap();
        match std::fs::write(&path, library::to_m3u(&list)) {
            Ok(()) => self.toast(format!("Exported to {}", path.display())),
            Err(e) => self.toast(format!("Couldn't export: {e}")),
        }
    }

    fn playlist_menu(&mut self, resp: &egui::Response, name: &str) {
        #[derive(Clone, Copy)]
        enum Act {
            Play,
            Add,
            Download,
            Pin,
            Rename,
            Export,
            Delete,
        }
        let mut act = None;
        let pinned = self.lib.pinned.contains(name);
        // copied only when it's played or downloaded: this runs for every playlist in the sidebar, every frame
        let tracks = self.lib.playlists.get(name).map_or(&[][..], Vec::as_slice);
        resp.context_menu(|ui| {
            let has_online = tracks.iter().any(|t| matches!(t.source, Source::YouTube(_)));
            ui.set_min_width(176.0);
            if !tracks.is_empty() && ui.button(format!("{}  Play", icon::PLAY)).clicked() {
                act = Some(Act::Play);
            }
            if ui.button(format!("{}  Add songs", icon::PLUS)).clicked() {
                act = Some(Act::Add);
            }
            if has_online && ui.button(format!("{}  Download offline", icon::DOWNLOAD_SIMPLE)).clicked() {
                act = Some(Act::Download);
            }
            ui.separator();
            let pin_label = if pinned { "Unpin" } else { "Pin to top" };
            if ui.button(format!("{}  {pin_label}", icon::PUSH_PIN)).clicked() {
                act = Some(Act::Pin);
            }
            if ui.button(format!("{}  Rename", icon::PENCIL_SIMPLE)).clicked() {
                act = Some(Act::Rename);
            }
            if !tracks.is_empty() && ui.button(format!("{}  Export as M3U", icon::EXPORT)).clicked() {
                act = Some(Act::Export);
            }
            ui.separator();
            if ui.button(RichText::new(format!("{}  Delete playlist", icon::TRASH)).color(HEART_RED)).clicked() {
                act = Some(Act::Delete);
            }
        });
        match act {
            Some(Act::Play) => self.play_list(tracks.to_vec(), 0),
            Some(Act::Add) => {
                self.picker = Some(name.to_owned());
                self.pick_query.clear();
            }
            Some(Act::Download) => {
                let tracks = tracks.to_vec();
                self.download(&tracks);
            }
            Some(Act::Pin) => {
                if pinned {
                    self.lib.pinned.remove(name);
                } else {
                    self.lib.pinned.insert(name.to_owned());
                }
                self.lib.save();
            }
            Some(Act::Rename) => self.renaming = Some((name.to_owned(), name.to_owned(), true)),
            Some(Act::Export) => self.export_playlist(name),
            Some(Act::Delete) => {
                self.lib.delete_playlist(name);
                self.lib.save();
                if self.view == View::Playlist(name.to_owned()) {
                    self.set_view(View::Favorites);
                }
            }
            None => {}
        }
    }

    fn rename_modal(&mut self, ctx: &egui::Context) {
        let Some((old, mut draft, first)) = self.renaming.take() else { return };
        let mut keep = true;
        let mut confirm = false;
        let trimmed = draft.trim();
        let taken = trimmed != old && self.lib.playlists.contains_key(trimmed);
        let valid = !trimmed.is_empty() && !taken;
        let m = egui::Modal::new("rename_playlist".into()).frame(lists::window_frame()).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.label(RichText::new("Rename playlist").font(FontId::new(20.0, semibold())).color(TEXT));
            ui.add_space(12.0);
            let r = ui.add(input(&mut draft, "Playlist name", f32::INFINITY, 15.0));
            if first {
                r.request_focus();
            }
            if taken {
                ui.add_space(4.0);
                ui.label(RichText::new("A playlist with that name already exists").size(12.0).color(HEART_RED));
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.add_enabled(valid, egui::Button::new("Save")).clicked() || (valid && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                    confirm = true;
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        if confirm && let Some(new_name) = self.lib.rename_playlist(&old, &draft) {
            self.lib.save();
            let rename_view = |v: &mut View| {
                if matches!(v, View::Playlist(n) if n == &old) {
                    *v = View::Playlist(new_name.clone());
                }
            };
            rename_view(&mut self.view);
            for v in self.back.iter_mut().chain(self.fwd.iter_mut()) {
                rename_view(v);
            }
            if self.picker.as_deref() == Some(old.as_str()) {
                self.picker = Some(new_name);
            }
        } else if keep && !m.should_close() {
            self.renaming = Some((old, draft, false));
        }
    }

    fn import_playlist_file(&mut self, path_str: &str) -> bool {
        let path = std::path::PathBuf::from(path_str.trim().trim_matches('"'));
        let Ok(text) = std::fs::read_to_string(&path) else {
            self.toast("Couldn't read that file");
            return false;
        };
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Imported".into());
        let is_csv = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv"));
        if is_csv {
            let entries = library::from_spotify_csv(&text);
            if entries.is_empty() {
                self.toast("No songs found in that CSV");
                return false;
            }
            if self.busy.contains("import") {
                self.toast("Still importing the last one");
                return false;
            }
            // each is a search on YouTube, which refuses for a while when asked too often
            const MOST: usize = 150;
            if entries.len() > MOST {
                self.toast(format!("Importing the first {MOST} of {} songs", entries.len()));
            }
            let entries: Vec<_> = entries.into_iter().take(MOST).collect();
            let job = Importing::new(&stem, entries.len(), self.ctx.input(|i| i.time));
            let done = job.done.clone();
            self.importing = Some(job);
            self.spawn("import", move || Msg::Imported(Some(stem), sources::find_on_youtube(entries, &done)));
            true
        } else {
            let tracks = library::from_m3u(&text);
            if tracks.is_empty() {
                self.toast("No songs found in that playlist");
                return false;
            }
            let base = stem;
            let name = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} {n}") }).find(|n| !self.lib.playlists.contains_key(n)).unwrap();
            self.toast(format!("Imported {} into {name}", count(tracks.len(), "song")));
            self.lib.playlists.insert(name.clone(), tracks);
            self.lib.save();
            self.set_view(View::Playlist(name));
            true
        }
    }

    /// A public Spotify playlist or album, saved as a playlist of the same songs found on YouTube.
    fn import_spotify(&mut self, url: &str) {
        if self.busy.contains("import") {
            return self.toast("Still importing the last one");
        }
        self.importing = Some(Importing::new("Spotify playlist", 0, self.ctx.input(|i| i.time)));
        let url = url.to_string();
        self.spawn("import", move || match sources::spotify_list(&url) {
            Ok(list) => Msg::ImportListed(list),
            Err(e) => Msg::ImportFailed(e),
        });
    }

    /// A YouTube playlist link, saved as a playlist under its own name.
    fn import_youtube(&mut self, url: &str) {
        if self.busy.contains("import") {
            return self.toast("Still importing the last one");
        }
        self.importing = Some(Importing::new("YouTube playlist", 0, self.ctx.input(|i| i.time)));
        let url = url.to_string();
        self.spawn("import", move || match sources::youtube_search(&url, 0) {
            Ok(tracks) => Msg::Imported(sources::youtube_playlist_title(&url), tracks),
            Err(e) => Msg::ImportFailed(e),
        });
    }

    fn path_modals(&mut self, ctx: &egui::Context) {
        if let Some((mut path, first)) = self.import_modal.take() {
            let mut keep = true;
            let mut go = false;
            let m = egui::Modal::new("import_playlist".into()).frame(lists::window_frame()).show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(RichText::new("Import playlist").font(FontId::new(20.0, semibold())).color(TEXT));
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Paste a Spotify or YouTube playlist link, or the path to an .m3u, .m3u8 or Spotify export .csv file")
                        .size(13.0)
                        .color(TEXT2),
                );
                ui.add_space(10.0);
                let r = ui.add(input(&mut path, "https://open.spotify.com/playlist/…", f32::INFINITY, 14.0));
                if first {
                    r.request_focus();
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!path.trim().is_empty(), egui::Button::new("Import")).clicked()
                        || (!path.trim().is_empty() && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                    {
                        go = true;
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
            if go && sources::spotify_link(&path).is_some() {
                self.import_spotify(&path);
            } else if go && path.trim().starts_with("http") && path.contains("list=") {
                self.import_youtube(path.trim());
            } else if go {
                let _ = self.import_playlist_file(&path);
            } else if keep && !m.should_close() {
                self.import_modal = Some((path, false));
            }
        }
        if let Some((mut path, first)) = self.restore_modal.take() {
            let mut keep = true;
            let mut go = false;
            let m = egui::Modal::new("restore_library".into()).frame(lists::window_frame()).show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(RichText::new("Restore backup").font(FontId::new(20.0, semibold())).color(TEXT));
                ui.add_space(4.0);
                ui.label(RichText::new("Enter the path to a Sonavelt library backup .json file").size(13.0).color(TEXT2));
                ui.add_space(10.0);
                let r = ui.add(input(&mut path, "/path/to/sonavelt-backup.json", f32::INFINITY, 14.0));
                if first {
                    r.request_focus();
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(!path.trim().is_empty(), egui::Button::new("Restore")).clicked()
                        || (!path.trim().is_empty() && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                    {
                        go = true;
                    }
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
            if go {
                let p = std::path::PathBuf::from(path.trim().trim_matches('"'));
                match Library::restore_from(&p) {
                    Ok(lib) => 'restore: {
                        // the backup is older than what was synced: add to the relays' docs, remove nothing. The
                        // empty snapshot is saved first, so a smaller library is never on disk beside the old one
                        if let Some(st) = &mut self.sync {
                            let old = std::mem::take(&mut st.snapshot);
                            if let Err(e) = st.save() {
                                st.snapshot = old;
                                self.toast(format!("Couldn't save sync state: {e}"));
                                break 'restore;
                            }
                            self.sync_confirm = None;
                            self.sync_due = Instant::now();
                        }
                        // an unreadable library is kept under its own name before the backup can take its place
                        let kept = self.lib.load_failed;
                        if kept && let Err(e) = self.lib.set_aside(|| Ok(())) {
                            self.toast(format!("Couldn't keep your unreadable library, so the backup wasn't restored: {e}"));
                            break 'restore;
                        }
                        self.lib = lib;
                        self.lib.save();
                        if !self.lib.downloads.is_empty() {
                            let saved = self.lib.downloads.clone();
                            self.spawn("check-downloads", move || check_downloads(saved));
                        }
                        self.avatar = avatar_texture(&self.ctx, &self.lib.profile.picture);
                        self.ctx.set_zoom_factor(self.lib.settings.ui_scale);
                        self.apply_sound();
                        self.toast(if kept { "Library restored from backup, and the unreadable one was kept" } else { "Library restored from backup" });
                    }
                    Err(e) => self.toast(e),
                }
            } else if keep && !m.should_close() {
                self.restore_modal = Some((path, false));
            }
        }
        if self.reset_modal {
            let mut go = false;
            let m = egui::Modal::new("reset_library".into()).frame(lists::window_frame()).show(ctx, |ui| {
                ui.set_width(400.0);
                ui.label(RichText::new("Reset music library?").font(FontId::new(20.0, semibold())).color(TEXT));
                ui.add_space(4.0);
                let what = "Removes your favorites, playlists, list of downloads and music history. Files, settings and videos stay.";
                let devices = if self.sync.is_some() { " Sync is on, so your other devices lose them too." } else { "" };
                ui.label(RichText::new(format!("{what}{devices}")).size(13.0).color(TEXT2));
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    go = ui.button("Reset").clicked();
                    if ui.button("Cancel").clicked() {
                        self.reset_modal = false;
                    }
                });
            });
            if go {
                self.reset_library();
            }
            if go || m.should_close() {
                self.reset_modal = false;
            }
        }
    }

    fn reset_library(&mut self) {
        self.lib.reset_music();
        // what plays goes on, alone
        self.queue.truncate(self.qpos + 1);
        self.queue.drain(..self.qpos.min(self.queue.len()));
        self.qpos = 0;
        self.lib.save();
        self.album_picks.clear();
        self.song_picks = Default::default();
        self.album_shelves = None;
        self.albums_of = None;
        self.artist_ideas.clear();
        self.sync_due = Instant::now();
        self.scan();
        self.refresh_home();
        self.toast("Music library reset");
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

    fn scrub(&mut self, ui: &Ui, bar: &egui::Response, jump: Option<f32>, duration: f64) {
        if let Some(f) = jump {
            self.seek_hover = Some(f as f64 * duration);
            self.seek(f as f64 * duration);
            return;
        }
        let Some(pointer) = ui.input(|i| i.pointer.hover_pos()).filter(|_| bar.hovered() || bar.dragged()) else {
            self.seek_hover = None;
            return;
        };
        let x = pointer.x.clamp(bar.rect.left(), bar.rect.right());
        let at = ((x - bar.rect.left()) / bar.rect.width()) as f64 * duration;
        let label = Rect::from_center_size(pos2(x, bar.rect.top() - 84.0), vec2(76.0, 28.0));
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, bar.id));
        p.rect_filled(label, 8, MENU);
        p.rect_stroke(label, 8, Stroke::new(1.0, HAIR), egui::StrokeKind::Inside);
        p.text(label.center(), egui::Align2::CENTER_CENTER, fmt_time(at), FontId::proportional(13.0), TEXT);
        if self.seek_hover != Some(at) {
            let still = ui.input(|i| i.pointer.time_since_last_movement());
            if still >= 0.12 || (bar.is_pointer_button_down_on() && !bar.dragged()) {
                self.seek_hover = Some(at);
                if let Ok(e) = &mut self.engine {
                    e.prepare_seek(at);
                }
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(120));
            }
        }
    }

    /// Shuffle, previous, play, next and repeat, centered in the row.
    fn transport(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.add_space((ui.available_width() - 220.0) / 2.0);
            let on = self.shuffle.is_some();
            if icon_btn(ui, icon::SHUFFLE, on.then_some(ON), 32.0).on_hover_text(if on { "Shuffle on" } else { "Shuffle off" }).clicked() {
                self.toggle_shuffle();
            }
            let prev_tip = with_key("Previous", &self.lib.settings.shortcuts.label(Action::Prev));
            if icon_btn(ui, icon::SKIP_BACK, None, 32.0).on_hover_text(prev_tip).clicked() {
                self.prev();
            }
            let play_tip = with_key("Play / pause", &self.lib.settings.shortcuts.label(Action::PlayPause));
            if play_btn(ui, self.playing(), self.loading()).on_hover_text(play_tip).clicked() {
                self.toggle_play();
            }
            let next_tip = with_key("Next", &self.lib.settings.shortcuts.label(Action::Next));
            if icon_btn(ui, icon::SKIP_FORWARD, None, 32.0).on_hover_text(next_tip).clicked() {
                self.next(false);
            }
            let (ic, tip) = match self.repeat {
                Repeat::Off => (icon::REPEAT, "Repeat off"),
                Repeat::All => (icon::REPEAT, "Repeat all"),
                Repeat::One => (icon::REPEAT_ONCE, "Repeat one"),
            };
            if icon_btn(ui, ic, (self.repeat != Repeat::Off).then_some(ON), 32.0).on_hover_text(tip).clicked() {
                self.repeat = match self.repeat {
                    Repeat::Off => Repeat::All,
                    Repeat::All => Repeat::One,
                    Repeat::One => Repeat::Off,
                };
            }
        });
    }

    /// The seek bar with the time on either side; a stream's has no end, so only how long you've listened.
    fn seek_row(&mut self, ui: &mut Ui) {
        let (pos, dur) = (self.position(), self.duration());
        let live = self.current.as_ref().is_some_and(|t| t.is_radio());
        if live {
            // a full track with the music moving at its edge; the Live mark sits under the station in the dock
            ui.horizontal(|ui| {
                let left = if self.buffering { "--:--".into() } else { fmt_time(pos) };
                ui.add_sized([40.0, 16.0], egui::Label::new(RichText::new(left).font(FontId::proportional(12.0)).color(MUTED)));
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 48.0, 16.0), Sense::hover());
                let p = ui.painter();
                let track = Rect::from_center_size(r.center(), vec2(r.width(), 3.0));
                p.rect_filled(track, 3, white(70));
                let edge = pos2(track.right() - 30.0, track.center().y);
                viz::wave(&p.with_clip_rect(r.expand2(vec2(0.0, 8.0))), edge, ui.input(|i| i.time) as f32, self.level, self.playing(), TEXT);
                if self.playing() {
                    lively(ui.ctx());
                }
            });
        } else {
            ui.horizontal(|ui| {
                let time = |s: String| RichText::new(s).font(FontId::proportional(12.0)).color(MUTED);
                let left = if self.buffering { "--:--".into() } else { fmt_time(pos) };
                ui.add_sized([40.0, 16.0], egui::Label::new(time(left)));
                let w = ui.available_width() - 48.0;
                let frac = dur.map(|d| (pos / d) as f32).unwrap_or(0.0);
                let (bar, jump) = slider(ui, w, frac, false, TEXT);
                if dur.is_some() && !bar.hovered() && !bar.dragged() {
                    let at = pos2(bar.rect.left() + bar.rect.width() * frac.clamp(0.0, 1.0), bar.rect.center().y);
                    viz::wave(
                        &ui.painter().with_clip_rect(bar.rect.expand2(vec2(0.0, 8.0))),
                        at,
                        ui.input(|i| i.time) as f32,
                        self.level,
                        self.playing(),
                        TEXT,
                    );
                    if self.playing() {
                        lively(ui.ctx());
                    }
                }
                if let Some(d) = dur {
                    self.scrub(ui, &bar, jump, d);
                }
                let right = if self.buffering { "loading".into() } else { dur.map(fmt_time).unwrap_or("--:--".into()) };
                ui.add_sized([40.0, 16.0], egui::Label::new(time(right)));
            });
        }
    }

    /// Volume slider and mute button, laid out right to left.
    fn volume(&mut self, ui: &mut Ui) {
        let accent = self.aura.accent;
        let before = self.lib.volume;
        if let (_, Some(v)) = slider(ui, 92.0, self.lib.volume, true, TEXT) {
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
        let muted = self.lib.volume == 0.0;
        let speaker = if muted {
            icon::SPEAKER_X
        } else if self.lib.volume < 0.45 {
            icon::SPEAKER_LOW
        } else {
            icon::SPEAKER_HIGH
        };
        let name = if muted { "Unmute" } else { "Mute" };
        let button = icon_btn(ui, speaker, muted.then_some(accent), 32.0);
        button.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
        let mute_tip = with_key(name, &self.lib.settings.shortcuts.label(Action::Mute));
        if button.on_hover_text(mute_tip).clicked() {
            self.toggle_mute();
        }
    }

    fn dock(&mut self, ui: &mut Ui) {
        let full = ui.max_rect();
        self.marks.insert("dock", full.shrink(6.0));
        let p = ui.painter();
        p.rect_filled(full, 0, black(150));
        // frosted glass: the blurred cover stretched behind the bar, tinted by what's playing
        if let Some(blur) = self.face().and_then(|t| self.art.get(&t).map(|a| a.blur.clone())) {
            p.image(blur.id(), full, Rect::from_min_max(pos2(0.0, 0.3), pos2(1.0, 0.7)), white(60));
        }
        p.hline(full.x_range(), full.top(), Stroke::new(1.0, HAIR));
        let inner = full.shrink2(vec2(16.0, 12.0));
        // a narrow window has no room for the equalizer's button
        let roomy = inner.width() >= 1000.0;
        let side = if roomy { 316.0 } else { 280.0 };
        let left = Rect::from_min_size(inner.min, vec2(side, inner.height()));
        let right = Rect::from_min_max(pos2(inner.right() - side, inner.top()), inner.max);
        // equal sides keep the controls in the middle of the window; a seek bar wider than this is hard to aim
        let half = ((right.left() - left.right()) / 2.0 - 24.0).min(360.0);
        let mid = inner.center().x;
        let center = Rect::from_min_max(pos2(mid - half, inner.top() - 3.0), pos2(mid + half, inner.bottom()));
        let accent = self.aura.accent;
        if self.tube.lead {
            return self.video_dock(ui, left, center, right);
        }

        ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
            ui.horizontal_centered(|ui| {
                let Some(t) = self.current.clone() else {
                    // an empty cover where the song's will be
                    let (r, _) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::hover());
                    ui.painter().rect_filled(r, 8, white(10));
                    ui.painter().rect_stroke(r, 8, Stroke::new(1.0, white(22)), egui::StrokeKind::Inside);
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon::MUSIC_NOTES, FontId::proportional(18.0), white(80));
                    ui.add_space(6.0);
                    // and its lines beside it
                    let (r, resp) = ui.allocate_exact_size(vec2(112.0, 48.0), Sense::hover());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, "Nothing playing"));
                    ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(0.0, 12.0), vec2(112.0, 9.0)), 4, white(20));
                    ui.painter().rect_filled(Rect::from_min_size(r.min + vec2(0.0, 28.0), vec2(68.0, 7.0)), 3, white(12));
                    return;
                };
                let (r, resp) = ui.allocate_exact_size(vec2(48.0, 48.0), Sense::click());
                art_img(ui.painter(), &mut self.art, &t, r, 8);
                if resp.on_hover_text("Open Now playing").clicked() {
                    self.set_view(View::NowPlaying);
                }
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(if t.is_radio() { 4.0 } else { 13.0 });
                    let (title, artist) = shown(&t);
                    ui.add(egui::Label::new(RichText::new(title).font(FontId::new(14.0, semibold())).color(TEXT)).truncate());
                    let sub = if t.is_radio() { self.radio_now.as_deref().unwrap_or(&artist) } else { &artist };
                    ui.add(egui::Label::new(RichText::new(sub).size(13.0).color(TEXT2)).truncate());
                    if t.is_radio() {
                        let (r, _) = ui.allocate_exact_size(vec2(150.0, 14.0), Sense::hover());
                        let on = self.playing() && !self.loading();
                        let accent = self.aura.accent;
                        viz::on_air(ui.painter(), pos2(r.left() + 9.0, r.center().y), self.level, on, accent);
                        let (word, color) = if self.loading() {
                            ("Tuning in", MUTED)
                        } else if on {
                            ("Live", accent)
                        } else {
                            ("Live, paused", MUTED)
                        };
                        ui.painter().text(pos2(r.left() + 22.0, r.center().y), egui::Align2::LEFT_CENTER, word, FontId::new(12.0, semibold()), color);
                    }
                });
                let fav = self.lib.is_fav(&t);
                let fav_tip = with_key("Favorite", &self.lib.settings.shortcuts.label(Action::Favorite));
                if heart_btn(ui, fav, 32.0).on_hover_text(fav_tip).clicked() {
                    self.toggle_favorite(&t);
                }
                if !t.is_radio() {
                    let add = icon_btn(ui, icon::LIST_PLUS, None, 32.0).on_hover_text("Add to playlist");
                    let names = self.lib.playlist_names();
                    egui::Popup::menu(&add).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                        if let Some(name) = pick_playlist(ui, &names) {
                            self.apply(RowAct::AddTo(0, name), std::slice::from_ref(&t));
                        }
                    });
                }
            });
        });

        ui.scope_builder(egui::UiBuilder::new().max_rect(center), |ui| {
            ui.vertical_centered(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.transport(ui);
                self.seek_row(ui);
            });
        });

        ui.scope_builder(egui::UiBuilder::new().max_rect(right), |ui| {
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let full = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
                let (ic, tip) = if full { (icon::ARROWS_IN, "Exit full screen") } else { (icon::ARROWS_OUT, "Full screen") };
                if icon_btn(ui, ic, None, 32.0).on_hover_text(tip).clicked() {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
                }
                ui.add_space(8.0);
                self.volume(ui);
                // the switch lives in Settings; the bar only shows it while it's on
                if self.private && icon_btn(ui, icon::EYE_SLASH, Some(accent), 32.0).on_hover_text("Private session is on. Click to turn it off").clicked() {
                    self.private = false;
                    self.toast("Private session off");
                }
                let queue_tip = with_key("Queue", &self.lib.settings.shortcuts.label(Action::Queue));
                if icon_btn(ui, icon::QUEUE, self.panel.then_some(accent), 32.0).on_hover_text(queue_tip).clicked() {
                    self.panel = !self.panel;
                }
                if roomy {
                    self.eq_button(ui);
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
                let lyrics_tip = with_key("Lyrics", &self.lib.settings.shortcuts.label(Action::Lyrics));
                if has_lyrics && icon_btn(ui, icon::MICROPHONE_STAGE, np.then_some(accent), 32.0).on_hover_text(lyrics_tip).clicked() {
                    if np { self.go(false) } else { self.set_view(View::NowPlaying) }
                }
            });
        });
    }

    fn lyrics(&mut self, ui: &mut Ui) {
        let Some(t) = self.current.clone() else { return };
        let pos = self.position() + 0.35;
        let accent = self.aura.accent;
        let mut seek = None;
        match self.lyrics.get(&t.key()) {
            None | Some(Err(_)) => {}
            Some(Ok(l)) => {
                let cur = l.synced.then(|| l.lines.iter().rposition(|(ts, _)| *ts <= pos)).flatten();
                let changed = cur != self.lyric_line;
                self.lyric_line = cur;
                egui::ScrollArea::vertical().auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 14.0;
                    ui.add_space(ui.available_height() * 0.32);
                    for (i, (ts, line)) in l.lines.iter().enumerate() {
                        if line.is_empty() {
                            ui.add_space(12.0);
                            continue;
                        }
                        // the sung line in full white, the others fading the further they are from it
                        let col = match cur {
                            Some(c) if c == i => TEXT,
                            Some(c) => white((130.0 - 22.0 * (c.abs_diff(i) as f32 - 1.0)).max(38.0) as u8),
                            None if l.synced => white(110),
                            None => TEXT2,
                        };
                        let font = FontId::new(if l.synced { 32.0 } else { 26.0 }, serif());
                        let galley = words::layout(ui.painter(), line, font, ui.available_width());
                        let (rect, r) = ui.allocate_exact_size(galley.size(), if l.synced { Sense::click() } else { Sense::hover() });
                        r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, line));
                        let p = ui.painter();
                        let timed = l.words.get(i).filter(|w| !w.is_empty() && l.synced);
                        if let Some(words) = timed.filter(|_| Some(i) == cur) {
                            // the line itself is there a moment early; its words are lit as they're heard
                            let sung = words::sung(words, (pos - 0.27 - *ts) / l.pace);
                            words::paint(p, rect.min, &galley, sung, white(120), TEXT);
                            if self.engine.as_ref().is_ok_and(|e| !e.paused()) {
                                ui.ctx().request_repaint_after(Duration::from_millis(16));
                            }
                        } else {
                            p.galley_with_override_text_color(rect.min, galley, col);
                        }
                        if l.synced && Some(i) == cur && timed.is_none() {
                            let end = l.lines.get(i + 1).map(|(next, _)| *next).unwrap_or(*ts + 4.0);
                            let frac = ((pos - *ts) / (end - *ts).max(0.25)).clamp(0.0, 1.0) as f32;
                            let y = r.rect.bottom() + 4.0;
                            p.hline(r.rect.x_range(), y, Stroke::new(2.0, white(28)));
                            p.hline(r.rect.left()..=r.rect.left() + r.rect.width() * frac, y, Stroke::new(2.0, accent));
                            ui.ctx().request_repaint_after(Duration::from_millis(50));
                        }
                        if l.synced && r.clicked() {
                            seek = Some(*ts);
                        }
                        if l.synced && r.hovered() && Some(i) != cur {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if Some(i) == cur && changed {
                            r.scroll_to_me_animation(Some(Align::Center), egui::style::ScrollAnimation::duration(0.18));
                        }
                    }
                    ui.add_space(ui.available_height() * 0.4 + 240.0);
                });
            }
        }
        if let Some(ts) = seek {
            self.seek(ts);
        }
    }

    fn header(&self, ui: &mut Ui, title: &str, meta: &str) {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(title).font(FontId::new(34.0, semibold())).color(TEXT));
        if !meta.is_empty() && !meta.starts_with("0 ") {
            ui.label(RichText::new(meta).size(13.0).color(TEXT2));
        }
        ui.add_space(24.0);
    }

    /// A collection's header: its cover (or 2×2 collage) over a wash of its colors,
    /// what kind it is and its name as large as fits (`meta` shows only on the plain header).
    fn cover_header(&mut self, ui: &mut Ui, tile: (&str, Color32), covers: &[Track], kind: &str, title: &str, meta: &str) -> egui::Response {
        // a grey square with an icon in it reads as a missing picture: without art, the plain page title
        if covers.is_empty() && tile.1 == white(24) {
            let resp = ui.vertical(|ui| self.header(ui, title, meta)).response;
            return ui.interact(resp.rect, ui.id().with(("cover_header", title)), Sense::click());
        }
        let size = (ui.available_width() * 0.2).clamp(168.0, 232.0);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), size), Sense::hover());
        if let Some((slot, page)) = self.backdrop.take() {
            let band = Rect::from_min_max(page.min, pos2(page.max.x, (r.bottom() + 120.0).min(page.max.y)));
            let wash = match covers.first().and_then(|t| self.art.get(t)) {
                Some(a) => Some((a.blur.id(), art::cover_uv(1.0, band), Color32::WHITE)),
                None if covers.is_empty() => Some((egui::TextureId::default(), Rect::from_min_max(pos2(0.0, 0.0), pos2(0.0, 0.0)), tile.1)),
                None => None,
            };
            if let Some((tex, uv, tint)) = wash {
                ui.painter().set(slot, backdrop_mesh(tex, uv, tint, band));
            }
        }
        let p = ui.painter();
        let cover = Rect::from_min_size(r.min, Vec2::splat(size));
        if !covers.is_empty() {
            collage_art(p, &mut self.art, covers, cover, 12);
        } else {
            p.rect_filled(cover, 12, tile.1);
            p.text(cover.center(), egui::Align2::CENTER_CENTER, tile.0, FontId::proportional(size * 0.32), TEXT);
        }
        // the name as large as fits beside the cover, down to the size of a page title
        let room = r.right() - cover.right() - 28.0;
        let big = [72.0, 60.0, 48.0, 40.0]
            .into_iter()
            .find(|&s| p.layout_no_wrap(title.to_owned(), FontId::new(s, semibold()), TEXT).size().x <= room)
            .unwrap_or(40.0);
        let x = cover.right() + 28.0;
        // the buttons go under it, level with the cover's foot
        let y = cover.bottom() - HEAD_BUTTONS - 16.0 - big * 1.15;
        text(p, pos2(x, y), title, big, TEXT, room, semibold());
        text(p, pos2(x, y - 20.0), kind, 13.0, TEXT2, room, FontFamily::Proportional);
        ui.add_space(24.0);
        ui.interact(r, ui.id().with(("cover_header", title)), Sense::click())
    }

    /// A collection's buttons, under its name, with the filter at the end of their line; or on lines of their own, without a
    /// cover to stand beside and where the window is too narrow.
    fn head_buttons(&mut self, ui: &mut Ui, head: &egui::Response, filter: bool, buttons: impl FnOnce(&mut Self, &mut Ui)) {
        let r = head.rect;
        let beside = r.height() >= 168.0;
        let top = (r.bottom() - HEAD_BUTTONS).round();
        let line = Rect::from_min_max(pos2(r.left() + r.height() + 28.0, top), pos2(r.right(), top + HEAD_BUTTONS));
        let mut own = (!beside).then(|| ui.available_rect_before_wrap()).map(|a| Rect::from_min_size(a.min, vec2(a.width(), HEAD_BUTTONS)));
        let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(own.unwrap_or(line)).layout(egui::Layout::left_to_right(Align::Center)));
        bar.spacing_mut().item_spacing.x = 8.0;
        // a row inside starts this tall and would grow downwards, off the line's middle
        bar.spacing_mut().interact_size.y = HEAD_BUTTONS;
        buttons(self, &mut bar);
        if filter && bar.available_width() >= 240.0 {
            filter_box(&mut bar, &mut self.filter);
        } else if filter {
            let top = ui.cursor().min + vec2(0.0, if beside { 0.0 } else { HEAD_BUTTONS + 12.0 });
            let below = Rect::from_min_size(top, vec2(ui.available_width(), HEAD_BUTTONS));
            filter_box(&mut ui.new_child(egui::UiBuilder::new().max_rect(below)), &mut self.filter);
            own = Some(own.map_or(below, |o| o.union(below)));
        }
        if let Some(own) = own {
            ui.add_space(own.height() + 20.0);
        }
    }

    fn list(&mut self, ui: &mut Ui, which: View) {
        // borrowed field by field, not copied: this runs every frame, and Your files can hold thousands of songs
        let stations = if self.view == View::YouTube { &self.found_stations } else { &self.radios };
        let all = track_source(&which, &self.yt, stations, &self.lib, &self.queue, &self.home, &self.found, &self.songs);
        let shown: Vec<Track>;
        let list = if which == View::Radio {
            let blocked = &self.lib.feedback.hidden_genres;
            shown = all.iter().filter(|t| !blocked.iter().any(|g| library::in_genre(t, g))).cloned().collect();
            &shown[..]
        } else {
            all
        };
        if list.is_empty() {
            use empty::{Ghost, Go};
            if which == View::Radio && self.view == View::Radio && self.busy.contains("radio") {
                return ghost_cards(ui, 2, false);
            }
            let (ghost, name, go): (_, _, &[Go]) = match which {
                View::Favorites => (Ghost::Heart, "No favorites", &[Go::Search]),
                View::Recent => (Ghost::Records, "Nothing played", &[Go::Search, Go::Radio]),
                View::Playlist(_) => (Ghost::Rows, "Empty playlist", &[]),
                View::Queue => (Ghost::Rows, "The queue is empty", &[]),
                View::YouTube | View::Radio if self.offline => (Ghost::Cut, "You're offline", &[]),
                View::Radio => (Ghost::Look, "No stations found", &[]),
                _ => (Ghost::Look, "No songs found", &[]),
            };
            ui.add_space(24.0);
            return self.empty_state(ui, ghost, name, go);
        }
        let grid = matches!(which, View::YouTube | View::Radio | View::Songs);
        // Grids already show their filtered results. Only rows need indices into the original list.
        let idx: Vec<usize> = if grid {
            Vec::new()
        } else {
            let f = self.filter.to_lowercase();
            (0..list.len()).filter(|&i| f.is_empty() || format!("{} {}", list[i].title, list[i].artist).to_lowercase().contains(&f)).collect()
        };
        if !grid && idx.is_empty() {
            return self.empty_state(ui, empty::Ghost::Look, "No songs found", &[]);
        }
        let removable = matches!(which, View::Queue | View::Playlist(_) | View::Favorites | View::Recent);
        if !grid && !self.selected.is_empty() {
            let selected_tracks: Vec<Track> = list.iter().filter(|t| self.selected.contains(&t.key())).cloned().collect();
            if selected_tracks.is_empty() {
                self.selected.clear();
            } else {
                let n = selected_tracks.len();
                let mut bulk_add: Option<String> = None;
                let mut bulk_dl = false;
                let mut bulk_rm = false;
                let mut bulk_clear = false;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new(format!("{n} selected")).font(FontId::new(13.0, semibold())).color(self.aura.accent));
                    ui.menu_button("Add to playlist", |ui| {
                        for name in self.lib.playlist_names() {
                            if ui.button(&name).clicked() {
                                bulk_add = Some(name);
                                ui.close();
                            }
                        }
                    });
                    if selected_tracks.iter().any(|t| matches!(t.source, Source::YouTube(_))) && ui.button("Download").clicked() {
                        bulk_dl = true;
                    }
                    if removable && ui.button("Remove").clicked() {
                        bulk_rm = true;
                    }
                    if ui.button("Clear").clicked() {
                        bulk_clear = true;
                    }
                });
                ui.add_space(6.0);
                if let Some(name) = bulk_add {
                    self.lib.playlists.entry(name.clone()).or_default().extend(selected_tracks);
                    self.lib.save();
                    self.selected.clear();
                    self.toast(format!("Added {n} songs to {name}"));
                    return;
                } else if bulk_dl {
                    self.download(&selected_tracks);
                    self.selected.clear();
                    return;
                } else if bulk_rm {
                    let keys = std::mem::take(&mut self.selected);
                    match &which {
                        View::Playlist(name) => {
                            if let Some(p) = self.lib.playlists.get_mut(name) {
                                p.retain(|t| !keys.contains(&t.key()));
                            }
                            self.lib.save();
                        }
                        View::Favorites => {
                            self.lib.unfavorite(&selected_tracks);
                        }
                        View::Recent => self.lib.forget(&selected_tracks),
                        _ => {}
                    }
                    return;
                } else if bulk_clear {
                    self.selected.clear();
                    self.sel_anchor = None;
                }
            }
        }
        let playing_idx = (which == View::Queue && self.current.is_some()).then_some(self.qpos);
        let names: Vec<String> = self.lib.playlist_names();
        let list_len = list.len();
        let reorderable = matches!(which, View::Playlist(_)) && idx.len() == list_len;
        let row = RowCtx {
            lib: &self.lib,
            current: self.current.as_ref(),
            playing_idx,
            names: &names,
            removable,
            suggested: matches!(which, View::Mix(_)),
            why: (which == View::Radio && self.radio_label == "Our picks").then_some(&self.radio_why),
            playing: self.playing(),
            level: self.level,
            accent: self.aura.accent,
            selected: &self.selected,
            reorderable,
            offline: self.offline,
            by: None,
            compact: false,
        };
        let mut moved = None;
        let (act, near_end) = if grid {
            let since = match which {
                View::Radio => self.radio_since,
                View::Songs => self.view_since,
                _ => 0.0,
            };
            let reset = which == View::Songs && std::mem::take(&mut self.song_picks.reset_scroll);
            card_grid(ui, list, &row, &mut self.art, which != View::YouTube, since, reset)
        } else {
            (track_list(ui, list, &idx, &row, &mut self.art, &mut moved), false)
        };
        if moved.is_some() {
            if let (Some((from, to)), View::Playlist(name)) = (moved, &which)
                && let Some(p) = self.lib.playlists.get_mut(name)
                && from < p.len()
                && to < p.len()
                && from != to
            {
                let t = p.remove(from);
                p.insert(to, t);
                self.lib.save();
            }
            return;
        }
        // filtered: Next follows the order on screen
        let reordered = !grid && which != View::Queue && idx.len() != list_len;
        let mods = ui.input(|i| i.modifiers);
        match act {
            Some(RowAct::Play(i)) if !grid && (mods.ctrl || mods.command) => {
                let key = list[i].key();
                if !self.selected.remove(&key) {
                    self.selected.insert(key);
                }
                self.sel_anchor = Some(i);
            }
            Some(RowAct::Play(i)) if !grid && mods.shift => {
                let a = self.sel_anchor.unwrap_or(i);
                let (lo, hi) = if let (Some(pa), Some(pi)) = (idx.iter().position(|&j| j == a), idx.iter().position(|&j| j == i)) {
                    (pa.min(pi), pa.max(pi))
                } else {
                    (0, 0)
                };
                for &j in &idx[lo..=hi] {
                    self.selected.insert(list[j].key());
                }
            }
            Some(RowAct::Play(i)) if reordered => {
                self.selected.clear();
                let shown: Vec<Track> = idx.iter().map(|&j| list[j].clone()).collect();
                let at = idx.iter().position(|&j| j == i).unwrap_or(0);
                self.apply(RowAct::Play(at), &shown);
            }
            Some(act) => {
                if matches!(act, RowAct::Play(_)) {
                    self.selected.clear();
                }
                let list = list.to_vec();
                self.apply(act, &list);
            }
            None => {}
        }
        if which == View::Songs && near_end && self.filter.trim().is_empty() {
            self.next_songs();
        }
    }

    /// Under a playlist short enough to leave room: songs like the ones in it, from YouTube Music's radio for one
    /// of them, each with a button to add it.
    fn suggestions(&mut self, ui: &mut Ui, name: &str) {
        if ui.available_height() < 200.0 {
            return;
        }
        let Some(songs) = self.lib.playlists.get(name) else { return };
        let seeds: Vec<String> = songs.iter().filter_map(|t| if let Source::YouTube(id) = &t.source { Some(id.clone()) } else { None }).collect();
        if seeds.is_empty() {
            return;
        }
        let have: HashSet<String> = songs.iter().map(Track::key).collect();
        let round = self.suggest.get(name).map_or(0, |s| s.1);
        let busy = self.busy.contains("suggest");
        // a new set every so often (Settings), each from another song of the playlist
        let (now, every) = (ui.input(|i| i.time), self.lib.settings.suggest_every as f64 * 60.0);
        let since = self.suggest.get(name).map(|s| s.2);
        let due = since.is_none_or(|t| every > 0.0 && now - t >= every);
        if let Some(t) = since.filter(|_| every > 0.0) {
            ui.ctx().request_repaint_after(Duration::from_secs_f64((t + every - now).max(1.0)));
        }
        if due && !busy {
            let seed = seeds[round % seeds.len()].clone();
            self.suggest.entry(name.to_owned()).or_default().1 = round + 1;
            let key = name.to_owned();
            self.spawn("suggest", move || Msg::Suggest(key, sources::youtube_mix(&seed, 16).unwrap_or_default()));
        }
        let picks: Vec<Track> = self.suggest.get(name).map_or_else(Vec::new, |s| s.0.iter().filter(|t| !have.contains(&t.key())).cloned().collect());
        if picks.is_empty() && !busy {
            return;
        }
        ui.add_space(32.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Recommended").font(FontId::new(20.0, semibold())).color(TEXT));
        });
        ui.add_space(12.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        let fits = ((ui.available_height() - 8.0) / (ROW_H + 4.0)).floor().max(0.0) as usize;
        if picks.is_empty() && busy {
            ghost_rows(ui, fits.min(5));
        }
        let arrived = since.unwrap_or(now);
        let (mut play, mut add) = (None, None);
        for (i, t) in picks.iter().take(fits.min(10)).enumerate() {
            let (slot, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, ROW_H), Sense::click());
            let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
            // a new set rises in row by row
            let k = rise(ui, arrived, i);
            let r = slot.translate(vec2(0.0, 10.0 * (1.0 - k)));
            let mut p = ui.painter().clone();
            p.multiply_opacity(k);
            let p = &p;
            p.rect_filled(r, 8, white((12.0 * hover) as u8));
            let cover = Rect::from_center_size(r.left_center() + vec2(64.0, 0.0), Vec2::splat(40.0));
            art_img(p, &mut self.art, t, cover, 4);
            let (title, artist) = shown(t);
            let w = r.width() - 360.0;
            text(p, cover.right_top() + vec2(14.0, 1.0), &title, 15.0, TEXT, w, semibold());
            text(p, cover.right_top() + vec2(14.0, 21.0), &artist, 13.0, TEXT2, w, FontFamily::Proportional);
            if let Some(d) = t.duration {
                p.text(r.right_center() - vec2(140.0, 0.0), egui::Align2::RIGHT_CENTER, fmt_time(d), FontId::proportional(13.0), TEXT2);
            }
            let btn = Rect::from_center_size(r.right_center() - vec2(64.0, 0.0), vec2(64.0, 30.0));
            let add_resp = ui.interact(btn, resp.id.with("add"), Sense::click());
            let ah = ui.ctx().animate_bool_with_time(add_resp.id, add_resp.hovered(), 0.15);
            p.rect_stroke(btn, 15, Stroke::new(1.0, white((70.0 + 90.0 * ah) as u8)), egui::StrokeKind::Inside);
            p.text(btn.center(), egui::Align2::CENTER_CENTER, "Add", FontId::new(13.0, semibold()), TEXT);
            if add_resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                add = Some(t.clone());
            } else if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                play = Some(t.clone());
            }
        }
        if let Some(t) = add {
            self.lib.playlists.entry(name.to_owned()).or_default().push(t);
            self.lib.save();
            self.toast(format!("Added to {name}"));
        }
        if let Some(t) = play {
            self.play_now(t);
        }
    }

    /// Play (pause while this list is the one playing) and shuffle for a view's songs,
    /// copied only when one is clicked (a library can be thousands).
    fn play_buttons(&mut self, ui: &mut Ui, which: View) -> egui::Response {
        let accent = self.aura.accent;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let songs = |app: &Self| track_source(&which, &app.yt, &app.radios, &app.lib, &app.queue, &app.home, &app.found, &app.songs).to_vec();
            let list = track_source(&which, &self.yt, &self.radios, &self.lib, &self.queue, &self.home, &self.found, &self.songs);
            if list.is_empty() {
                return;
            }
            let here = self.plays(list);
            if round_play(ui, accent, here && self.playing()).on_hover_text(if here { "Play or pause" } else { "Play" }).clicked() {
                if here {
                    self.toggle_play();
                } else {
                    self.play_list(songs(self), 0);
                }
            }
            if soft(ui, |ui| icon_btn(ui, icon::SHUFFLE, self.shuffle.is_some().then_some(ON), 36.0)).on_hover_text("Shuffle play").clicked() {
                // turns shuffle on and starts anywhere in the list
                let list = songs(self);
                let start = (seed() % list.len().max(1) as u64) as usize;
                self.shuffle = Some(vec![]);
                self.play_list(list, start);
            }
        })
        .response
    }

    /// A heart that keeps an album or a mix in your library as a playlist, and lets go of it again.
    fn keep_button(&mut self, ui: &mut Ui, name: &str, songs: &[Track]) {
        let kept = self.lib.playlists.get(name);
        // one you changed is yours: it's opened, not thrown away
        let own = kept.is_some_and(|k| k.len() != songs.len() || k.iter().zip(songs).any(|(a, b)| a.key() != b.key()));
        let kept = kept.is_some();
        let tip = if own {
            "Open in your library"
        } else if kept {
            "Remove from your library"
        } else {
            "Save to your library"
        };
        if !soft(ui, |ui| heart_btn(ui, kept, 36.0)).on_hover_text(tip).clicked() {
            return;
        }
        if own {
            return self.set_view(View::Playlist(name.to_owned()));
        }
        if kept {
            self.lib.delete_playlist(name);
        } else {
            self.lib.playlists.insert(name.to_owned(), songs.to_vec());
        }
        self.lib.save();
        self.toast(if kept { format!("Removed {name} from your library") } else { format!("Saved {name} to your library") });
    }

    /// Now playing, the whole window: the cover with the song and its controls on the left, lyrics on the right.
    fn now_playing(&mut self, ui: &mut Ui) {
        let full = ui.available_rect_before_wrap();
        let cur = self.current.clone();
        let accent = self.aura.accent;
        // a way out, and the queue and volume, in the corners
        let corner = |ui: &mut Ui, r: Rect, add: &mut dyn FnMut(&mut Ui)| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::right_to_left(Align::Center)), |ui| add(ui));
        };
        let back = Rect::from_min_size(full.min, vec2(40.0, 40.0));
        if ui.put(back, |ui: &mut Ui| icon_btn(ui, icon::CARET_DOWN, None, 36.0)).on_hover_text("Close Now playing").clicked() {
            if self.back.is_empty() { self.set_view(View::Home) } else { self.go(false) }
        }
        corner(ui, Rect::from_min_max(full.right_bottom() - vec2(220.0, 40.0), full.right_bottom()), &mut |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let queue_tip = with_key("Queue", &self.lib.settings.shortcuts.label(Action::Queue));
            if icon_btn(ui, icon::QUEUE, self.panel.then_some(accent), 32.0).on_hover_text(queue_tip).clicked() {
                self.panel = !self.panel;
            }
            self.volume(ui);
        });

        let has_lyrics = cur.as_ref().is_some_and(|t| matches!(self.lyrics.get(&t.key()), Some(Ok(_))));
        let wide = full.width().min(1240.0);
        let avail = Rect::from_center_size(full.center(), vec2(wide, full.height() - 96.0));
        let size = (avail.height() * 0.56).min(avail.width() * 0.34).clamp(200.0, 420.0);
        // the song block sits in the middle of the left half, or of the window when the right side is empty
        let half = if cur.is_some() { avail.width() / 2.0 } else { avail.width() };
        let left = avail.left() + (half - size) / 2.0;
        let top = avail.top() + ((avail.height() - size - 176.0) / 2.0).max(0.0);
        let cover = Rect::from_min_size(pos2(left, top), Vec2::splat(size));
        let p = ui.painter().clone();
        p.add(egui::Shadow { offset: [0, 18], blur: 48, spread: 0, color: black(140) }.as_shape(cover, 16));
        match &cur {
            Some(t) => match self.art.get_hi(t) {
                Some(a) => draw_art(&p, a, cover, 16),
                None if t.is_radio() => viz::station_cover(&p, cover, &t.key(), &t.title, 16),
                None => viz::fallback_cover(&p, cover, &t.key(), &t.title, 16),
            },
            None => {
                let out = 0.6 * (((ui.input(|i| i.time) - self.view_since) / 0.9).clamp(0.0, 1.0) as f32).powf(0.5);
                let turn = if self.lib.settings.motion { (ui.input(|i| i.time) - self.view_since) as f32 * 0.9 } else { 0.0 };
                viz::sleeve(&p, cover.translate(vec2(-size * 0.31 * out, 0.0)), out, turn, self.aura.accent, 16);
                if out < 0.6 {
                    ui.ctx().request_repaint();
                } else if self.lib.settings.motion {
                    ui.ctx().request_repaint_after(Duration::from_millis(33));
                }
            }
        }

        let info = Rect::from_min_max(pos2(cover.left(), cover.bottom() + 24.0), pos2(cover.right(), avail.bottom()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(info), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let Some(t) = &cur else {
                self.go_buttons(ui, &[empty::Go::Search, empty::Go::Radio], 1.0);
                return;
            };
            let (title, artist) = shown(t);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(info.width() - 80.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(egui::Label::new(RichText::new(&title).font(FontId::new(30.0, serif())).color(TEXT)).truncate());
                    let sub = match &t.album {
                        Some(album) => format!("{artist} · {album}"),
                        None => artist.clone(),
                    };
                    let resp = ui.add(egui::Label::new(RichText::new(sub).size(14.0).color(TEXT2)).truncate().sense(Sense::click()));
                    if !t.is_radio()
                        && !artist.trim().is_empty()
                        && resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Go to artist").clicked()
                    {
                        self.set_view(View::Artist(artist.clone()));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let more = icon_btn(ui, icon::DOTS_THREE, None, 32.0).on_hover_text("More");
                    let names = self.lib.playlist_names();
                    let lyrics_text = match self.lyrics.get(&t.key()) {
                        Some(Ok(l)) => Some(l.lines.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n")),
                        _ => None,
                    };
                    egui::Popup::menu(&more).show(|ui| {
                        if !t.is_radio()
                            && let Some(name) = playlist_menu(ui, icon::LIST_PLUS, &names)
                        {
                            self.apply(RowAct::AddTo(0, name), std::slice::from_ref(t));
                        }
                        if let Some(text) = &lyrics_text
                            && ui.button(format!("{}  Copy lyrics", icon::COPY)).clicked()
                        {
                            ui.ctx().copy_text(text.clone());
                            self.toast("Lyrics copied");
                        }
                    });
                    let fav_tip = with_key("Favorite", &self.lib.settings.shortcuts.label(Action::Favorite));
                    if heart_btn(ui, self.lib.is_fav(t), 32.0).on_hover_text(fav_tip).clicked() {
                        self.toggle_favorite(t);
                    }
                });
            });
            ui.add_space(18.0);
            self.seek_row(ui);
            ui.add_space(12.0);
            self.transport(ui);
            if let Some(now) = self.radio_now.clone().filter(|_| t.is_radio()) {
                ui.add_space(20.0);
                ui.label(RichText::new("On air").font(FontId::monospace(12.0)).color(MUTED));
                ui.add(egui::Label::new(RichText::new(&now).font(FontId::new(17.0, semibold())).color(TEXT)).wrap());
                ui.add_space(8.0);
                if pill(ui, &format!("{}  Find on YouTube", icon::YOUTUBE_LOGO), white(26), TEXT).clicked() {
                    self.yt_query = now;
                    self.run_search();
                }
            }
        });

        let Some(_) = cur else { return };
        let col = Rect::from_min_max(pos2(avail.center().x + 24.0, avail.top()), avail.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(col), |ui| {
            // no lyrics (radio, not found, still searching): the spectrum fills the column
            if has_lyrics { self.lyrics(ui) } else { self.no_lyrics(ui) }
        });
    }

    /// Search before a query: genres and what Search covers until your first search, then your recent searches
    /// beside the songs you played last.
    fn search_start(&mut self, ui: &mut Ui) {
        let searches: Vec<String> = self.lib.searches.iter().take(8).cloned().collect();
        let accent = self.aura.accent;
        if searches.is_empty() {
            ui.label(RichText::new("Browse by genre").font(FontId::new(22.0, semibold())).color(TEXT));
            ui.add_space(12.0);
            if let Some(tag) = genre_tiles(ui) {
                self.yt_query = tag.to_owned();
                self.run_search();
            }
            ui.add_space(20.0);
            if sources_reel(ui, ui.available_width() - 12.0) {
                ui.memory_mut(|m| m.request_focus(egui::Id::new(SEARCH)));
            }
            ui.add_space(24.0);
            return;
        }
        let recent: Vec<Track> = self.lib.recent.iter().filter(|t| !t.is_radio()).take(8).cloned().collect();
        let cur = self.current.as_ref().map(Track::key);
        let art = &mut self.art;
        let (mut again, mut remove, mut play) = (None, None, None);
        ui.spacing_mut().item_spacing.x = 40.0;
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Recent searches").font(FontId::new(18.0, semibold())).color(TEXT));
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Clear").clicked() {
                        remove = Some(usize::MAX);
                    }
                });
            });
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, q) in searches.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.allocate_ui(vec2(ui.available_width() - 44.0, 38.0), |ui| {
                        if nav_item(ui, icon::CLOCK_COUNTER_CLOCKWISE, q, None, false, None, accent) {
                            again = Some(q.clone());
                        }
                    });
                    if icon_btn(ui, icon::X, None, 32.0).on_hover_text("Remove search").clicked() {
                        remove = Some(i);
                    }
                });
            }
            let ui = &mut cols[1];
            if recent.is_empty() {
                return;
            }
            // as tall as the Clear button beside Recent searches, so both lists start on one line
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 36.0), egui::Layout::left_to_right(Align::Center), |ui| {
                ui.label(RichText::new("Recently played").font(FontId::new(18.0, semibold())).color(TEXT));
            });
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            for t in &recent {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, 52.0), Sense::click());
                let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
                let p = ui.painter();
                p.rect_filled(r, 10, white((13.0 * hover) as u8));
                let cover = Rect::from_center_size(r.left_center() + vec2(30.0, 0.0), Vec2::splat(40.0));
                art_img(p, art, t, cover, 6);
                let (title, artist) = shown(t);
                let w = r.width() - 140.0;
                let color = if cur.as_ref() == Some(&t.key()) { accent } else { TEXT };
                text(p, cover.right_top() + vec2(14.0, 2.0), &title, 14.5, color, w, semibold());
                text(p, cover.right_top() + vec2(14.0, 22.0), &artist, 12.5, TEXT2, w, FontFamily::Proportional);
                if let Some(d) = t.duration {
                    p.text(r.right_center() - vec2(16.0, 0.0), egui::Align2::RIGHT_CENTER, fmt_time(d), FontId::proportional(13.0), MUTED);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    play = Some(t.clone());
                }
            }
        });
        ui.add_space(24.0);
        match remove {
            Some(usize::MAX) => self.lib.searches.clear(),
            Some(i) => {
                self.lib.searches.remove(i);
            }
            None => {}
        }
        if remove.is_some() {
            self.lib.save();
        }
        if let Some(q) = again {
            self.yt_query = q;
            self.run_search();
        }
        if let Some(t) = play {
            self.play_now(t);
        }
    }

    fn search_field(&mut self, ui: &mut Ui) {
        let id = egui::Id::new(SEARCH);
        let motion = self.lib.settings.search_motion;
        let typed = (motion && !ui.memory(|m| m.has_focus(id))).then(|| ui.input(|i| i.time) - self.page_since);
        let hint = typed.map_or("Search songs, stations and files", search_hint);
        if search_box(ui, id, &mut self.yt_query, hint, typed, motion, self.aura.accent) {
            self.run_search();
        }
    }

    fn searching(&self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(area, Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, "Searching"));
        let moving = self.lib.settings.search_motion;
        let t = if moving { ui.input(|i| i.time) as f32 } else { 0.0 };
        let p = ui.painter();
        let color = self.aura.accent;
        let center = area.center();
        let lens = center + vec2((t * 2.4).sin() * 42.0, 0.0);
        // Magnify the part of the waveform under the moving lens.
        for i in -12i32..=12 {
            let x = center.x + i as f32 * 7.0;
            let d = ((x - lens.x).abs() / 24.0).min(1.0);
            let wave = (t * 4.0 + i as f32 * 0.88).sin().abs();
            let height = 4.0 + (7.0 + 20.0 * (1.0 - d)) * wave;
            let bar = Rect::from_center_size(pos2(x, center.y), vec2(3.5, height));
            p.rect_filled(bar, 2, lerp(color, TEXT2, d).gamma_multiply(1.0 - i.unsigned_abs() as f32 / 18.0));
        }
        p.circle_stroke(lens, 24.0, Stroke::new(3.0, color));
        p.line_segment([lens + Vec2::splat(17.0), lens + Vec2::splat(30.0)], Stroke::new(4.0, color));
        if moving {
            ui.ctx().request_repaint();
        }
    }

    fn save_queue_button(&mut self, ui: &mut Ui) {
        if self.queue.is_empty() {
            return;
        }
        let button = icon_btn(ui, icon::FLOPPY_DISK, None, 32.0).on_hover_text("Save queue as playlist");
        egui::Popup::menu(&button).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.set_width(264.0);
            ui.with_layout(egui::Layout::top_down(Align::Min), |ui| {
                ui.label(RichText::new("Save queue as playlist").font(FontId::new(16.0, semibold())).color(TEXT));
                let r = ui.add(input(&mut self.queue_name, "Playlist name", f32::INFINITY, 14.0));
                if button.clicked() {
                    r.request_focus();
                }
                let name = self.queue_name.trim();
                let taken = self.lib.playlists.contains_key(name);
                if taken {
                    ui.label(RichText::new("That name is already in use").color(TEXT2));
                }
                let valid = !taken && !name.is_empty();
                let save = ui.add_enabled_ui(valid, |ui| pill(ui, "Save", self.aura.accent, INK)).inner.clicked();
                if valid && (save || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))) {
                    self.lib.playlists.insert(name.to_owned(), self.queue.clone());
                    self.lib.save();
                    self.toast(format!("Saved to {name}"));
                    self.queue_name.clear();
                    ui.close();
                }
            });
        });
    }

    /// The queue beside the page: what's playing, then what's next. Drag to reorder.
    fn queue_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Queue").font(FontId::new(18.0, semibold())).color(TEXT));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if icon_btn(ui, icon::X, None, 32.0).on_hover_text("Close").clicked() {
                    self.panel = false;
                }
                self.save_queue_button(ui);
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
            let similar = next.clone().find(|i| !self.follow.added.is_empty() && self.follow.added.contains(&self.queue[*i].key()));
            if similar != Some(self.qpos + 1) {
                if !next.is_empty() {
                    ui.label(RichText::new("Next up").size(12.0).color(MUTED));
                    ui.add_space(6.0);
                } else if self.follow.finding {
                    ghost_rows(ui, 4);
                } else {
                    ui.add_space(24.0);
                    empty::scene(ui, empty::Ghost::Rows, "Nothing next", 144.0, self.aura.accent, self.lib.settings.motion);
                }
            }
            for i in next {
                if similar == Some(i) {
                    ui.add_space(if i > self.qpos + 1 { 16.0 } else { 0.0 });
                    ui.label(RichText::new("Similar songs").size(12.0).color(MUTED));
                    ui.add_space(6.0);
                }
                // the queue can be a whole library: only the rows on screen are drawn, the others keep their place
                let row = vec2(ui.available_width(), QUEUE_ROW_H);
                if !ui.is_rect_visible(Rect::from_min_size(ui.cursor().min, row)) {
                    ui.allocate_space(row);
                    continue;
                }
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
                let focused = resp.has_focus();
                if resp.hovered() || focused {
                    ui.painter().text(x.center(), egui::Align2::CENTER_CENTER, icon::X, FontId::proportional(15.0), TEXT2);
                }
                // the keyboard removes the focused row; the X only shows the same thing to the mouse
                if focused && ui.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
                    remove = Some(i);
                }
                if resp.clicked() {
                    if resp.interact_pointer_pos().is_some_and(|p| x.contains(p)) { remove = Some(i) } else { play = Some(i) }
                }
            }
        });
        if let Some((from, to)) = moved {
            let t = self.queue.remove(from);
            self.follow.added.remove(&t.key()); // placed by you now
            self.queue.insert(to, t);
        } else if let Some(i) = remove {
            self.queue.remove(i);
        } else if let Some(i) = play {
            self.qpos = i;
            self.start();
        }
    }

    fn radio_filters(&mut self, ui: &mut Ui) {
        let busy = self.busy.contains("radio");
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(RichText::new("Radio").font(FontId::new(34.0, semibold())).color(TEXT));
            if busy {
                ui.add(egui::Spinner::new().size(16.0));
            }
        });
        ui.add_space(12.0);

        let width = ui.available_width();
        let compact = width < 600.0;
        let icons = width >= 380.0;
        let accent = self.aura.accent;
        let mut picks = false;
        let tabs = ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(if icons { 24.0 } else { 12.0 }, 4.0);
            ui.spacing_mut().button_padding = vec2(0.0, 4.0);
            let tab = |ui: &mut Ui, symbol: &str, title: &str, selected: bool| {
                let label = if icons { format!("{symbol}  {title}") } else { title.to_string() };
                let label = RichText::new(label).font(FontId::new(15.0, semibold())).color(if selected { accent } else { TEXT2 });
                let resp = ui.add(egui::Button::new(label).frame(false).min_size(vec2(0.0, 44.0)));
                let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
                let r = resp.rect;
                let bar = Rect::from_min_size(r.left_bottom() - vec2(0.0, 3.0), vec2(r.width(), 3.0));
                ui.painter().rect_filled(bar, 2, if selected { accent } else { TEXT2.gamma_multiply(hover) });
                resp
            };
            picks = tab(ui, icon::SPARKLE, "Our picks", self.radio_label == "Our picks").clicked();
            if tab(ui, icon::HEART, "Most loved", self.radio_label == "Most loved").clicked() {
                self.search_radio(String::new(), false, "Most loved".into());
            }
            let genre = GENRES.iter().find(|(tag, _)| *tag == self.radio_label);
            let title = format!("{}  {}", genre.map_or("Genres", |g| g.1), icon::CARET_DOWN);
            let button = tab(ui, icon::SQUARES_FOUR, &title, genre.is_some());
            let open_id = ui.id().with("genres-open");
            let shown = egui::Popup::menu(&button).gap(8.0).show(|ui| {
                let now = ui.input(|i| i.time);
                let since = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(open_id, || now));
                if let Some(tag) = genre_menu(ui, &self.radio_label, since, accent) {
                    self.search_radio(tag.into(), true, tag.into());
                    ui.close();
                }
            });
            if shown.is_none() {
                ui.ctx().data_mut(|d| d.remove::<f64>(open_id));
            }
            if !compact {
                let remaining = ui.available_size_before_wrap().x;
                let w = remaining.min(280.0);
                ui.add_space(remaining - w);
                picks |= self.station_search(ui, w);
            }
        });
        ui.painter().hline(ui.max_rect().x_range(), tabs.response.rect.bottom(), Stroke::new(1.0, HAIR));
        if compact {
            ui.add_space(8.0);
            picks |= self.station_search(ui, width);
        }
        if picks {
            self.busy.remove("radio");
            self.radio_label = "Our picks".into();
            self.radio_query.clear();
            self.load_picks();
        }
    }

    /// Our picks, put together off the UI thread from the saved station lists.
    fn load_picks(&mut self) {
        if self.lib.settings.picks_seed == 0 {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
            self.lib.settings.picks_seed = nanos | 1;
            self.lib.save();
        }
        let day = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() / 86400);
        let seed = self.lib.settings.picks_seed ^ day.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let played: Vec<Track> = self.lib.recent.iter().chain(&self.lib.favorites).filter(|t| t.is_radio()).cloned().collect();
        let suggested = self.home.shelves.iter().find(|s| s.title == "Stations").cloned();
        self.spawn("radio", move || {
            let (list, why) = radio_picks(&played, suggested.as_ref(), seed, |tag| sources::radio_cached(tag, !tag.is_empty()));
            Msg::Picks(list, why)
        });
    }

    /// A new station list; its cards come in again only if it holds different stations.
    fn set_radios(&mut self, v: Vec<Track>) {
        if v.len() != self.radios.len() || v.iter().zip(&self.radios).any(|(a, b)| a.source != b.source) {
            self.radio_since = self.ctx.input(|i| i.time);
        }
        self.radios = v;
    }

    fn station_search(&mut self, ui: &mut Ui, width: f32) -> bool {
        let (r, _) = ui.allocate_exact_size(vec2(width, 36.0), Sense::hover());
        let frame = ui.painter().rect_filled(r, 10, white(16));
        ui.painter().text(r.left_center() + vec2(20.0, 0.0), egui::Align2::CENTER_CENTER, icon::MAGNIFYING_GLASS, FontId::proportional(17.0), TEXT2);
        let edit = egui::TextEdit::singleline(&mut self.radio_query)
            .hint_text(RichText::new("Search stations").color(TEXT2))
            .frame(egui::Frame::NONE)
            .vertical_align(Align::Center);
        let response = ui.place(r.shrink2(vec2(36.0, 0.0)), edit);
        if response.has_focus() {
            ui.painter().set(frame, egui::Shape::rect_filled(r, 10, white(26)));
            ui.painter().rect_stroke(r, 10, Stroke::new(1.0, self.aura.accent), egui::StrokeKind::Inside);
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let q = self.radio_query.trim().to_string();
            if q.is_empty() {
                return true;
            }
            if !self.private {
                self.lib.searched(&q);
            }
            self.search_radio(q.clone(), false, format!("“{q}”"));
        }
        !self.radio_query.is_empty()
            && ui
                .place(Rect::from_center_size(r.right_center() - vec2(18.0, 0.0), Vec2::splat(32.0)), egui::Button::new(icon::X).frame(false))
                .on_hover_text("Clear station search")
                .clicked()
    }

    fn central(&mut self, ui: &mut Ui) {
        self.backdrop = Some((ui.painter().add(egui::Shape::Noop), ui.clip_rect()));
        if self.view != View::NowPlaying && self.tube.side == tube::Side::Music {
            self.top_bar(ui);
        }
        // the top bar stays put; the page glides in from the side it lies on (deeper right, back left, another place below)
        let k = ((ui.input(|i| i.time) - self.page_since) / 0.28).clamp(0.0, 1.0) as f32;
        if k < 1.0 {
            ui.ctx().request_repaint();
        }
        let away = (1.0 - k).powi(4);
        let shift = if self.page_dir == 0.0 { vec2(0.0, 14.0) } else { vec2(self.page_dir * 36.0, 0.0) };
        let clip = ui.clip_rect();
        let rect = ui.available_rect_before_wrap().translate(shift * away);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(clip);
            ui.set_opacity(ease((k / 0.6).min(1.0)));
            // each kind of page keeps its own scroll position instead of opening where the last one was left
            let id = std::mem::discriminant(&self.view);
            ui.push_id(id, |ui| self.page(ui));
        });
    }

    /// The bell's list: a newer version and what changed in it, then what's new in this one.
    fn notifications(&mut self, ui: &mut Ui) {
        let accent = self.aura.accent;
        ui.set_width(360.0);
        ui.add_space(4.0);
        ui.label(RichText::new("Notifications").font(FontId::new(16.0, semibold())).color(TEXT));
        ui.add_space(12.0);
        let update = match &self.update {
            Update::Available(r) => Some((format!("Sonavelt {} is out", r.version), format!("You're on {}", updater::VERSION), r.notes.clone())),
            Update::Installing(v) => Some((format!("Downloading Sonavelt {v}"), String::new(), vec![])),
            Update::Ready(v) => Some((format!("Sonavelt {v} is installed"), "Restart to start using it".into(), vec![])),
            _ => None,
        };
        let mut act = None;
        egui::ScrollArea::vertical().max_height(460.0).show(ui, |ui| {
            if let Some((title, sub, points)) = &update {
                // the button above the notes, which can run past the bottom of the list
                notice(ui, icon::ARROW_CIRCLE_UP, accent, title, sub, points, |ui| {
                    ui.add_space(4.0);
                    match &self.update {
                        Update::Available(r) => {
                            if pill(ui, &format!("{}  Update to {}", icon::DOWNLOAD_SIMPLE, r.version), accent, INK).clicked() {
                                act = Some(false);
                            }
                        }
                        Update::Ready(_) => {
                            if pill(ui, &format!("{}  Restart now", icon::ARROW_CLOCKWISE), accent, INK).clicked() {
                                act = Some(true);
                            }
                        }
                        _ => {
                            ui.spinner();
                        }
                    }
                    ui.add_space(4.0);
                });
            }
            if !self.whats_new.is_empty() {
                if update.is_some() {
                    ui.add_space(12.0);
                    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, HAIR));
                    ui.add_space(12.0);
                }
                notice(ui, icon::SPARKLE, TEXT, &format!("What's new in {}", updater::VERSION), "The version you're on", &self.whats_new, |_| {});
            } else if update.is_none() {
                empty::scene(ui, empty::Ghost::Bell, "Nothing new", 144.0, accent, self.lib.settings.motion);
            }
            ui.add_space(4.0);
        });
        match act {
            Some(false) => self.install_update(),
            Some(true) => self.restart(&ui.ctx().clone()),
            None => {}
        }
    }

    /// Profile, notices and Settings, at the top right of every page.
    fn top_bar(&mut self, ui: &mut Ui) {
        let accent = self.aura.accent;
        let update = matches!(self.update, Update::Available(_) | Update::Ready(_));
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), egui::Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let gear = icon_btn(ui, icon::GEAR_SIX, (self.view == View::Settings).then_some(accent), 32.0);
            self.marks.insert("settings", gear.rect);
            if gear.on_hover_text("Settings").clicked() {
                if update {
                    self.category = Category::General;
                }
                self.set_view(View::Settings);
            }
            let unread = (update && !self.bell_seen) || (self.lib.seen_version != updater::VERSION && !self.whats_new.is_empty());
            let bell = icon_btn(ui, icon::BELL, None, 32.0);
            if unread {
                ui.painter().circle_filled(bell.rect.right_top() + vec2(-6.0, 6.0), 4.0, accent);
            }
            let bell = bell.on_hover_text("Notifications");
            if bell.clicked() {
                self.bell_seen = true;
                if self.lib.seen_version != updater::VERSION {
                    self.lib.seen_version = updater::VERSION.into();
                    self.lib.save();
                }
            }
            egui::Popup::menu(&bell)
                .align(egui::RectAlign::BOTTOM_END)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| self.notifications(ui));
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
            paint_avatar(ui, self.avatar.as_ref(), r.center(), 14.0, accent);
            ui.painter().circle_stroke(r.center(), 14.0, Stroke::new(1.0, white(40)));
            if resp.on_hover_text("Profile and sync").clicked() {
                self.category = Category::Profile;
                self.set_view(View::Settings);
            }
        });
        ui.add_space(4.0);
    }

    fn page(&mut self, ui: &mut Ui) {
        match self.view.clone() {
            View::Home => self.home_page(ui),
            View::NowPlaying => self.now_playing(ui),
            View::Settings => self.settings(ui),
            View::YouTube => {
                self.header(ui, "Search", "");
                self.search_field(ui);
                let q = self.yt_query.trim().to_string();
                if q.is_empty() || q != self.submitted {
                    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.search_start(ui));
                    return;
                }
                let tabs = [Tab::Songs, Tab::Stations, Tab::Library];
                let labels = [("Songs", Some(self.yt.len())), ("Stations", Some(self.found_stations.len())), ("Your library", Some(self.found.len()))];
                let row = ui.cursor().min;
                if let Some(i) = tab_row(ui, &labels, tabs.iter().position(|t| *t == self.tab).unwrap_or(0)) {
                    self.tab = tabs[i];
                }
                // the spinner and Save as playlist sit at the right end of the tab row
                let side = Rect::from_min_max(row, pos2(ui.max_rect().right(), row.y + 32.0));
                {
                    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(side).layout(egui::Layout::right_to_left(Align::Center)));
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if self.busy.contains("resolve") || self.busy.contains("import") {
                        ui.spinner();
                    }
                    // a pasted playlist link: keep it as a Sonavelt playlist
                    if q.starts_with("http")
                        && q.contains("list=")
                        && !self.yt.is_empty()
                        && !self.busy.contains("import")
                        && heart_btn(ui, false, 32.0).on_hover_text("Save as playlist").clicked()
                    {
                        let (tracks, url) = (self.yt.clone(), q.clone());
                        self.spawn("import", move || Msg::Imported(sources::youtube_playlist_title(&url), tracks));
                    }
                }
                ui.add_space(20.0);
                match self.tab {
                    Tab::Songs if self.busy.contains("yt") => self.searching(ui),
                    Tab::Stations if self.busy.contains("search-stations") => self.searching(ui),
                    Tab::Songs => self.list(ui, View::YouTube),
                    Tab::Stations => self.list(ui, View::Radio),
                    Tab::Library => self.list(ui, View::Found),
                }
            }
            View::Found => self.set_view(View::YouTube),
            View::Videos => self.videos_page(ui),
            View::VideoSearch(q) => self.search_page(ui, q),
            View::Channel(id) => self.channel_page(ui, &id),
            View::Subscriptions => self.subscriptions_page(ui),
            View::VideoLists => self.lists_page(ui),
            v @ (View::Watched | View::Later | View::Liked | View::VideoList(_) | View::LinkedList(_)) => self.kept_page(ui, &v),
            View::Watch(_) => self.watch_page(ui),
            View::Radio => {
                self.radio_filters(ui);
                ui.add_space(20.0);
                self.list(ui, View::Radio);
            }
            View::Favorites => {
                let head = self.cover_header(ui, (icon::HEART, FAVORITES_TILE), &[], "Playlist", "Favorites", &count(self.lib.favorites.len(), "song"));
                let any = !self.lib.favorites.is_empty();
                self.head_buttons(ui, &head, any, |app, ui| {
                    app.play_buttons(ui, View::Favorites);
                });
                self.list(ui, View::Favorites);
            }
            View::Artist(name) => self.artist_page(ui, &name),
            View::Songs => self.songs_page(ui),
            View::Artists => self.artists_page(ui),
            View::Albums => self.albums_page(ui),
            View::Album(name) => self.album_page(ui, &name),
            View::OwnAlbum(first) => self.own_album_page(ui, &first),
            View::Recent => {
                let top = ui.cursor().min;
                self.cover_header(ui, (icon::CLOCK_COUNTER_CLOCKWISE, white(24)), &[], "History", "Recently played", "");
                if !self.lib.recent.is_empty() {
                    corner_box(ui, top, &mut self.filter, "Filter");
                    ui.add_space(12.0);
                }
                self.list(ui, View::Recent);
            }
            View::Heard => self.heard_page(ui),
            View::Queue => {
                let meta = format!("{} tracks", self.queue.len());
                self.header(ui, "Queue", &meta);
                ui.horizontal(|ui| {
                    self.save_queue_button(ui);
                    if ui.button("Clear upcoming").clicked() {
                        self.queue.truncate(self.qpos + 1);
                    }
                });
                ui.add_space(20.0);
                self.list(ui, View::Queue);
            }
            View::Playlist(name) => {
                let count = self.lib.playlists.get(&name).map_or(0, Vec::len);
                let covers = self.lib.playlist_covers(&name);
                let total: f64 = self.lib.playlists.get(&name).map_or(0.0, |v| v.iter().filter_map(|t| t.duration).sum());
                let mut meta = if count == 1 { "1 song".into() } else { format!("{count} songs") };
                if total > 0.0 {
                    meta.push_str(&format!(" · {} min", (total / 60.0).round()));
                }
                let kind = if self.lib.pinned.contains(&name) { "Pinned playlist" } else { "Playlist" };
                let head = self.cover_header(ui, (icon::PLAYLIST, white(24)), &covers, kind, &name, &meta);
                self.playlist_menu(&head, &name);
                self.head_buttons(ui, &head, count > 0, |app, ui| {
                    if count > 0 {
                        app.play_buttons(ui, View::Playlist(name.clone()));
                    }
                    if soft(ui, |ui| icon_btn(ui, icon::PLUS, None, 36.0)).on_hover_text("Add songs").clicked() {
                        app.picker = Some(name.clone());
                        app.pick_query.clear();
                    }
                });
                self.list(ui, View::Playlist(name.clone()));
                self.suggestions(ui, &name);
            }
            View::Mix(i) => {
                let Some(mix) = self.home.mixes.get(i).cloned() else { return self.set_view(View::Home) };
                let covers: Vec<Track> = mix.tracks.iter().take(4).cloned().collect();
                let head = self.cover_header(ui, (icon::SPARKLE, white(24)), &covers, "Made for you", &mix.title, &count(mix.tracks.len(), "song"));
                self.head_buttons(ui, &head, true, |app, ui| {
                    app.play_buttons(ui, View::Mix(i));
                    app.keep_button(ui, &mix.title, &mix.tracks);
                });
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
        self.paint_background(ui);
        if self.lib.setup_pending {
            self.setup(&ctx);
            return;
        }
        if self.lib.settings.sides.is_none() {
            return self.ask_sides(&ctx);
        }
        self.keep_to_sides();
        if self.tour.is_none() {
            self.keys(&ctx);
        }
        self.picker_modal(&ctx);
        self.rename_modal(&ctx);
        self.path_modals(&ctx);
        self.tube_windows(&ctx);
        self.sync_confirm_modal(&ctx);
        self.sync_replace_modal(&ctx);
        self.tools_modal(&ctx);
        self.equalizer(&ctx);
        if self.keys_open {
            let mut open_settings = false;
            let m = egui::Modal::new("shortcuts".into()).frame(lists::window_frame()).show(&ctx, |ui| {
                ui.set_width(380.0);
                ui.label(RichText::new("Keyboard shortcuts").font(FontId::new(20.0, semibold())).color(TEXT));
                ui.add_space(10.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                for action in Action::ALL {
                    let key = self.lib.settings.shortcuts.get(action).map(Binding::label).unwrap_or_else(|| "Not set".into());
                    let key_color = if self.lib.settings.shortcuts.get(action).is_some() { TEXT } else { MUTED };
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(vec2(104.0, 24.0), egui::Layout::left_to_right(Align::Center), |ui| {
                            ui.set_min_width(104.0);
                            ui.label(RichText::new(key).font(FontId::monospace(12.0)).color(key_color));
                        });
                        ui.label(RichText::new(action.label()).color(TEXT2));
                    });
                }
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(vec2(104.0, 24.0), egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_width(104.0);
                        ui.label(RichText::new("Esc").font(FontId::monospace(12.0)).color(TEXT));
                    });
                    ui.label(RichText::new("Close a menu or this sheet").color(TEXT2));
                });
                ui.add_space(10.0);
                if ui.button("Edit in Settings").clicked() {
                    open_settings = true;
                }
            });
            if m.should_close() || open_settings {
                self.keys_open = false;
            }
            if open_settings {
                self.category = Category::Shortcuts;
                self.set_view(View::Settings);
            }
        }

        if let Err(e) = &self.engine {
            egui::Panel::top("err").frame(egui::Frame::new().fill(black(160)).inner_margin(Margin::symmetric(16, 8))).show(ui, |ui| {
                ui.label(RichText::new(format!("No audio output: {e}")).color(Color32::from_rgb(255, 120, 120)));
            });
        }
        if self.video_screen(ui) {
            return;
        }
        // each mode fades in where the other was
        let video = self.tube.side == tube::Side::YouTube;
        let mode = ctx.animate_bool_with_time(egui::Id::new("mode"), video, 0.25);
        ui.set_opacity(if video { mode } else { 1.0 - mode });
        if video {
            self.tube_ui(ui);
        } else {
            self.music_ui(ui);
        }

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
                            // an area keeps its last size: a longer message would be broken to the one before
                            ui.set_max_width(600.0);
                            ui.label(RichText::new(msg).color(TEXT));
                        });
                });
                ctx.request_repaint();
            }
        }
        self.tour(&ctx);
    }
}

impl App {
    fn music_ui(&mut self, ui: &mut Ui) {
        // Now playing takes the whole window: its own controls replace the player bar and the sidebar
        let full = self.view == View::NowPlaying;
        if !full {
            egui::Panel::bottom("dock").resizable(false).show_separator_line(false).exact_size(88.0).frame(egui::Frame::new()).show(ui, |ui| self.dock(ui));
        }
        // one continuous window: the sidebar and queue are set apart by a tint and a hairline, not boxes
        let side = |m: Margin| egui::Frame::new().fill(black(70)).inner_margin(m);
        if !full {
            egui::Panel::left("nav")
                .exact_size(264.0)
                .resizable(false)
                .show_separator_line(true)
                .frame(side(Margin { left: 12, right: 12, top: 20 + edge::ROOM, bottom: 8 }))
                .show(ui, |ui| self.nav(ui));
        }
        if self.panel {
            egui::Panel::right("queue")
                .exact_size(340.0)
                .resizable(false)
                .show_separator_line(true)
                .frame(side(Margin { left: 16, right: 8, top: 16 + edge::ROOM * 3 / 2, bottom: 8 }))
                .show(ui, |ui| self.queue_panel(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(Margin { left: 32, right: 32, top: 24 + edge::ROOM, bottom: 8 }))
            .show(ui, |ui| self.central(ui));
    }
}

/// The songs a view shows, from the fields that hold them: borrowing only those leaves the rest of
/// `App` (the art cache) free to borrow mutably alongside.
#[allow(clippy::too_many_arguments)]
fn track_source<'a>(
    which: &View,
    yt: &'a [Track],
    radios: &'a [Track],
    lib: &'a Library,
    queue: &'a [Track],
    home: &'a recommend::Home,
    found: &'a [Track],
    songs: &'a [Track],
) -> &'a [Track] {
    match which {
        View::YouTube => yt,
        View::Radio => radios,
        View::Favorites => &lib.favorites,
        View::Recent | View::NowPlaying => &lib.recent,
        View::Settings | View::Home | View::Heard | View::Artist(_) => &[],
        View::Queue => queue,
        View::Playlist(n) => lib.playlists.get(n).map_or(&[][..], Vec::as_slice),
        View::Mix(i) => home.mixes.get(*i).map_or(&[][..], |m| &m.tracks),
        View::Found => found,
        View::Songs | View::Album(_) | View::OwnAlbum(_) => songs,
        View::Artists | View::Albums | View::Videos | View::VideoSearch(_) | View::Watched | View::Watch(_) => &[],
        View::Subscriptions | View::Channel(_) | View::Later | View::Liked | View::VideoLists | View::VideoList(_) | View::LinkedList(_) => &[],
    }
}

/// The next frame of what moves with the music: as soon as the screen takes one, or about 30 a second while another window is in use.
fn lively(ctx: &egui::Context) {
    if ctx.input(|i| i.focused) { ctx.request_repaint() } else { ctx.request_repaint_after(Duration::from_millis(50)) }
}

/// Where a song is played from; None for a station without a web address.
fn song_input(lib: &Library, warm: &mut HashMap<String, (sources::Address, Instant)>, t: &Track) -> Option<audio::Input> {
    Some(match &t.source {
        Source::Local(p) => audio::Input::FileOrUrl(p.display().to_string()),
        Source::Radio(u) => audio::Input::FileOrUrl(outside::is_web(u).then(|| u.clone())?),
        Source::Server(id) => audio::Input::FileOrUrl(subsonic::stream(id)?),
        Source::YouTube(id) => {
            if let Some(path) = lib.download_path(t) {
                return Some(audio::Input::FileOrUrl(path.to_string_lossy().into()));
            }
            let address = warm.entry(id.clone()).or_insert_with(|| (Default::default(), Instant::now()));
            if address.1.elapsed().as_secs() >= 3600 || address.0.failed() {
                *address = (Default::default(), Instant::now());
            }
            audio::Input::YouTube(id.clone(), address.0.clone())
        }
    })
}

/// Whether the queue is mostly this list's songs and the other way around: it can be shuffled, or a few changed since.
fn same_songs<'a>(list: &[Track], queue: impl Iterator<Item = &'a Track>) -> bool {
    let list: HashSet<&Source> = list.iter().map(|t| &t.source).collect();
    let queue: HashSet<&Source> = queue.map(|t| &t.source).collect();
    list.intersection(&queue).count() * 2 > list.len().max(queue.len())
}

/// Offline: the songs of `list` that can play, and where the one asked for (or the next playable one) is among them.
fn playable(list: Vec<Track>, i: usize, ok: impl Fn(&Track) -> bool) -> Option<(Vec<Track>, usize)> {
    let at = list.iter().skip(i).filter(|t| ok(t)).map(Track::key).next()?;
    let kept: Vec<Track> = list.into_iter().filter(|t| ok(t)).collect();
    let i = kept.iter().position(|t| t.key() == at)?;
    Some((kept, i))
}

/// Downloads whose files are not on this device, by key: a backup can list songs that were downloaded elsewhere.
fn check_downloads(saved: Vec<Track>) -> Msg {
    let missing = saved
        .into_iter()
        .filter(|t| match &t.source {
            Source::YouTube(id) => sources::offline_path(id).is_none_or(|p| matches!(p.try_exists(), Ok(false))),
            _ => true,
        })
        .map(|t| t.key())
        .collect();
    Msg::MissingDownloads(missing)
}

fn new_downloads<'a>(tracks: &[Track], saved: impl Iterator<Item = &'a Track>) -> Vec<Track> {
    let mut known: HashSet<_> = saved.map(Track::key).collect();
    tracks.iter().filter(|t| matches!(t.source, Source::YouTube(_)) && known.insert(t.key())).cloned().collect()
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
    selected: &'a HashSet<String>,
    reorderable: bool,
    /// Offline: songs that can't play are greyed out.
    offline: bool,
    /// On the page of this artist (their key), who needn't be named on every line.
    by: Option<&'a str>,
    /// In an open album, with its cover beside it: one line, without the cover.
    compact: bool,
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

fn collage_art(p: &egui::Painter, cache: &mut ArtCache, tracks: &[Track], r: Rect, radius: u8) {
    if tracks.len() >= 4 {
        let gap = 2.0_f32.min(r.width() * 0.04);
        let half = (r.width() - gap) / 2.0;
        let cell_r = (radius as f32 * 0.5).max(2.0) as u8;
        for (k, t) in tracks.iter().take(4).enumerate() {
            let cell = Rect::from_min_size(r.min + vec2((k % 2) as f32 * (half + gap), (k / 2) as f32 * (half + gap)), Vec2::splat(half));
            art_img(p, cache, t, cell, cell_r);
        }
    } else if let Some(first) = tracks.first() {
        art_img(p, cache, first, r, radius);
    }
}

fn art_img(p: &egui::Painter, cache: &mut ArtCache, t: &Track, r: Rect, radius: u8) {
    // most covers are sharp at this size as they are; logos come in any
    let a = if t.is_radio() { cache.sharp(t, r.height() * p.ctx().pixels_per_point()) } else { cache.get(t) };
    if let Some(a) = a {
        draw_art(p, a, r, radius);
    } else if !cache.failed(t) {
        // still loading: a drawn letter cover here would be swapped for the real one a moment later
        p.rect_filled(r, radius, white(8));
    } else if t.is_radio() {
        viz::station_cover(p, r, &t.key(), &t.title, radius);
    } else {
        viz::fallback_cover(p, r, &t.key(), &t.title, radius);
    }
}

fn draw_art(p: &egui::Painter, a: &art::Art, r: Rect, radius: u8) {
    let k = ((p.ctx().input(|i| i.time) - a.since) / 0.2).clamp(0.0, 1.0) as f32;
    if k < 1.0 {
        p.ctx().request_repaint();
        p.rect_filled(r, radius, white(8));
    }
    let p = &{
        let mut p = p.clone();
        p.multiply_opacity(k);
        p
    };
    if a.clear {
        // a drawn logo with see-through parts: whole on a quiet tile, with a small margin
        p.rect_filled(r, radius, white(14));
        let inner = r.shrink(r.width() * 0.05);
        let fit = if a.aspect > 1.0 { vec2(inner.width(), inner.width() / a.aspect) } else { vec2(inner.height() * a.aspect, inner.height()) };
        p.image(a.tex.id(), Rect::from_center_size(inner.center(), fit), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    } else {
        // everything with its own background fills the card, small favicons included
        p.add(egui::epaint::RectShape::filled(r, radius, Color32::WHITE).with_texture(a.tex.id(), art::cover_uv(a.aspect, r)));
    }
}

fn context_menu(resp: &egui::Response, i: usize, t: &Track, fav: bool, c: &RowCtx, act: &mut Option<RowAct>) {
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
        if !t.is_radio() && ui.button(format!("{}  Play similar songs", icon::SPARKLE)).clicked() {
            *act = Some(RowAct::Similar(i));
        }
        if ui.button(format!("{}  {}", icon::HEART, if fav { "Remove from favorites" } else { "Add to favorites" })).clicked() {
            *act = Some(RowAct::Fav(i));
        }
        if matches!(t.source, Source::YouTube(_)) {
            let label = if c.lib.download_path(t).is_some() { "Remove download" } else { "Download for offline listening" };
            if ui.button(format!("{}  {label}", icon::DOWNLOAD_SIMPLE)).clicked() {
                *act = Some(RowAct::Download(i));
            }
        }
        if let Some(name) = playlist_menu(ui, icon::PLAYLIST, c.names) {
            *act = Some(RowAct::AddTo(i, name));
        }
        if !t.is_radio() && !t.artist.trim().is_empty() && ui.button(format!("{}  Go to artist", icon::USER)).clicked() {
            *act = Some(RowAct::Artist(i));
        }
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

fn track_list(ui: &mut Ui, list: &[Track], idx: &[usize], c: &RowCtx, cache: &mut ArtCache, moved: &mut Option<(usize, usize)>) -> Option<RowAct> {
    let mut act = None;
    // shrinks to a short list's height, so what follows the list (a playlist's suggestions) sits right under it
    egui::ScrollArea::vertical().auto_shrink([false, true]).show_rows(ui, ROW_H, idx.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // clear of the scroll bar, and as wide as what's above the list
        ui.set_max_width(ui.available_width() - 12.0);
        let first = range.start;
        for (n, &i) in idx[range].iter().enumerate() {
            act = track_row(ui, list, i, first + n + 1, c, cache, moved).or(act.take());
        }
    });
    act
}

/// One song of a list, numbered `n`.
fn track_row(ui: &mut Ui, list: &[Track], i: usize, n: usize, c: &RowCtx, cache: &mut ArtCache, moved: &mut Option<(usize, usize)>) -> Option<RowAct> {
    let mut act = None;
    let t_now = ui.input(|i| i.time) as f32;
    let t = &list[i];
    let is_cur = c.is_current(i, t);
    let is_sel = c.selected.contains(&t.key());
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), if c.compact { COMPACT_H } else { ROW_H }), Sense::click_and_drag());
    if resp.drag_started() {
        let tracks = if is_sel && c.selected.len() > 1 { list.iter().filter(|x| c.selected.contains(&x.key())).cloned().collect() } else { vec![t.clone()] };
        resp.dnd_set_drag_payload(DragTracks { tracks, from: c.reorderable.then_some(i) });
    }
    if c.reorderable {
        if let Some(payload) = resp.dnd_hover_payload::<DragTracks>()
            && let Some(from) = payload.from.filter(|&f| f != i)
        {
            let y = if from < i { r.bottom() } else { r.top() };
            ui.painter().hline(r.x_range(), y, Stroke::new(2.0, c.accent));
        }
        if let Some(payload) = resp.dnd_release_payload::<DragTracks>()
            && let Some(from) = payload.from
        {
            *moved = Some((from, i));
        }
    }
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    warm_on_rest(ui, t, hover);
    let mut dim = ui.painter().clone();
    if c.offline && !c.lib.offline_ok(t) {
        dim.multiply_opacity(0.35);
    }
    let p = &dim;
    if is_sel {
        p.rect_filled(r, 12, c.accent.gamma_multiply(0.18));
    } else if is_cur {
        p.rect_filled(r, 12, SELECTED);
    } else if hover > 0.0 {
        p.rect_filled(r, 12, white((13.0 * hover) as u8));
    }
    let num = r.left_center() + vec2(26.0, 0.0);
    if is_cur {
        viz::eq(p, num - vec2(4.0, 0.0), t_now, c.level, c.playing, c.accent);
    } else if hover > 0.5 {
        p.text(num, egui::Align2::RIGHT_CENTER, icon::PLAY_FULL, FontId::proportional(14.0), TEXT);
    } else {
        p.text(num, egui::Align2::RIGHT_CENTER, n.to_string(), FontId::monospace(12.0), MUTED);
    }
    let online = matches!(t.source, Source::YouTube(_));
    let saved = online && c.lib.downloads.iter().any(|d| d.source == t.source);
    let title_col = if is_cur { c.accent } else { TEXT };
    let (title, artist) = shown(t);
    let fav = c.lib.is_fav(t);
    let from_right = |x: f32| Rect::from_center_size(pos2(r.right() - x, r.center().y), Vec2::splat(28.0));
    let (download, heart, plus);
    let theirs = c.by.is_some_and(|by| library::artist_key(&artist) == by);
    if c.compact {
        // the time stands where the plus comes up
        (download, heart, plus) = (from_right(98.0), from_right(20.0), from_right(58.0));
        let room = r.width() - 44.0 - if online { 114.0 } else { 84.0 };
        let y = r.center().y - 9.0;
        text(p, pos2(r.left() + 44.0, y), &title, 14.0, title_col, room, if is_cur { semibold() } else { FontFamily::Proportional });
        if !theirs {
            let used = p.layout_no_wrap(title.clone(), FontId::proportional(14.0), TEXT).size().x + 10.0;
            if used + 40.0 < room {
                text(p, pos2(r.left() + 44.0 + used, y + 1.0), &artist, 13.0, MUTED, room - used, FontFamily::Proportional);
            }
        }
        if let Some(d) = t.duration {
            p.text(
                pos2(r.right() - 44.0, r.center().y),
                egui::Align2::RIGHT_CENTER,
                fmt_time(d),
                FontId::proportional(13.0),
                TEXT2.gamma_multiply(1.0 - hover),
            );
        }
    } else {
        (download, heart, plus) = (from_right(152.0), from_right(24.0), from_right(120.0));
        let thumb = Rect::from_min_size(r.min + vec2(44.0, 8.0), Vec2::splat(40.0));
        art_img(p, cache, t, thumb, 8);
        let text_w = r.width() - if online { 276.0 } else { 244.0 };
        text(p, thumb.right_top() + vec2(14.0, 1.0), &title, 15.0, title_col, text_w, semibold());
        let under = t.album.as_ref().filter(|_| theirs).unwrap_or(&artist);
        text(p, thumb.right_top() + vec2(14.0, 21.0), under, 13.0, TEXT2, text_w, FontFamily::Proportional);
        let time = t.duration.map(fmt_time).or(t.is_radio().then(|| "Live".into()));
        if let Some(time) = time {
            p.text(pos2(r.right() - 52.0, r.center().y), egui::Align2::RIGHT_CENTER, time, FontId::proportional(13.0), MUTED);
        }
    }
    let pointer = ui.input(|i| i.pointer.hover_pos()).unwrap_or_default();
    let hl = |rect: Rect| if rect.contains(pointer) { TEXT } else { TEXT2 };
    // in what you keep, downloading is in the menu
    let quick = online && !saved && !c.removable;
    if saved || (quick && hover > 0.0) {
        let (icon, color) = if saved { (icon::CHECK_CIRCLE, c.accent) } else { (icon::DOWNLOAD_SIMPLE, hl(download).gamma_multiply(hover)) };
        p.text(download.center(), egui::Align2::CENTER_CENTER, icon, FontId::proportional(17.0), color);
    }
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
        } else if quick && download.contains(at) {
            RowAct::Download(i)
        } else {
            RowAct::Play(i)
        });
    }
    let resp = if heart.contains(pointer) {
        resp.on_hover_text(if fav { "Remove from favorites" } else { "Add to favorites" })
    } else if plus.contains(pointer) {
        resp.on_hover_text("Add to queue")
    } else if (saved || quick) && download.contains(pointer) {
        resp.on_hover_text(if saved { "Available offline" } else { "Download for offline listening" })
    } else {
        resp
    };
    context_menu(&resp, i, t, fav, c, &mut act);
    act
}

fn near_grid_end(visible: &std::ops::Range<usize>, rows: usize) -> bool {
    visible.start > 0 && visible.end + 2 >= rows
}

/// Artwork cards: 16:9 for YouTube videos, square for songs and radio stations.
/// `since`: when this list arrived; its cards fade and rise in, row by row.
fn card_grid(ui: &mut Ui, list: &[Track], c: &RowCtx, cache: &mut ArtCache, square: bool, since: f64, reset: bool) -> (Option<RowAct>, bool) {
    let mut act = None;
    let gap = 20.0;
    let width = ui.available_width() - 12.0;
    let (cols, cw) = card_columns(width, if square { 176.0 } else { 248.0 }, gap);
    let ih = if square { cw } else { cw * 9.0 / 16.0 };
    let ch = ih + 64.0;
    let rows = list.len().div_ceil(cols);
    let mut scroll = egui::ScrollArea::vertical().auto_shrink(false);
    if reset {
        scroll = scroll.vertical_scroll_offset(0.0);
    }
    let mut near_end = false;
    scroll.show_rows(ui, ch + gap, rows, |ui, range| {
        near_end = near_grid_end(&range, rows);
        for row in range {
            let (band, _) = ui.allocate_exact_size(vec2(width, ch + gap), Sense::hover());
            for col in 0..cols {
                let i = row * cols + col;
                let Some(t) = list.get(i) else { break };
                let k = rise(ui, since, row.min(3) + col);
                let rect = Rect::from_min_size(band.min + vec2(col as f32 * (cw + gap), 12.0 * (1.0 - k)), vec2(cw, ch));
                // opacity set and restored in place: a scope per card would add item spacing under every row
                let o = ui.opacity();
                ui.multiply_opacity(k);
                if let Some(a) = card(ui, rect, ih, i, t, c, cache, "grid") {
                    act = Some(a);
                }
                ui.set_opacity(o);
            }
        }
    });
    (act, near_end)
}

/// How strongly placeholders show: a slow breath, so a page still loading doesn't look broken.
fn ghost_alpha(ui: &Ui) -> u8 {
    ui.ctx().request_repaint();
    (10.0 + 4.0 * (ui.input(|i| i.time) * 2.4).sin()) as u8
}

/// Where cards will be while they load: tiles with two lines under each, in the grid they'll fill.
fn ghost_cards(ui: &mut Ui, rows: usize, round: bool) {
    let gap = 20.0;
    let width = ui.available_width() - 12.0;
    let (cols, cw) = card_columns(width, 168.0, gap);
    let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (cw + 64.0 + gap)), Sense::hover());
    let a = ghost_alpha(ui);
    let p = ui.painter();
    for i in 0..rows * cols {
        let img = Rect::from_min_size(area.min + vec2((i % cols) as f32 * (cw + gap), (i / cols) as f32 * (cw + 64.0 + gap)), Vec2::splat(cw));
        p.rect_filled(img, if round { (cw / 2.0).min(255.0) as u8 } else { 10 }, white(a));
        for (y, w, h) in [(15.0, 0.6, 10.0), (35.0, 0.4, 8.0)] {
            let x = if round { img.center().x - cw * w / 2.0 } else { img.left() + 2.0 };
            p.rect_filled(Rect::from_min_size(pos2(x, img.bottom() + y), vec2(cw * w, h)), 4, white(a * 2 / 3));
        }
    }
}

/// Where song rows will be while they load.
fn ghost_rows(ui: &mut Ui, n: usize) {
    let a = ghost_alpha(ui);
    for i in 0..n {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, ROW_H), Sense::hover());
        let p = ui.painter();
        let cover = Rect::from_center_size(r.left_center() + vec2(64.0, 0.0), Vec2::splat(40.0));
        p.rect_filled(cover, 4, white(a));
        let w = [0.32, 0.24, 0.4, 0.28][i % 4] * r.width();
        p.rect_filled(Rect::from_min_size(cover.right_top() + vec2(14.0, 6.0), vec2(w, 10.0)), 4, white(a * 2 / 3));
        p.rect_filled(Rect::from_min_size(cover.right_top() + vec2(14.0, 25.0), vec2(w * 0.6, 8.0)), 4, white(a / 2));
    }
}

/// A section heading's place while its section loads.
fn ghost_heading(ui: &mut Ui) {
    let a = ghost_alpha(ui);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(Rect::from_min_size(r.min + vec2(0.0, 12.0), vec2(220.0, 24.0)), 6, white(a));
    p.rect_filled(Rect::from_min_size(r.min + vec2(0.0, 44.0), vec2(150.0, 9.0)), 4, white(a * 2 / 3));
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

fn search_hint(time: f64) -> &'static str {
    let words = ["Search Songs", "Search Stations", "Search Files"];
    let step = time.max(0.0) / 3.2;
    let word = words[step as usize % words.len()];
    let t = step.fract() * 3.2;
    let letters = (t / 0.095).min((3.2 - t) / 0.065) as usize;
    &word[..("Search ".len() + letters).min(word.len())]
}

fn with_key(label: &str, key: &str) -> String {
    if key.is_empty() { label.to_owned() } else { format!("{label}  {key}") }
}

fn consume_binding(ctx: &egui::Context, binding: &Binding, allow_repeat: bool) -> bool {
    let Some(target) = Key::from_name(&binding.key) else { return false };
    ctx.input_mut(|i| {
        let Some(pos) = i.events.iter().position(|e| {
            matches!(
                e,
                egui::Event::Key { key, pressed: true, repeat, modifiers, .. }
                    if *key == target
                        && (allow_repeat || !repeat)
                        && binding.matches_mods(modifiers.ctrl || modifiers.command, modifiers.alt, modifiers.shift)
            )
        }) else {
            return false;
        };
        i.events.remove(pos);
        if target == Key::Slash && !binding.has_mods() && !binding.shift {
            i.events.retain(|e| !matches!(e, egui::Event::Text(t) if t == "/"));
        }
        true
    })
}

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
    let mut dim = ui.painter().clone();
    if c.offline && !c.lib.offline_ok(t) {
        dim.multiply_opacity(0.35);
    }
    let p = &dim;
    art_img(p, cache, t, img, 10);
    if hover > 0.0 {
        p.rect_filled(img, 10, black((70.0 * hover) as u8));
        let btn = img.right_bottom() - vec2(28.0, 28.0) + vec2(0.0, 6.0 * (1.0 - hover));
        p.circle_filled(btn, 20.0, black((150.0 * hover) as u8));
        p.circle_stroke(btn, 20.0, Stroke::new(1.0, white((40.0 * hover) as u8)));
        play_glyph(p, btn, 20.0, TEXT.gamma_multiply(hover), is_cur && c.playing);
    }
    if is_cur {
        p.rect_stroke(img, 10, Stroke::new(2.0, c.accent), egui::StrokeKind::Inside);
        let tag = Rect::from_min_size(img.min + vec2(10.0, 10.0), vec2(28.0, 24.0));
        p.rect_filled(tag, 8, black(170));
        viz::eq(p, tag.center() + vec2(1.0, 0.0), ui.input(|i| i.time) as f32, c.level, c.playing, c.accent);
    }
    if let Some(d) = t.duration {
        let s = fmt_time(d);
        let tag = Rect::from_min_size(img.min + vec2(10.0, ih - 30.0), vec2(8.0 + 7.0 * s.len() as f32, 20.0));
        p.rect_filled(tag, 6, black(170));
        p.text(tag.center(), egui::Align2::CENTER_CENTER, s, FontId::proportional(12.0), TEXT);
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
    context_menu(&resp, i, t, fav, c, &mut act);
    act
}

fn text(p: &egui::Painter, pos: egui::Pos2, s: &str, size: f32, color: Color32, max_w: f32, family: FontFamily) {
    let font = FontId::new(size, family);
    let s = if rtl::has(s) { rtl::arranged(p, s, &font, max_w, 1) } else { s.to_string() };
    let mut job = egui::text::LayoutJob::single_section(s, egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_w.max(20.0));
    p.galley(pos, p.layout_job(job), color);
}

/// A row of text tabs over a hairline, the open one underlined; a count, when given, follows in a quieter tone.
fn tab_row(ui: &mut Ui, tabs: &[(&str, Option<usize>)], selected: usize) -> Option<usize> {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
    ui.painter().hline(row.x_range(), row.bottom() - 0.5, Stroke::new(1.0, HAIR));
    let mut x = row.left();
    let mut picked = None;
    for (i, (name, n)) in tabs.iter().enumerate() {
        let g = ui.painter().layout_no_wrap(name.to_string(), FontId::proportional(14.0), TEXT);
        let num = n.filter(|&n| n > 0).map(|n| ui.painter().layout_no_wrap(n.to_string(), FontId::proportional(12.0), TEXT));
        let w = g.size().x + num.as_ref().map_or(0.0, |n| n.size().x + 6.0);
        let r = Rect::from_min_size(pos2(x, row.top()), vec2(w, row.height()));
        let resp = ui.interact(r, ui.id().with(("tab", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let on = ui.ctx().animate_bool_with_time(resp.id, selected == i || resp.hovered() || resp.has_focus(), 0.15);
        let sel = ui.ctx().animate_bool_with_time(resp.id.with("sel"), selected == i, 0.2);
        let p = ui.painter();
        let y = r.center().y - 2.0;
        p.galley(pos2(r.left(), y - g.size().y / 2.0), g.clone(), lerp(lerp(MUTED, TEXT2, 0.5), TEXT, on));
        if let Some(num) = num {
            p.galley(pos2(r.left() + g.size().x + 6.0, y - num.size().y / 2.0 + 1.0), num, MUTED);
        }
        if resp.has_focus() {
            p.rect_stroke(r, 6, Stroke::new(2.0, TEXT), egui::StrokeKind::Inside);
        }
        if sel > 0.01 {
            let half = r.width() / 2.0 * sel;
            p.hline(r.center().x - half..=r.center().x + half, row.bottom() - 1.0, Stroke::new(2.0, TEXT));
        }
        if resp.clicked() {
            picked = Some(i);
        }
        x = r.right() + 24.0;
    }
    picked
}

fn nav_item(ui: &mut Ui, ic: &str, label: &str, count: Option<usize>, selected: bool, dot: Option<Color32>, accent: Color32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let sel = ui.ctx().animate_bool_with_time(resp.id.with("sel"), selected, 0.2);
    let p = ui.painter();
    p.rect_filled(r, 8, white((13.0 * hov + 18.0 * sel) as u8));
    if resp.has_focus() {
        p.rect_stroke(r, 8, Stroke::new(2.0, TEXT), egui::StrokeKind::Inside);
    }
    let col = lerp(TEXT2, TEXT, sel.max(hov));
    let ic_col = lerp(col, accent, sel);
    p.text(r.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, ic, FontId::proportional(18.0), ic_col);
    let right_pad = if count.is_some() || dot.is_some() { 44.0 } else { 12.0 };
    let family = if selected { semibold() } else { FontFamily::Proportional };
    text(p, r.left_center() + vec2(44.0, -9.0), label, 14.0, col, r.width() - 44.0 - right_pad, family);
    if let Some(c) = dot {
        p.circle_filled(r.right_center() - vec2(16.0, 0.0), 4.0, c);
    } else if let Some(n) = count.filter(|&n| n > 0) {
        p.text(r.right_center() - vec2(12.0, 0.0), egui::Align2::RIGHT_CENTER, n.to_string(), FontId::monospace(11.0), MUTED);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

const QUEUE_ROW_H: f32 = 52.0;

/// A compact song row for the queue panel; `current` paints it as playing, in that color.
fn queue_row(ui: &mut Ui, cache: &mut ArtCache, t: &Track, current: Option<Color32>) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), QUEUE_ROW_H), Sense::click_and_drag());
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let p = ui.painter();
    p.rect_filled(r, 8, white((12.0 * hov) as u8));
    if resp.has_focus() {
        p.rect_stroke(r, 8, Stroke::new(2.0, TEXT), egui::StrokeKind::Inside);
    }
    let art = Rect::from_min_size(r.min + vec2(6.0, 6.0), Vec2::splat(40.0));
    art_img(p, cache, t, art, 6);
    let (title, artist) = shown(t);
    let w = r.right() - art.right() - 48.0;
    text(p, art.right_top() + vec2(12.0, 2.0), &title, 14.0, current.unwrap_or(TEXT), w, semibold());
    text(p, art.right_top() + vec2(12.0, 21.0), &artist, 12.0, TEXT2, w, FontFamily::Proportional);
    resp
}

/// A row in Your library: a cover (the first song's art, or an icon on a tile), the name, and what it is.
#[allow(clippy::too_many_arguments)]
fn lib_item(
    ui: &mut Ui,
    cache: &mut ArtCache,
    tile: (&str, Color32),
    covers: &[Track],
    name: &str,
    meta: &str,
    selected: bool,
    pinned: bool,
    accent: Color32,
) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), Sense::click());
    if !covers.is_empty() && !ui.is_rect_visible(r) {
        // its pictures get ready before you scroll to it
        covers.iter().take(4).for_each(|t| cache.soon(t));
        return resp;
    }
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let sel = ui.ctx().animate_bool_with_time(resp.id.with("sel"), selected, 0.2);
    let p = ui.painter();
    p.rect_filled(r, 8, white((12.0 * hov + 18.0 * sel) as u8));
    let art = Rect::from_min_size(r.min + vec2(10.0, 8.0), Vec2::splat(40.0));
    if !covers.is_empty() {
        collage_art(p, cache, covers, art, 6);
    } else {
        p.rect_filled(art, 6, tile.1);
        p.text(art.center(), egui::Align2::CENTER_CENTER, tile.0, FontId::proportional(18.0), TEXT);
    }
    let right_pad = if pinned { 32.0 } else { 14.0 };
    let w = r.right() - art.right() - right_pad;
    text(p, art.right_top() + vec2(12.0, 2.0), name, 14.0, TEXT, w, if selected { semibold() } else { FontFamily::Proportional });
    text(p, art.right_top() + vec2(12.0, 22.0), meta, 12.0, MUTED, w, FontFamily::Proportional);
    if pinned {
        p.text(r.right_center() - vec2(14.0, 0.0), egui::Align2::CENTER_CENTER, icon::PUSH_PIN, FontId::proportional(13.0), accent.gamma_multiply(0.85));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The playlist an import is making, in Your library while its songs are found: it slides in, and
/// a thin bar fills as songs are matched.
fn import_row(ui: &mut Ui, job: &Importing, accent: Color32) {
    let now = ui.input(|i| i.time);
    let k = (((now - job.since) / 0.3).clamp(0.0, 1.0) as f32).powf(0.5);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0 * k), Sense::hover());
    let p = ui.painter().with_clip_rect(r);
    let x = -16.0 * (1.0 - k);
    p.rect_filled(r, 8, white((14.0 * k) as u8));
    let art = Rect::from_min_size(r.min + vec2(10.0 + x, 8.0), Vec2::splat(40.0));
    p.rect_filled(art, 6, accent.gamma_multiply(0.3 * k));
    egui::Spinner::new().size(18.0).color(TEXT.gamma_multiply(k)).paint_at(ui, art.shrink(11.0));
    let w = r.right() - art.right() - 14.0;
    let done = job.done.load(std::sync::atomic::Ordering::Relaxed).min(job.total);
    let meta = if job.total == 0 { "Reading the playlist…".to_string() } else { format!("Finding songs · {done} of {}", job.total) };
    text(&p, art.right_top() + vec2(12.0, 2.0), &job.name, 14.0, TEXT.gamma_multiply(k), w, semibold());
    text(&p, art.right_top() + vec2(12.0, 21.0), &meta, 12.0, MUTED.gamma_multiply(k), w, FontFamily::Proportional);
    let track = Rect::from_min_size(art.right_bottom() + vec2(12.0, -4.0), vec2(w, 2.0));
    let share = if job.total == 0 { 0.0 } else { done as f32 / job.total as f32 };
    let shown = ui.ctx().animate_value_with_time(ui.id().with("import_bar"), share, 0.3);
    p.rect_filled(track, 1, white(24));
    p.rect_filled(Rect::from_min_size(track.min, vec2(track.width() * shown, 2.0)), 1, accent);
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
}

/// "Add to playlist" in a song's menu. A click in its field is for typing, so it doesn't close it.
fn playlist_menu(ui: &mut Ui, ic: &str, names: &[String]) -> Option<String> {
    let stay = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let (_, inner) = egui::containers::menu::SubMenuButton::new(format!("{ic}  Add to playlist")).config(stay).ui(ui, |ui| pick_playlist(ui, names));
    inner?.inner
}

/// The playlists a song can go to, under a field that makes a new one.
fn pick_playlist(ui: &mut Ui, names: &[String]) -> Option<String> {
    let id = ui.id().with("new-playlist");
    let mut name = ui.data_mut(|d| d.get_temp::<String>(id)).unwrap_or_default();
    let r = ui.add(input(&mut name, &format!("{}  New playlist", icon::PLUS), 200.0, 13.0));
    let made = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !name.trim().is_empty();
    let mut picked = made.then(|| std::mem::take(&mut name).trim().to_string());
    ui.data_mut(|d| d.insert_temp(id, name));
    for n in names {
        if ui.button(n).clicked() {
            picked = Some(n.clone());
        }
    }
    if picked.is_some() {
        ui.close();
    }
    picked
}

fn pill(ui: &mut Ui, label: &str, fill: Color32, color: Color32) -> egui::Response {
    let font = FontId::new(14.0, semibold());
    let galley = ui.painter().layout_no_wrap(label.to_string(), font.clone(), color);
    let (r, resp) = ui.allocate_exact_size(vec2(galley.size().x + 28.0, 36.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let r2 = if resp.is_pointer_button_down_on() { r.shrink(1.0) } else { r };
    let p = ui.painter();
    p.rect_filled(r2, 8, fill);
    p.rect_filled(r2, 8, white((16.0 * h) as u8));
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
        p.text(center, egui::Align2::CENTER_CENTER, icon::HEART_FULL, FontId::proportional(size), HEART_RED);
    } else {
        p.text(center, egui::Align2::CENTER_CENTER, icon::HEART, FontId::proportional(size), idle);
    }
}

fn heart_btn(ui: &mut Ui, fav: bool, room: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(room), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let pop = ui.ctx().animate_bool_with_time(resp.id.with("fav"), fav, 0.2);
    let p = ui.painter();
    p.circle_filled(r.center(), room / 2.0, white((18.0 * h) as u8));
    // a small pop when it turns red
    let size = 19.0 * (1.0 + 0.25 * (pop * std::f32::consts::PI).sin());
    heart_icon(p, r.center(), size, fav, lerp(TEXT2, TEXT, h));
    resp
}

/// A quiet line above Settings: an icon, a few words, more on hover.
fn status_line(ui: &mut Ui, ic: &str, label: &str, more: &str) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
    let p = ui.painter();
    p.text(r.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, ic, FontId::proportional(16.0), TEXT2);
    text(p, r.left_center() + vec2(42.0, -9.0), label, 13.0, TEXT2, r.width() - 50.0, FontFamily::Proportional);
    resp.on_hover_text(more)
}

/// A round button with a soft fill, so the ones beside a page's play button look like a set with it.
fn soft(ui: &mut Ui, button: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    let back = ui.painter().add(egui::Shape::Noop);
    let resp = button(ui);
    ui.painter().set(back, egui::Shape::circle_filled(resp.rect.center(), resp.rect.width() / 2.0, white(20)));
    resp
}

/// The large round play button of a collection page.
fn round_play(ui: &mut Ui, accent: Color32, pause: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let rad = if resp.is_pointer_button_down_on() { 19.0 } else { 20.0 + 1.0 * h };
    let p = ui.painter();
    p.circle_filled(r.center(), rad, accent);
    play_glyph(p, r.center(), 18.0, INK, pause);
    resp
}

/// The wash behind a collection header: `tex` (or plain `tint`) over the top of the page, fading out downwards.
fn backdrop_mesh(tex: egui::TextureId, uv: Rect, tint: Color32, band: Rect) -> egui::Shape {
    let mut m = egui::Mesh::with_texture(tex);
    // strength at the top, two thirds down and the bottom: a soft fall-off instead of a hard edge
    for (k, (t, strength)) in [(0.0, 0.5), (0.6, 0.3), (1.0, 0.0)].into_iter().enumerate() {
        let y = band.top() + band.height() * t;
        let v = uv.top() + uv.height() * t;
        let c = tint.gamma_multiply(strength);
        m.vertices.push(egui::epaint::Vertex { pos: pos2(band.left(), y), uv: pos2(uv.left(), v), color: c });
        m.vertices.push(egui::epaint::Vertex { pos: pos2(band.right(), y), uv: pos2(uv.right(), v), color: c });
        if k > 0 {
            let i = (k as u32) * 2;
            m.add_triangle(i - 2, i - 1, i);
            m.add_triangle(i - 1, i + 1, i);
        }
    }
    egui::Shape::mesh(m)
}

/// One notification: an icon, what happened and, under it, the points that changed.
fn notice(ui: &mut Ui, ic: &str, tint: Color32, title: &str, sub: &str, points: &[String], action: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 16.0, tint.gamma_multiply(0.22));
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic, FontId::proportional(17.0), TEXT);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(title).font(FontId::new(14.0, semibold())).color(TEXT));
            if !sub.is_empty() {
                ui.label(RichText::new(sub).size(12.0).color(MUTED));
            }
            action(ui);
            if !points.is_empty() {
                ui.add_space(4.0);
            }
            for p in points {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (r, _) = ui.allocate_exact_size(vec2(4.0, 17.0), Sense::hover());
                    ui.painter().circle_filled(pos2(r.center().x, r.top() + 9.0), 2.0, MUTED);
                    ui.add(egui::Label::new(RichText::new(p).size(13.0).color(TEXT2)).wrap());
                });
            }
        });
    });
}

fn icon_btn(ui: &mut Ui, ic: &str, active: Option<Color32>, size: f32) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let p = ui.painter();
    p.circle_filled(r.center(), size / 2.0, white((18.0 * h) as u8));
    let col = active.unwrap_or(lerp(TEXT2, TEXT, h));
    let press = if resp.is_pointer_button_down_on() { 0.94 } else { 1.0 };
    let transport = matches!(ic, icon::SKIP_BACK | icon::SKIP_FORWARD);
    let (ic, font) = match ic {
        icon::SKIP_BACK => (fill::SKIP_BACK, FontId::new(19.0 * press, filled())),
        icon::SKIP_FORWARD => (fill::SKIP_FORWARD, FontId::new(19.0 * press, filled())),
        _ => (ic, FontId::proportional(19.0 * press)),
    };
    p.text(r.center(), egui::Align2::CENTER_CENTER, ic, font, if transport { TEXT } else { col });
    if active.is_some() && matches!(ic, icon::REPEAT | icon::REPEAT_ONCE | icon::SHUFFLE) {
        p.circle_filled(r.center() + vec2(0.0, 12.0), 1.6, col);
    }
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
        play_glyph(p, r.center(), 21.0, INK, playing);
    }
    resp
}

/// Thin slider. Reports while dragging if `live`, otherwise only on click / release
/// (used for seeking, which restarts the decoder).
fn slider(ui: &mut Ui, w: f32, value: f32, live: bool, fill_col: Color32) -> (egui::Response, Option<f32>) {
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
    let changed = live && resp.dragged() || resp.clicked() || resp.drag_stopped();
    (resp, if changed { pointer } else { None })
}

/// The big search field at the top of a search page. `typed`: the hint is being typed out, for this long. True when asked to search.
fn search_box(ui: &mut Ui, id: egui::Id, query: &mut String, hint: &str, typed: Option<f64>, motion: bool, accent: Color32) -> bool {
    let mut search = false;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().min(760.0), 52.0), Sense::hover());
    let bg = ui.painter().add(egui::Shape::Noop);
    let mut edit_rect = r.shrink2(vec2(48.0, 0.0));
    if r.width() >= 340.0 {
        edit_rect.max.x -= 48.0;
    }
    let edit = egui::TextEdit::singleline(query)
        .id(id)
        .frame(egui::Frame::NONE)
        .font(FontId::proportional(17.0))
        .vertical_align(Align::Center)
        .desired_width(f32::INFINITY);
    let response = ui.place(edit_rect, edit);
    let focused = response.has_focus();
    let anim = if motion { 0.16 } else { 0.0 };
    let f = ui.ctx().animate_bool_with_time(id.with("focus"), focused, anim);
    let h = ui.ctx().animate_bool_with_time(id.with("hover"), ui.rect_contains_pointer(r), anim);
    let p = ui.painter();
    p.set(bg, egui::Shape::rect_filled(r, 16, white((17.0 + h * 6.0 + f * 5.0) as u8)));
    p.rect_stroke(r, 16, Stroke::new(1.0 + f * 0.5, lerp(white(32), accent, f)), egui::StrokeKind::Inside);
    p.text(
        r.left_center() + vec2(24.0, 0.0),
        egui::Align2::CENTER_CENTER,
        icon::MAGNIFYING_GLASS,
        FontId::proportional(20.0 + 2.0 * f),
        lerp(TEXT2, accent, f),
    );
    if query.is_empty() {
        let hint = if typed.is_none() && edit_rect.width() < 260.0 { "Search" } else { hint };
        let p = p.with_clip_rect(edit_rect);
        let label = p.text(edit_rect.left_center() + vec2(4.0, 0.0), egui::Align2::LEFT_CENTER, hint, FontId::proportional(17.0), TEXT2);
        if let Some(t) = typed {
            let x = label.right() + 3.0;
            p.vline(x, r.center().y - 9.0..=r.center().y + 9.0, Stroke::new(1.5, accent.gamma_multiply(0.65 + 0.35 * (t as f32 * 5.0).cos())));
            ui.ctx().request_repaint_after(Duration::from_millis(32));
        }
    }
    if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
        search = true;
    }
    let button = |ui: &mut Ui, offset, symbol, tip| {
        let rect = Rect::from_center_size(r.right_center() - vec2(offset, 0.0), Vec2::splat(36.0));
        ui.place(rect, egui::Button::new(RichText::new(symbol).size(18.0).color(TEXT)).frame(false))
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tip)
            .clicked()
    };
    if !query.is_empty() {
        if button(ui, if r.width() >= 340.0 { 68.0 } else { 24.0 }, icon::X, "Clear search") {
            query.clear();
            response.request_focus();
        }
        if r.width() >= 340.0 && button(ui, 24.0, icon::ARROW_RIGHT, "Search") {
            search = true;
        }
    }
    if ui.interact(Rect::from_min_max(r.min, pos2(edit_rect.left(), r.bottom())), id.with("icon"), Sense::click()).clicked()
        || (query.is_empty() && ui.interact(Rect::from_min_max(pos2(edit_rect.right(), r.top()), r.max), id.with("shortcut"), Sense::click()).clicked())
    {
        response.request_focus();
    }
    ui.add_space(24.0);
    search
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
    ui.set_max_width(ui.available_width() - 12.0);
    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
        // as tall as the play button on its line
        tall_input(ui, s, "Filter", vec2(220.0, HEAD_BUTTONS));
    });
}

/// A search field of exactly this size, to stand in line with buttons.
fn tall_input(ui: &mut Ui, s: &mut String, hint: &str, size: Vec2) -> egui::Response {
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    let field = input(s, &format!("{}  {hint}", icon::MAGNIFYING_GLASS), size.x, 14.0).vertical_align(Align::Center);
    ui.put(r, field.min_size(size))
}

/// A search beside a page's title, which began at `top`: lower than it, clear of the buttons in the corner.
fn corner_box(ui: &mut Ui, top: egui::Pos2, s: &mut String, hint: &str) {
    let line = Rect::from_min_max(top + vec2(0.0, 28.0), pos2(ui.max_rect().right() - 12.0, top.y + 70.0));
    find_box(&mut ui.new_child(egui::UiBuilder::new().max_rect(line)), s, hint);
}

fn find_box(ui: &mut Ui, s: &mut String, hint: &str) {
    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
        ui.add(input(s, &format!("{}  {hint}", icon::MAGNIFYING_GLASS), 220.0, 14.0));
    });
}

fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// Where the profile picture was kept before it moved into the library.
fn old_avatar_path() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_default().join("sonavelt").join("avatar.png")
}

fn avatar_texture(ctx: &egui::Context, picture: &str) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(&BASE64.decode(picture).ok()?).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(ctx.load_texture("avatar", egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &img), egui::TextureOptions::LINEAR))
}

/// The middle square of a picture as a small JPEG in base64, light enough to sync.
fn profile_picture(from: &std::path::Path) -> Result<String, String> {
    let bytes = std::fs::read(from).map_err(|e| format!("Couldn't open that picture: {e}"))?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("Couldn't open that picture: {e}"))?;
    let side = img.width().min(img.height());
    let square = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
    let small = square.resize_exact(256, 256, image::imageops::FilterType::Lanczos3).to_rgba8();
    // JPEG has no transparency: clear parts turn black, as on Android
    let rgb = image::RgbImage::from_fn(256, 256, |x, y| {
        let [r, g, b, a] = small.get_pixel(x, y).0;
        image::Rgb([r, g, b].map(|c| (c as u16 * a as u16 / 255) as u8))
    });
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85).encode_image(&rgb).map_err(|e| format!("Couldn't save the picture: {e}"))?;
    Ok(BASE64.encode(jpeg))
}

/// Your picture in a circle, or a person mark until you pick one.
fn paint_avatar(ui: &Ui, picture: Option<&egui::TextureHandle>, center: egui::Pos2, radius: f32, accent: Color32) {
    match picture {
        Some(tex) => {
            let size = Vec2::splat(radius * 2.0);
            egui::Image::new((tex.id(), size)).corner_radius(radius as u8).paint_at(ui, Rect::from_center_size(center, size));
        }
        None => {
            ui.painter().circle_filled(center, radius, accent.gamma_multiply(0.35));
            ui.painter().text(center, egui::Align2::CENTER_CENTER, icon::USER, FontId::proportional(radius.mul_add(0.5, 9.0)), TEXT);
        }
    }
}

fn logo_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let n = 96;
    ctx.load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([n, n], &logo::rgba(n)), egui::TextureOptions::LINEAR)
}

#[cfg(target_os = "linux")]
/// Wayland takes window icons from a desktop entry, not from the app: install one (and the
/// icon) the first time, which also puts Sonavelt in the app launcher.
fn install_desktop_entry() {
    let Some(data) = dirs::data_dir() else { return };
    let exe = updater::current_exe();
    let icon = data.join("icons/hicolor/256x256/apps/sonavelt.png");
    if !icon.exists() {
        let _ = std::fs::create_dir_all(icon.parent().unwrap());
        let _ = image::save_buffer(&icon, &logo::rgba(256), 256, 256, image::ExtendedColorType::Rgba8);
    }
    let entry = data.join("applications/sonavelt.desktop");
    let body = format!(
        "[Desktop Entry]\nType=Application\nName=Sonavelt\nComment=YouTube and music, radio and your files\nExec={}\nIcon=sonavelt\nCategories=AudioVideo;Audio;Video;Player;\nStartupWMClass=sonavelt\n",
        desktop_exec(&exe.display().to_string())
    );
    if std::fs::read_to_string(&entry).ok().as_deref() != Some(body.as_str()) {
        let _ = std::fs::create_dir_all(entry.parent().unwrap());
        let _ = std::fs::write(&entry, body);
    }
}

/// A path quoted for a desktop entry's Exec line: unquoted, a space in the folder name breaks the
/// launcher. The spec escapes `"` `$` `` ` `` and `\` inside quotes, and the file format doubles backslashes.
/// A `%` starts a field code on the Exec line, so it is written `%%`.
#[cfg(target_os = "linux")]
fn desktop_exec(path: &str) -> String {
    let inner: String = path.chars().flat_map(|c| if matches!(c, '"' | '$' | '`' | '\\') { vec!['\\', c] } else { vec![c] }).collect();
    format!("\"{}\"", inner.replace('\\', "\\\\").replace('%', "%%"))
}

/// A solid play triangle, or pause bars, centered by eye in a round button of radius `r`: the icon
/// font's outline triangle sits off-center and reads thin at this size.
fn play_glyph(p: &egui::Painter, c: egui::Pos2, r: f32, color: Color32, pause: bool) {
    let h = r * 0.72;
    if pause {
        for dx in [-0.2, 0.2] {
            p.rect_filled(Rect::from_center_size(c + vec2(dx * r, 0.0), vec2(r * 0.17, h)), 2, color);
        }
    } else {
        // a triangle's middle is a third of its width from the flat side
        let w = h * 0.87;
        let x = c.x - w / 3.0;
        // its corners a little round, like the icons'
        let k = h * 0.13;
        let corners = [(pos2(x + k, c.y - h / 2.0 + k), 6), (pos2(x + w - k, c.y), 10), (pos2(x + k, c.y + h / 2.0 - k), 14)];
        let edge = corners.iter().flat_map(|&(at, first)| (first..first + 5).map(move |i| at + Vec2::angled(i as f32 * std::f32::consts::TAU / 12.0) * k));
        p.add(egui::Shape::convex_polygon(edge.collect(), color, Stroke::NONE));
    }
}

fn genre_seed(tag: &str) -> u32 {
    tag.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619))
}

/// How far element `i` is into its entrance, 0 to 1; each one starts a little after the last.
fn rise(ui: &Ui, since: f64, i: usize) -> f32 {
    let t = ui.input(|i| i.time) - since - i as f64 * 0.04;
    let k = (t / 0.35).clamp(0.0, 1.0) as f32;
    if k < 1.0 {
        ui.ctx().request_repaint();
    }
    ease(k)
}

/// The Radio genres in two columns split by a hairline; items cascade in from the top when it opens.
fn genre_menu(ui: &mut Ui, selected: &str, since: f64, accent: Color32) -> Option<&'static str> {
    let (cw, rh, gap) = (156.0, 36.0, 12.0);
    let rows = GENRES.len().div_ceil(2);
    let (r, _) = ui.allocate_exact_size(vec2(cw * 2.0 + gap * 2.0 + 1.0, rows as f32 * rh), Sense::hover());
    let mid = r.center().x;
    let a = rise(ui, since, 0);
    ui.painter().vline(mid, r.top() + 4.0..=r.top() + 4.0 + (r.height() - 8.0) * a, Stroke::new(1.0, HAIR));
    let mut picked = None;
    for (i, &(tag, name)) in GENRES.iter().enumerate() {
        let (col, row) = (i % 2, i / 2);
        let k = rise(ui, since, row + col);
        let x = if col == 0 { r.left() } else { mid + 1.0 + gap };
        let cell = Rect::from_min_size(pos2(x, r.top() + row as f32 * rh), vec2(cw + gap - 4.0, rh - 4.0));
        let resp = ui.interact(cell, ui.id().with(("genre-item", tag)), Sense::click());
        let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
        let press = ui.ctx().animate_bool_with_time(resp.id.with("press"), resp.is_pointer_button_down_on(), 0.08);
        let on = selected == tag;
        let mut p = ui.painter().clone();
        p.multiply_opacity(k);
        let cell = cell.translate(vec2(0.0, 6.0 * (1.0 - k))).shrink(1.5 * press);
        p.rect_filled(cell, 8, white((14.0 * hover + if on { 10.0 } else { 0.0 }) as u8));
        p.text(cell.left_center() + vec2(14.0, 0.0), egui::Align2::LEFT_CENTER, name, FontId::new(14.0, semibold()), if on { accent } else { TEXT });
        if on {
            p.text(cell.right_center() - vec2(12.0, 0.0), egui::Align2::RIGHT_CENTER, icon::CHECK, FontId::proportional(15.0), accent);
        }
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            picked = Some(tag);
        }
    }
    picked
}

/// Each genre's mark on its tile.
fn genre_icon(tag: &str) -> &'static str {
    match tag {
        "afrobeat" => icon::GLOBE_HEMISPHERE_EAST,
        "ambient" => icon::CLOUD,
        "chillout" => icon::COFFEE,
        "classical" => icon::PIANO_KEYS,
        "hiphop" => icon::MICROPHONE_STAGE,
        "house" => icon::DISCO_BALL,
        "jazz" => icon::MUSIC_NOTES,
        "kpop" => icon::HEART,
        "lofi" => icon::CASSETTE_TAPE,
        "metal" => icon::SKULL,
        "reggae" => icon::TREE_PALM,
        "rock" => icon::GUITAR,
        "synthwave" => icon::SUN_HORIZON,
        "techno" => icon::WAVEFORM,
        _ => icon::MUSIC_NOTE,
    }
}

/// A large mark tilted into the bottom-right corner of `r`, cut off by its edge.
fn corner_mark(p: &egui::Painter, r: Rect, glyph: &str, size: f32, tilt: f32, color: Color32) {
    let g = p.layout_no_wrap(glyph.to_owned(), FontId::proportional(size), color);
    let at = r.right_bottom() - vec2(size * 1.02, size * 1.08);
    p.with_clip_rect(r).add(egui::epaint::TextShape::new(at, g, color).with_angle(tilt));
}

/// Genres as tiles, each with its mark: a click searches it.
fn genre_tiles(ui: &mut Ui) -> Option<&'static str> {
    let gap = 12.0;
    let width = ui.available_width() - 12.0;
    let (cols, w) = card_columns(width, 200.0, gap);
    let rows = GENRES.len().div_ceil(cols);
    let h = 96.0;
    let (band, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (h + gap)), Sense::hover());
    let mut picked = None;
    for (i, &(tag, name)) in GENRES.iter().enumerate() {
        let r = Rect::from_min_size(band.min + vec2((i % cols) as f32 * (w + gap), (i / cols) as f32 * (h + gap)), vec2(w, h));
        let resp = ui.interact(r, ui.id().with(("genre", tag)), Sense::click());
        let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
        let p = ui.painter();
        p.rect_filled(r, 12, white((14.0 + 10.0 * hover) as u8));
        text(p, r.min + vec2(16.0, 14.0), name, 17.0, TEXT, w - 32.0, semibold());
        corner_mark(p, r, genre_icon(tag), 56.0 + 4.0 * hover, 0.3 - 0.15 * hover, white((60.0 + 50.0 * hover) as u8));
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            picked = Some(tag);
        }
    }
    picked
}

/// What Search looks through, one at a time: the name rolls up to the next every few seconds.
/// True when the panel is clicked (to put the cursor in the search field); the dots pick one.
fn sources_reel(ui: &mut Ui, width: f32) -> bool {
    const SOURCES: [(&str, &str, &str); 3] = [
        (icon::YOUTUBE_LOGO, "YouTube", "Songs, albums, live sets and mixes"),
        (icon::RADIO, "Stations", "Live radio from around the world"),
        (icon::FOLDER_SIMPLE, "Your files", "The music on this computer"),
    ];
    const HOLD: f64 = 3.6;
    const ROLL: f64 = 0.45;
    let (r, resp) = ui.allocate_exact_size(vec2(width, 160.0), Sense::click());
    let shift_id = ui.id().with("reel-shift");
    let shift: f64 = ui.data(|d| d.get_temp(shift_id)).unwrap_or(0.0);
    let t = ui.input(|i| i.time) + shift;
    let step = (t / HOLD).floor();
    let at = t - step * HOLD;
    let cur = step as usize % SOURCES.len();
    let k = ease((((at - (HOLD - ROLL)) / ROLL).clamp(0.0, 1.0)) as f32);
    if k > 0.0 {
        ui.ctx().request_repaint();
    } else {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(HOLD - ROLL - at));
    }
    let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
    let p = ui.painter();
    p.rect_filled(r, 16, white((10.0 + 6.0 * hover) as u8));
    let clip = p.with_clip_rect(r.shrink(1.0));
    let line = 96.0;
    for (n, (y, a)) in [(cur, (-k * line, 1.0 - k)), ((cur + 1) % SOURCES.len(), ((1.0 - k) * line, k))] {
        if a <= 0.0 {
            continue;
        }
        let (glyph, name, sub) = SOURCES[n];
        let fade = |c: Color32| c.gamma_multiply(a);
        corner_mark(&clip, r.translate(vec2(0.0, y)), glyph, 150.0, 0.25, fade(white(16)));
        let top = pos2(r.left() + 32.0, r.center().y - 36.0 + y);
        clip.text(top, egui::Align2::LEFT_TOP, glyph, FontId::proportional(30.0), fade(TEXT));
        text(&clip, top + vec2(44.0, -2.0), name, 30.0, fade(TEXT), r.width() - 120.0, semibold());
        text(&clip, top + vec2(0.0, 52.0), sub, 15.0, fade(TEXT2), r.width() - 64.0, FontFamily::Proportional);
    }
    for i in 0..SOURCES.len() {
        let c = pos2(r.right() - 32.0 - (SOURCES.len() - 1 - i) as f32 * 16.0, r.bottom() - 32.0);
        let dot = ui.interact(Rect::from_center_size(c, Vec2::splat(16.0)), ui.id().with(("reel-dot", i)), Sense::click());
        let on = if i == cur {
            1.0 - k
        } else if i == (cur + 1) % SOURCES.len() {
            k
        } else {
            0.0
        };
        ui.painter().circle_filled(c, 3.0 + on, white((60.0 + 140.0 * on) as u8));
        if dot.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            // jump so that dot `i` is the one held, at the start of its turn
            let base = (step - cur as f64 + i as f64) * HOLD;
            ui.data_mut(|d| d.insert_temp(shift_id, shift + base - t));
            ui.ctx().request_repaint();
            return false;
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::Text).clicked()
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Shuffle in place from a seed (xorshift): the same seed gives the same order.
/// A different shuffle every time.
fn seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64 | 1)
}

fn shuffle<T>(v: &mut [T], mut seed: u64) {
    for i in (1..v.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        v.swap(i, (seed % (i as u64 + 1)) as usize);
    }
}

/// Our picks: stations for you first, from the genres of the stations you play and the recommender's
/// station shelf, then hand-picked and well-loved stations in an order of your own that changes daily.
/// `cached` reads a saved list: a genre tag, or "" for the most loved.
fn radio_picks(
    played: &[Track],
    suggested: Option<&recommend::Shelf>,
    seed: u64,
    cached: impl Fn(&str) -> Option<Vec<Track>>,
) -> (Vec<Track>, HashMap<String, String>) {
    let mut seen: HashSet<String> = played.iter().map(Track::key).collect();
    let mut why = HashMap::new();
    let mut for_you: Vec<Track> = Vec::new();
    if let Some(shelf) = suggested {
        for t in &shelf.tracks {
            if seen.insert(t.key()) {
                why.insert(t.key(), shelf.subtitle.clone());
                for_you.push(t.clone());
            }
        }
    }
    // the genres your stations are tagged with, most played first
    let mut tags: Vec<(&str, &str, usize)> = GENRES
        .iter()
        .map(|&(tag, name)| (tag, name, played.iter().filter(|t| t.artist.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == tag)).count()))
        .filter(|g| g.2 > 0)
        .collect();
    tags.sort_by_key(|g| std::cmp::Reverse(g.2));
    for (tag, name, _) in tags.into_iter().take(2) {
        let mut list = cached(tag).unwrap_or_default();
        list.truncate(24);
        shuffle(&mut list, seed ^ genre_seed(tag) as u64);
        for t in list.into_iter().filter(|t| seen.insert(t.key())).take(6) {
            why.insert(t.key(), format!("Because you listen to {}", name.to_lowercase()));
            for_you.push(t);
        }
    }
    shuffle(&mut for_you, seed);
    for_you.truncate(10);
    why.retain(|k, _| for_you.iter().any(|t| t.key() == *k));
    let mut pool = sources::curated_radios();
    pool.extend(cached("").unwrap_or_default());
    shuffle(&mut pool, seed.rotate_left(17));
    let mut list = for_you;
    list.extend(pool.into_iter().filter(|t| seen.insert(t.key())));
    // stations of one network share a logo: two of the same picture side by side look like a mistake
    let mut logos = HashSet::new();
    list.retain(|t| t.art.as_ref().is_none_or(|a| logos.insert(a.clone())));
    list.truncate(40);
    (list, why)
}

/// "1 song", "3 songs".
fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn fmt_time(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        ("bricolage", &include_bytes!("../assets/fonts/Bricolage-Regular.ttf")[..]),
        ("bricolage-sb", &include_bytes!("../assets/fonts/Bricolage-SemiBold.ttf")[..]),
        ("instrument", &include_bytes!("../assets/fonts/InstrumentSerif.ttf")[..]),
        ("dmmono", &include_bytes!("../assets/fonts/DMMono.ttf")[..]),
        ("european", &include_bytes!("../assets/fonts/European-Regular.ttf")[..]),
        ("european-sb", &include_bytes!("../assets/fonts/European-SemiBold.ttf")[..]),
        ("arabic", &include_bytes!("../assets/fonts/Arabic-Regular.ttf")[..]),
        ("arabic-sb", &include_bytes!("../assets/fonts/Arabic-SemiBold.ttf")[..]),
        ("hebrew", &include_bytes!("../assets/fonts/Hebrew.ttf")[..]),
        ("thai", &include_bytes!("../assets/fonts/Thai.ttf")[..]),
        ("devanagari", &include_bytes!("../assets/fonts/Devanagari.ttf")[..]),
        // the ones egui's own don't have
        ("emoji", &include_bytes!("../assets/fonts/Emoji.ttf")[..]),
        ("symbols", &include_bytes!("../assets/fonts/Symbols.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), egui::FontData::from_static(bytes).into());
    }
    for (name, bytes, index) in theme::system_fonts() {
        fonts.font_data.insert(name.clone(), egui::FontData { index: *index, ..egui::FontData::from_static(bytes) }.into());
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().push(name.clone());
    }
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().extend(["hebrew", "thai", "devanagari", "emoji", "symbols", "Hack"].map(String::from));
    // Windows always has fonts for these
    #[cfg(not(windows))]
    for (name, bytes) in [
        // version 2 of Noto's: egui doesn't join all the letters of version 3
        ("bengali", &include_bytes!("../assets/fonts/Bengali.ttf")[..]),
        ("gujarati", &include_bytes!("../assets/fonts/Gujarati.ttf")[..]),
        ("gurmukhi", &include_bytes!("../assets/fonts/Gurmukhi.ttf")[..]),
        ("tamil", &include_bytes!("../assets/fonts/Tamil.ttf")[..]),
        ("telugu", &include_bytes!("../assets/fonts/Telugu.ttf")[..]),
        ("kannada", &include_bytes!("../assets/fonts/Kannada.ttf")[..]),
        ("malayalam", &include_bytes!("../assets/fonts/Malayalam.ttf")[..]),
        ("sinhala", &include_bytes!("../assets/fonts/Sinhala.ttf")[..]),
        ("khmer", &include_bytes!("../assets/fonts/Khmer.ttf")[..]),
        ("lao", &include_bytes!("../assets/fonts/Lao.ttf")[..]),
        ("myanmar", &include_bytes!("../assets/fonts/Myanmar.ttf")[..]),
        ("georgian", &include_bytes!("../assets/fonts/Georgian.ttf")[..]),
        ("armenian", &include_bytes!("../assets/fonts/Armenian.ttf")[..]),
        ("ethiopic", &include_bytes!("../assets/fonts/Ethiopic.ttf")[..]),
        ("east-asian", &include_bytes!("../assets/fonts/EastAsian.ttf")[..]),
    ] {
        fonts.font_data.insert(name.into(), egui::FontData::from_static(bytes).into());
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().push(name.into());
    }
    // before egui's own, which is thin and has Greek and Cyrillic too
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let after = |own: &[&str]| [own.iter().map(|s| s.to_string()).collect(), fallback.clone()].concat();
    fonts.families.insert(FontFamily::Proportional, after(&["bricolage", "european", "arabic"]));
    fonts.families.insert(semibold(), after(&["bricolage-sb", "european-sb", "arabic-sb"]));
    fonts.families.insert(serif(), after(&["instrument", "european", "arabic"]));
    fonts.families.get_mut(&FontFamily::Monospace).unwrap().insert(0, "dmmono".into());
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    fonts.font_data.insert("icons".into(), egui::FontData::from_static(include_bytes!("../assets/fonts/Icons.ttf")).into());
    fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(1, "icons".into());
    fonts.font_data.insert("phosphor-fill".into(), egui::FontData::from_static(egui_phosphor::Variant::Fill.font_bytes()).into());
    fonts.families.insert(filled(), vec!["phosphor-fill".into(), "icons".into()]);
    fonts.families.get_mut(&semibold()).unwrap().splice(1..1, ["icons".into(), "phosphor".into()]);
    ctx.set_fonts(fonts);

    ctx.options_mut(|o| {
        o.theme_preference = egui::ThemePreference::Dark;
        // a notch of the wheel moves about as far as in a browser
        o.input_options.line_scroll_speed = 80.0;
    });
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
        // text you can select and an I-beam over every label is what makes a window feel like a web page
        s.interaction.selectable_labels = false;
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
        let gain = s.brightness;
        let r = ui.max_rect();
        let p = ui.painter();
        // before the first song there are no colors to take, and the default ones read as a stranger's
        let background = if self.face().is_none() { Background::Solid } else { s.background };
        match background {
            Background::Solid => {
                p.rect_filled(r, 0, INK);
            }
            Background::BlurredCover => match self.face().and_then(|c| self.art.get(&c).map(|a| a.blur.clone())) {
                Some(tex) => viz::blurred_cover(p, r, &tex, t, gain),
                None => self.aura.paint(p, r, t, gain),
            },
            Background::Aura => self.aura.paint(p, r, t, gain),
        }
        // videos bring their own colors: YouTube mode is plain
        let video = ui.ctx().animate_bool_with_time(egui::Id::new("mode"), self.tube.side == tube::Side::YouTube, 0.25);
        ui.painter().rect_filled(r, 0, INK.gamma_multiply(video));
    }

    fn no_lyrics(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        ui.allocate_rect(area, Sense::hover());
        let h = (area.height() * 0.42).clamp(120.0, 300.0);
        let p = ui.painter();
        let width = area.width() - 16.0;
        let n = (((width + 4.0) / 16.0).floor() as usize).clamp(12, 64);
        self.bars.resize(n, 0.0);
        let playing = self.playing();
        if let Ok(e) = &self.engine
            && playing
        {
            let (samples, rate) = e.scope();
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            for (bar, v) in self.bars.iter_mut().zip(viz::bands(&samples, rate, n)) {
                // up at once, down smoothly, so beats punch and the rest settles
                *bar = if v > *bar { v } else { *bar + (v - *bar) * (1.0 - (-dt / 0.12).exp()) };
            }
        }
        // paused, the bars hold where the music stopped; before anything played, a still hill of them
        let resting = self.bars.iter().all(|v| *v < 0.02);
        let shown: Vec<f32> = if resting { (0..n).map(|i| viz::resting_bar(i, n)).collect() } else { self.bars.clone() };
        let gap = 4.0;
        let bw = (width - gap * (n - 1) as f32) / n as f32;
        let base = area.center().y + 0.35 * h;
        let accent = if playing && !resting { self.aura.accent } else { self.aura.accent.gamma_multiply(0.45) };
        for (i, bar) in shown.iter().enumerate() {
            let x = area.left() + i as f32 * (bw + gap);
            let bh = (h * bar).max(3.0);
            p.rect_filled(Rect::from_min_max(pos2(x, base - bh), pos2(x + bw, base)), 3, accent);
            // the bars mirrored faintly below, as on a glossy shelf
            p.rect_filled(Rect::from_min_max(pos2(x, base + 4.0), pos2(x + bw, base + 4.0 + bh * 0.3)), 3, accent.gamma_multiply(0.16));
        }
        if playing {
            lively(ui.ctx());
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
        library::flush();
        // before the new one looks for a running copy
        single::LEAVING.store(true, std::sync::atomic::Ordering::Relaxed);
        match std::process::Command::new(&self.exe).spawn() {
            Ok(_) => {
                self.quitting = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => {
                single::LEAVING.store(false, std::sync::atomic::Ordering::Relaxed);
                self.update = Update::Failed(format!("Couldn't restart: {e}"));
            }
        }
    }

    fn refresh_home(&mut self) {
        if !self.busy.contains("home") {
            self.home_checked = Instant::now();
            let taste = recommend::taste(&self.lib);
            self.spawn("home", move || Msg::Home(recommend::build(taste)));
        }
    }

    fn home_page(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Home").font(FontId::new(28.0, semibold())).color(TEXT));
        ui.add_space(12.0);
        if let Some(i) = tab_row(ui, &[("Overview", None), ("Made for you", None)], self.home_tab) {
            self.home_tab = i;
            let first = self.seen.insert((std::mem::discriminant(&View::Home), i));
            self.view_since = if first { ui.input(|i| i.time) } else { 0.0 };
        }
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            self.elsewhere_row(ui);
            if self.home_tab == 1 {
                self.made_for_you(ui)
            } else {
                self.stage_page(ui)
            }
            if self.home.shelves.is_empty() && self.busy.contains("home") {
                for _ in 0..2 {
                    ui.add_space(16.0);
                    ghost_heading(ui);
                    ghost_cards(ui, 1, false);
                }
            }
            ui.add_space(24.0);
        });
    }

    /// Songs your stations played while you listened, ready to play or keep from YouTube.
    fn heard_page(&mut self, ui: &mut Ui) {
        let names: HashMap<String, String> =
            self.lib.recent.iter().chain(&self.lib.favorites).filter(|t| t.is_radio()).map(|t| (t.key(), t.title.clone())).collect();
        let mut seen = HashSet::new();
        let songs: Vec<(String, String)> = self.lib.radio_songs.iter().filter(|(_, s)| seen.insert(s.to_lowercase())).cloned().collect();
        self.cover_header(ui, (icon::BROADCAST, white(24)), &[], "From the radio", "Heard on radio", &count(songs.len(), "song"));
        if songs.is_empty() {
            self.empty_state(ui, empty::Ghost::Radio, "Nothing heard", &[empty::Go::Radio]);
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
                self.run_search();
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

    /// Keep media keys, lock screens and desktop widgets in step with what's playing.
    fn mpris_tick(&mut self) {
        if self.mpris.is_none() && self.discord.is_none() {
            return;
        }
        let status = match (&self.engine, self.song()) {
            (Ok(e), Some(_)) if e.active() && !e.paused() => "Playing",
            (_, Some(_)) => "Paused", // a loaded song is resumable, so media keys can start it
            _ => "Stopped",
        };
        if let Some((now, position)) = self.video_now() {
            if let Some(d) = &mut self.discord {
                d.update(None);
            }
            if let Some(m) = &mut self.mpris {
                m.update(now, position);
            }
            return;
        }
        let now = match self.song() {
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
                    Source::Local(_) | Source::Server(_) => None,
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
            d.update(discord::shown(self.lib.settings.discord, self.private, now.status == "Playing").then(|| discord::Song {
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
        let failed = library::save_error();
        if self.save_error != failed {
            if let Some(e) = &failed {
                self.toast(format!("Couldn't save your library: {e}"));
            }
            self.save_error = failed;
        }
        while let Ok(cmd) = self.tray_rx.try_recv() {
            self.tray_cmd(cmd);
        }
        let now = match (&self.face(), &self.radio_now) {
            (Some(t), Some(song)) if t.is_radio() => format!("{song} — {}", t.title),
            (Some(t), _) => format!("{} — {}", t.title, t.artist),
            _ => "Nothing playing".into(),
        };
        let state = (now, self.playing() || self.video_playing());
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
        self.avatar = avatar_texture(&self.ctx, &self.lib.profile.picture);
        self.tube_attach();
        self.view_since = 0.0;
        self.sync_pair = false;
        self.seen = HashSet::from([(std::mem::discriminant(&self.view), 0)]);
        self.page_since = 0.0;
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

    /// Windows 11 draws the line around the window in a color the app picks: follow the top of the background
    /// so the two read as one surface. Windows 10 keeps a plain dark one.
    #[cfg(windows)]
    fn color_title_bar(&mut self, frame: &eframe::Frame) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
        };
        let s = &self.lib.settings;
        let c = match s.background {
            _ if self.tube.side == tube::Side::YouTube => INK,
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
            tray::TrayCmd::Toggle if self.tube.lead => self.toggle_video(),
            tray::TrayCmd::Next if self.tube.lead => self.next_video(),
            tray::TrayCmd::Prev if self.tube.lead => self.seek_video(0.0),
            tray::TrayCmd::SeekTo(t) if self.tube.lead => self.seek_video(t),
            // only YouTube, with no video open
            tray::TrayCmd::Toggle | tray::TrayCmd::Next | tray::TrayCmd::Prev | tray::TrayCmd::SeekTo(_) if !self.lib.settings.music() => {}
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

    fn setup(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::new().fill(MENU).corner_radius(20).inner_margin(28).stroke(Stroke::new(1.0, HAIR));
        egui::Modal::new("setup".into()).frame(frame).show(ctx, |ui| {
            ui.set_width(584.0);
            ui.label(RichText::new("How should Sonavelt feel?").font(FontId::new(28.0, semibold())).color(TEXT));
            ui.label(RichText::new("Pick a background. You can change everything in Settings later").color(TEXT2));
            ui.add_space(16.0);
            let accent = self.aura.accent;
            let settings = &mut self.lib.settings;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for (kind, label) in [(Background::Aura, "Aura"), (Background::BlurredCover, "Blurred cover"), (Background::Solid, "Solid")] {
                    let (r, response) = ui.allocate_exact_size(vec2(186.0, 136.0), Sense::click());
                    if response.clicked() {
                        settings.background = kind;
                    }
                    let selected = settings.background == kind;
                    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, label));
                    let hover = ctx.animate_bool_with_time(response.id, response.hovered() || response.has_focus(), 0.15);
                    let p = ui.painter();
                    let preview = Rect::from_min_size(r.min + vec2(4.0, 4.0), vec2(r.width() - 8.0, 92.0));
                    p.rect_filled(r, 10, white((12.0 + 16.0 * hover) as u8));
                    match kind {
                        Background::Aura => self.aura.paint(p, preview, 0.0, 1.0),
                        Background::BlurredCover => {
                            let tex = ctx.data_mut(|d| d.get_temp::<egui::TextureHandle>(response.id)).unwrap_or_else(|| {
                                let image = egui::ColorImage::from_rgba_unmultiplied([5, 5], &logo::rgba(5));
                                let tex = ctx.load_texture("preview", image, egui::TextureOptions::LINEAR);
                                ctx.data_mut(|d| d.insert_temp(response.id, tex.clone()));
                                tex
                            });
                            viz::blurred_cover(&p.with_clip_rect(preview), preview, &tex, 0.0, 0.9);
                        }
                        Background::Solid => {
                            p.rect_filled(preview, 0, INK);
                        }
                    }
                    let origin = preview.left_top() + vec2(16.0, 16.0);
                    p.image(self.logo.id(), Rect::from_min_size(origin, Vec2::splat(44.0)), Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0)), TEXT);
                    for (width, y, color) in [(80.0, 12.0, TEXT), (52.0, 24.0, TEXT2)] {
                        p.rect_filled(Rect::from_min_size(origin + vec2(56.0, y), vec2(width, 5.0)), 3, color);
                    }
                    for (width, color) in [(preview.width() - 32.0, white(56)), (56.0, accent)] {
                        p.rect_filled(Rect::from_min_size(origin + vec2(0.0, 56.0), vec2(width, 3.0)), 2, color);
                    }
                    let at = r.left_bottom() + vec2(20.0, -20.0);
                    p.circle_stroke(at, 7.0, Stroke::new(1.5, if selected { accent } else { TEXT2 }));
                    if selected {
                        p.circle_filled(at, 4.0, accent);
                        p.rect_stroke(r, 10, Stroke::new(2.0, accent), egui::StrokeKind::Inside);
                    }
                    p.text(at + vec2(16.0, 0.0), egui::Align2::LEFT_CENTER, label, FontId::new(14.0, semibold()), TEXT);
                }
            });
            ui.add_space(12.0);
            row(ui, "Sound profile", "", |ui| {
                segmented(ui, &mut settings.eq, &[(Eq::Off, "Off"), (Eq::Bass, "Bass"), (Eq::Vocal, "Vocal"), (Eq::Bright, "Bright")]);
            });
            row(ui, "Even out loudness", "", |ui| toggle(ui, &mut settings.level));
            row(ui, "Moving background", "", |ui| toggle(ui, &mut settings.motion));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let start = pill(ui, "Start listening", accent, INK).clicked();
                let defaults = ui.button("Use defaults").clicked();
                if start || defaults {
                    if defaults {
                        self.lib.settings = Default::default();
                    }
                    self.lib.setup_pending = false;
                    self.lib.tour_pending = true;
                    // a first day has nothing new to tell
                    self.lib.seen_version = updater::VERSION.into();
                    self.lib.save();
                    self.apply_sound();
                }
            });
        });
    }

    /// Asked once, of everyone: a new install, and one from before there was YouTube.
    fn ask_sides(&mut self, ctx: &egui::Context) {
        use library::Sides;
        let accent = self.aura.accent;
        let mut pick = None;
        egui::Modal::new("sides".into()).frame(lists::window_frame()).show(ctx, |ui| {
            ui.set_width(584.0);
            let title = if self.ask_first { "Which one should open first?" } else { "What do you want to use?" };
            ui.label(RichText::new(title).font(FontId::new(28.0, semibold())).color(TEXT));
            ui.label(RichText::new("You can change this in Settings later").color(TEXT2));
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let both = [(egui_phosphor::fill::MUSIC_NOTES, 34.0, TEXT), (egui_phosphor::fill::YOUTUBE_LOGO, 40.0, VIDEO_RED)];
                let (notes, tube) = (&both[..1], &both[1..]);
                let cards = if self.ask_first {
                    vec![((Sides::Both, false), "Music", notes), ((Sides::Both, true), "YouTube", tube)]
                } else {
                    vec![
                        ((Sides::Both, false), "Music and YouTube", &both[..]),
                        ((Sides::Music, false), "Only music", notes),
                        ((Sides::YouTube, false), "Only YouTube", tube),
                    ]
                };
                let w = (ui.available_width() - 12.0 * (cards.len() - 1) as f32) / cards.len() as f32;
                for (choice, label, marks) in cards {
                    let (r, resp) = ui.allocate_exact_size(vec2(w, 148.0), Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
                    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
                    let p = ui.painter();
                    p.rect_filled(r, 12, white((14.0 + 14.0 * h) as u8));
                    p.rect_stroke(r, 12, Stroke::new(1.5, accent.gamma_multiply(h)), egui::StrokeKind::Inside);
                    let from = r.center().x - (marks.len() - 1) as f32 * 28.0;
                    for (i, (ic, size, color)) in marks.iter().enumerate() {
                        let at = pos2(from + i as f32 * 56.0, r.top() + 62.0);
                        p.text(at, egui::Align2::CENTER_CENTER, ic, FontId::new(*size, filled()), *color);
                    }
                    p.text(pos2(r.center().x, r.bottom() - 32.0), egui::Align2::CENTER_CENTER, label, FontId::new(15.0, semibold()), TEXT);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        pick = Some(choice);
                    }
                }
            });
        });
        if self.ask_first && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.ask_first = false;
        } else if pick.is_some_and(|(sides, _)| sides == Sides::Both) && !self.ask_first {
            self.ask_first = true;
        } else if let Some((sides, youtube)) = pick {
            self.lib.settings.sides = Some(sides);
            self.lib.settings.opens_youtube = youtube;
            if youtube {
                self.set_side(tube::Side::YouTube);
            }
            // the tour is of the music side
            self.lib.tour_pending &= sides != Sides::YouTube;
            self.lib.save();
            self.wake_music();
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
                ui.label(RichText::new("Sonavelt needs a few free programs, about 200 MB").color(TEXT2));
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
                        empty::scene(ui, empty::Ghost::Look, "No songs found", 176.0, self.aura.accent, self.lib.settings.motion);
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
        let before = self.lib.settings.clone();
        let accent = self.aura.accent;
        let narrow = ui.available_width() < 720.0;
        let categories: Vec<_> =
            CATEGORIES.into_iter().filter(|c| (c.0 != Category::Music || before.music()) && (c.0 != Category::YouTube || before.youtube())).collect();
        // categories and panels as one block in the middle of the page, so a wide window has no empty side
        let side = ((ui.available_width() - 1120.0) / 2.0).max(0.0).round();
        let area = ui.available_rect_before_wrap().shrink2(vec2(side, 0.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            self.header(ui, "Settings", "");
            if narrow {
                let (_, icon, name) = *categories.iter().find(|c| c.0 == self.category).unwrap_or(&categories[0]);
                egui::ComboBox::from_id_salt("category").selected_text(format!("{icon}  {name}")).width(224.0).show_ui(ui, |ui| {
                    for &(category, icon, name) in &categories {
                        ui.selectable_value(&mut self.category, category, format!("{icon}  {name}"));
                    }
                });
                ui.add_space(16.0);
            }
            ui.horizontal_top(|ui| {
                if !narrow {
                    // the categories down the side, as in a desktop app's preferences
                    ui.allocate_ui_with_layout(vec2(208.0, ui.available_height()), egui::Layout::top_down(Align::Min), |ui| {
                        ui.set_width(208.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for &(category, icon, name) in &categories {
                            if nav_item(ui, icon, name, None, self.category == category, None, accent) {
                                self.category = category;
                            }
                        }
                    });
                    ui.add_space(32.0);
                }
                ui.vertical(|ui| {
                    egui::ScrollArea::vertical().id_salt(self.category).auto_shrink(false).show(ui, |ui| {
                        match self.category {
                            Category::Profile => self.profile_settings(ui, accent),
                            Category::Appearance => {
                                let s = &mut self.lib.settings;
                                group(ui, "Background", |ui| {
                                    row(ui, "Style", "", |ui| {
                                        segmented(
                                            ui,
                                            &mut s.background,
                                            &[(Background::Aura, "Aura"), (Background::BlurredCover, "Blurred cover"), (Background::Solid, "Solid")],
                                        );
                                    });
                                    row(ui, "Colors", "", |ui| {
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
                                    row(ui, "Brightness", "", |ui| {
                                        if let (_, Some(v)) = slider(ui, 220.0, (s.brightness - 0.2) / 0.8, true, accent) {
                                            s.brightness = 0.2 + v * 0.8;
                                        }
                                    });
                                    row(ui, "Movement", "", |ui| toggle(ui, &mut s.motion));
                                });
                                group(ui, "Interface", |ui| {
                                    row(ui, "Search animations", "", |ui| toggle(ui, &mut s.search_motion));
                                    row(ui, "Interface size", "", |ui| {
                                        segmented(ui, &mut s.ui_scale, &[(0.9, "90%"), (1.0, "100%"), (1.1, "110%"), (1.25, "125%")]);
                                    });
                                });
                            }
                            Category::Music => {
                                let s = &mut self.lib.settings;
                                let mut open_eq = false;
                                group(ui, "Sound", |ui| {
                                    row(ui, "Even out loudness", "", |ui| toggle(ui, &mut s.level));
                                    row(ui, "Crossfade", "", |ui| {
                                        segmented(ui, &mut s.crossfade, &[(0.0, "Off"), (3.0, "3 s"), (6.0, "6 s"), (10.0, "10 s")]);
                                    });
                                    row(ui, "Equalizer", &s.eq_said(), |ui| open_eq = ui.button("Open").clicked());
                                });
                                if open_eq {
                                    self.open_equalizer();
                                }
                                group(ui, "Listening", |ui| {
                                    let s = &mut self.lib.settings;
                                    row(ui, "Keep playing", "Similar songs follow the queue", |ui| toggle(ui, &mut s.keep_playing));
                                    row(ui, "Skip non-music parts", "Intros and outros of music videos, from SponsorBlock", |ui| {
                                        toggle(ui, &mut s.skip_offtopic)
                                    });
                                    row(ui, "Private session", "Nothing is remembered until Sonavelt closes", |ui| toggle(ui, &mut self.private));
                                    self.listens_row(ui);
                                });
                                group(ui, "Recommendations", |ui| {
                                    let s = &mut self.lib.settings;
                                    row(ui, "New playlist suggestions", "", |ui| {
                                        segmented(ui, &mut s.suggest_every, &[(0.0, "Off"), (5.0, "5 min"), (15.0, "15 min"), (30.0, "30 min")]);
                                    });
                                    self.hidden_row(ui);
                                    let mut genres_changed = false;
                                    row(ui, "Blocked genres", "", |ui| {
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
                                });
                            }
                            Category::YouTube => self.video_settings(ui),
                            Category::General => {
                                group(ui, "Music and YouTube", |ui| {
                                    use library::Sides;
                                    let s = &mut self.lib.settings;
                                    let mut sides = s.sides.unwrap_or_default();
                                    row(ui, "Use", "", |ui| {
                                        segmented(ui, &mut sides, &[(Sides::Both, "Both"), (Sides::Music, "Only music"), (Sides::YouTube, "Only YouTube")]);
                                    });
                                    let back = !s.music() && sides != Sides::YouTube;
                                    s.sides = Some(sides);
                                    if sides == Sides::Both {
                                        row(ui, "Start with", "", |ui| {
                                            segmented(ui, &mut s.opens_youtube, &[(false, "Music"), (true, "YouTube")]);
                                        });
                                    }
                                    if back {
                                        self.wake_music();
                                    }
                                });
                                let music = self.lib.settings.music();
                                group(ui, "Files", |ui| {
                                    let mut rescan = false;
                                    let mut folder = |ui: &mut Ui| {
                                        ui.horizontal(|ui| {
                                            let r = ui.add(input(
                                                &mut self.lib.music_dir,
                                                &format!("{}  Folder", icon::FOLDER_SIMPLE),
                                                ui.available_width().min(260.0),
                                                14.0,
                                            ));
                                            rescan = ui.button("Rescan").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                                        });
                                    };
                                    if music {
                                        row(ui, "Music folder", "", &mut folder);
                                        self.server_row(ui);
                                        row(ui, "Find missing covers", "By artist and album, from Deezer", |ui| toggle(ui, &mut self.lib.settings.find_covers));
                                    }
                                    if rescan {
                                        self.lib.save();
                                        self.scan();
                                        self.toast("Rescanning your music folder");
                                    }

                                    if self.cache_size.is_none() && !self.busy.contains("cache") {
                                        self.spawn("cache", || Msg::Cache(Ok(sources::playback_cache_size())));
                                    }
                                    let size = self.cache_size.unwrap_or(0);
                                    row(ui, "Old playback cache", &format!("{:.1} MB", size as f64 / 1e6), |ui| {
                                        if ui.add_enabled(size > 0 && !self.busy.contains("cache"), egui::Button::new("Clear")).clicked() {
                                            self.spawn("cache", || Msg::Cache(sources::clear_playback_cache()));
                                        }
                                    });
                                });
                                group(ui, if music { "Playlists and backup" } else { "Backup" }, |ui| {
                                    if music {
                                        row(ui, "Import playlist", "M3U or Spotify CSV", |ui| {
                                            if ui.button("Import file").clicked() {
                                                self.import_modal = Some((String::new(), true));
                                            }
                                        });
                                    }
                                    row(ui, "Backup", "", |ui| {
                                        ui.horizontal(|ui| {
                                            if ui.button("Back up library").clicked() {
                                                let dir = dirs::audio_dir().or_else(dirs::home_dir).unwrap_or_default();
                                                let path = (1..)
                                                    .map(|n| {
                                                        dir.join(if n == 1 { "sonavelt-backup.json".to_owned() } else { format!("sonavelt-backup-{n}.json") })
                                                    })
                                                    .find(|p| !p.exists())
                                                    .unwrap();
                                                match self.lib.backup_to(&path) {
                                                    Ok(()) => self.toast(format!("Backup saved to {}", path.display())),
                                                    Err(e) => self.toast(format!("Couldn't back up: {e}")),
                                                }
                                            }
                                            if ui.button("Restore").clicked() {
                                                self.restore_modal = Some((String::new(), true));
                                            }
                                        });
                                    });
                                    if music {
                                        row(ui, "Reset music library", "", |ui| {
                                            if ui.button("Reset").clicked() {
                                                self.reset_modal = true;
                                            }
                                        });
                                    }
                                });

                                let tray = self.tray.is_some();
                                let s = &mut self.lib.settings;
                                let desc = if tray { "" } else { "No tray found, so closing quits" };
                                group(ui, "Desktop", |ui| {
                                    if !cfg!(target_os = "macos") {
                                        row(ui, "Close to tray", desc, |ui| toggle(ui, &mut s.close_to_tray));
                                    }
                                    row(ui, "Show on Discord", "", |ui| toggle(ui, &mut s.discord));
                                });
                                group(ui, "About", |ui| {
                                    let mut tour = false;
                                    if self.lib.settings.music() {
                                        row(ui, "Tour", "", |ui| tour = ui.button("Show the tour").clicked());
                                    }
                                    if tour {
                                        self.start_tour();
                                    }
                                    let mut action = None;
                                    let desc = match &self.update {
                                        Update::Idle => format!("You're on {}", updater::VERSION),
                                        Update::Checking => "Checking for a new version".into(),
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
                                });
                            }
                            Category::Shortcuts => group(ui, "", |ui| {
                                ui.add_space(12.0);
                                let is_default = self.lib.settings.shortcuts.is_default();
                                let avail = ui.available_width();
                                let cols = if avail >= 760.0 { 2 } else { 1 };
                                let gap = 36.0;
                                let total_w = if cols == 2 { avail.min(860.0) } else { avail };
                                let col_w = if cols == 2 { (total_w - gap) / 2.0 } else { total_w };
                                ui.allocate_ui_with_layout(vec2(total_w, 28.0), egui::Layout::left_to_right(Align::Center), |ui| {
                                    ui.set_min_width(total_w);
                                    ui.label(RichText::new("Click a shortcut, then press a new key").size(13.0).color(TEXT2));
                                    if !is_default {
                                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                            if ui.button("Reset all").clicked() {
                                                self.lib.settings.shortcuts = library::Shortcuts::default();
                                                self.recording_shortcut = None;
                                                self.shortcut_note = None;
                                            }
                                        });
                                    }
                                });
                                if let Some(note) = &self.shortcut_note {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(note).size(12.0).color(accent));
                                }
                                ui.add_space(12.0);
                                let mut changed = false;
                                let mut draw_row = |ui: &mut Ui, app: &mut Self, action: Action| {
                                    let recording = app.recording_shortcut == Some(action);
                                    let current = app.lib.settings.shortcuts.get(action).cloned();
                                    let is_action_default = current.as_ref() == Some(&action.default_binding());
                                    let label = if recording {
                                        "Press a key".to_owned()
                                    } else {
                                        current.as_ref().map(Binding::label).unwrap_or_else(|| "Not set".into())
                                    };
                                    let label_color = if recording {
                                        accent
                                    } else if current.is_some() {
                                        TEXT
                                    } else {
                                        MUTED
                                    };
                                    let (row_rect, _) = ui.allocate_exact_size(vec2(col_w, 40.0), Sense::hover());
                                    let hovered = ui.rect_contains_pointer(row_rect);
                                    ui.painter().hline(row_rect.x_range(), row_rect.bottom(), Stroke::new(1.0, white(10)));
                                    ui.scope_builder(egui::UiBuilder::new().max_rect(row_rect), |ui| {
                                        ui.horizontal_centered(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            // the wide padding of page buttons would push the keys over the line below
                                            ui.spacing_mut().button_padding = vec2(8.0, 4.0);
                                            ui.spacing_mut().interact_size.y = 26.0;
                                            let label_w = (col_w - 186.0).max(120.0);
                                            ui.allocate_ui_with_layout(vec2(label_w, 28.0), egui::Layout::left_to_right(Align::Center), |ui| {
                                                ui.set_min_width(label_w);
                                                ui.add(egui::Label::new(RichText::new(action.label()).color(TEXT2)).truncate());
                                            });
                                            let fill = if recording { accent.gamma_multiply(0.16) } else { white(14) };
                                            let stroke = if recording { Stroke::new(1.0, accent) } else { Stroke::new(1.0, HAIR) };
                                            let btn = egui::Button::new(RichText::new(label).font(FontId::monospace(12.0)).color(label_color))
                                                .fill(fill)
                                                .stroke(stroke)
                                                .corner_radius(CornerRadius::same(6));
                                            if ui.add_sized([116.0, 26.0], btn).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                                app.recording_shortcut = if recording { None } else { Some(action) };
                                                app.shortcut_note = None;
                                            }
                                            if current.is_some() {
                                                let tint = if hovered { TEXT2 } else { white(55) };
                                                if icon_btn(ui, icon::X, Some(tint), 26.0).on_hover_text("Remove shortcut").clicked() {
                                                    app.lib.settings.shortcuts.set(action, None);
                                                    app.recording_shortcut = None;
                                                    app.shortcut_note = None;
                                                    changed = true;
                                                }
                                            } else {
                                                ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                                            }
                                            if !is_action_default {
                                                if icon_btn(ui, icon::ARROW_COUNTER_CLOCKWISE, None, 26.0).on_hover_text("Reset to default").clicked() {
                                                    app.shortcut_note = app
                                                        .lib
                                                        .settings
                                                        .shortcuts
                                                        .reset(action)
                                                        .map(|other| format!("{} moved from {}", action.default_binding().label(), other.label()));
                                                    app.recording_shortcut = None;
                                                    changed = true;
                                                }
                                            } else {
                                                ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                                            }
                                        });
                                    });
                                };
                                let draw_esc = |ui: &mut Ui| {
                                    let (row_rect, _) = ui.allocate_exact_size(vec2(col_w, 40.0), Sense::hover());
                                    ui.painter().hline(row_rect.x_range(), row_rect.bottom(), Stroke::new(1.0, white(10)));
                                    ui.scope_builder(egui::UiBuilder::new().max_rect(row_rect), |ui| {
                                        ui.horizontal_centered(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let label_w = (col_w - 186.0).max(120.0);
                                            ui.allocate_ui_with_layout(vec2(label_w, 28.0), egui::Layout::left_to_right(Align::Center), |ui| {
                                                ui.set_min_width(label_w);
                                                ui.add(egui::Label::new(RichText::new("Close menu or cancel").color(TEXT2)).truncate());
                                            });
                                            ui.allocate_ui_with_layout(
                                                vec2(116.0, 26.0),
                                                egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
                                                |ui| {
                                                    ui.set_min_width(116.0);
                                                    ui.label(RichText::new("Esc").font(FontId::monospace(12.0)).color(MUTED));
                                                },
                                            );
                                        });
                                    });
                                };
                                // Pair into two columns on wide screens so every shortcut fits without scrolling.
                                let rows = Action::ALL.len() + 1;
                                let per_col = rows.div_ceil(cols);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                for r in 0..per_col {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = gap;
                                        for c in 0..cols {
                                            let idx = c * per_col + r;
                                            if let Some(&action) = Action::ALL.get(idx) {
                                                draw_row(ui, self, action);
                                            } else if idx == Action::ALL.len() {
                                                draw_esc(ui);
                                            }
                                        }
                                    });
                                }
                                if changed {
                                    self.lib.save();
                                }
                                ui.add_space(12.0);
                            }),
                        }
                        ui.add_space(16.0 + self.under_mini());
                    });
                });
            });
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

impl App {
    /// Settings > Profile and sync: your picture and name, then the same profile and library on your other devices.
    /// What you've hidden from the picks and the videos, and a way to have it all back.
    fn hidden_row(&mut self, ui: &mut Ui) {
        let fb = &self.lib.feedback;
        let videos = format!("{} and {}", count(fb.hidden_videos.len(), "video"), count(fb.hidden_channels.len(), "channel"));
        let desc = if self.lib.settings.music() {
            let songs = format!(
                "{} and {} hidden from Home, {} un-hearted",
                count(fb.hidden.len(), "song"),
                count(fb.hidden_artists.len(), "artist"),
                count(fb.unliked.len(), "song")
            );
            if fb.hidden_videos.is_empty() && fb.hidden_channels.is_empty() { songs } else { format!("{songs}. On YouTube, {videos}") }
        } else {
            videos
        };
        let mut reset = false;
        row(ui, "What you've hidden", &desc, |ui| {
            reset = ui.button("Reset").clicked();
        });
        if reset {
            // keep blocked genres: that's a setting, not something the picks learned
            let genres = std::mem::take(&mut self.lib.feedback.hidden_genres);
            self.lib.feedback = library::Feedback { hidden_genres: genres, ..Default::default() };
            self.lib.save();
            if self.lib.settings.music() {
                self.refresh_home();
            }
            self.toast("Recommendations reset");
        }
    }

    fn profile_settings(&mut self, ui: &mut Ui, accent: Color32) {
        let (mut choose, mut remove, mut named) = (false, false, false);
        let choosing = self.busy.contains("avatar");
        group(ui, "", |ui| {
            // the picture and name lead the page; on a narrow one the buttons go under them
            let stacked = ui.available_width() < 600.0;
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if stacked { 152.0 } else { 104.0 }), Sense::hover());
            let top = Rect::from_min_size(r.min + vec2(0.0, 16.0), vec2(r.width(), 72.0));
            paint_avatar(ui, self.avatar.as_ref(), top.left_center() + vec2(36.0, 0.0), 36.0, accent);
            let field = Rect::from_min_size(top.min + vec2(92.0, 16.0), vec2((r.width() - 92.0).min(260.0), 40.0));
            named = ui.put(field, input(&mut self.lib.profile.name, "Your name", field.width(), 16.0).char_limit(40)).lost_focus();
            let (buttons, layout) = if stacked {
                (Rect::from_min_size(top.left_bottom() + vec2(0.0, 12.0), vec2(r.width(), 36.0)), egui::Layout::left_to_right(Align::Center))
            } else {
                (top.with_min_x(field.right() + 16.0), egui::Layout::right_to_left(Align::Center))
            };
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(buttons).layout(layout));
            choose = ui.add_enabled(!choosing, egui::Button::new(if choosing { "Choosing…" } else { "Choose picture" })).clicked();
            if self.avatar.is_some() {
                remove = ui.button("Remove").clicked();
            }
        });
        if choose {
            self.spawn("avatar", || Msg::Avatar(picker::image().map(|p| profile_picture(&p))));
        }
        if remove {
            self.lib.profile.picture.clear();
            self.avatar = None;
        }
        if remove || named {
            self.lib.save();
        }
        group(ui, "Sync", |ui| self.sync_settings(ui, accent));
    }

    /// Where the link from another device goes. Joining while sync is on swaps this device's key for that one.
    fn sync_join_row(&mut self, ui: &mut Ui, title: &str, desc: &str) {
        // a sync still on its way back belongs to the key before, so a new key waits for it
        let settling = self.busy.contains("sync");
        let mut join = false;
        row(ui, title, desc, |ui| {
            ui.horizontal(|ui| {
                let hint = format!("{}  Paste the sync link here", icon::LINK);
                let r = ui.add(input(&mut self.sync_join, &hint, ui.available_width().min(260.0), 14.0).password(true));
                let ready = !settling && !self.sync_join.trim().is_empty();
                join = ui.add_enabled(ready, egui::Button::new("Join")).clicked() || (ready && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
            });
            if let Some(note) = &self.sync_join_note {
                ui.add_space(4.0);
                ui.label(RichText::new(note).size(13.0).color(TEXT2));
            }
        });
        if !join {
            return;
        }
        let begun = match sync::parse_pair(&self.sync_join) {
            Ok((nsec, relays)) => match sync::join_action(self.sync.as_ref().map(|st| st.nsec.as_str()), &nsec) {
                sync::Join::Same => Err("This device already syncs with that link".into()),
                // switching groups is a choice to confirm, not a click on Join
                sync::Join::Replace => {
                    self.sync_replace = Some((nsec, relays));
                    return;
                }
                sync::Join::New => self.sync_begin(nsec, relays),
            },
            Err(e) => Err(e),
        };
        match begun {
            Ok(()) => {
                self.sync_join.clear();
                self.sync_join_note = None;
                self.sync_pair = false;
                self.toast("Joined your other device");
            }
            Err(e) => self.sync_join_note = Some(e),
        }
    }

    /// Turn sync on or join; once on, how it's going, pairing another device, the relays, turning it off.
    fn sync_settings(&mut self, ui: &mut Ui, accent: Color32) {
        const ABOUT: &str = "The same library on all your devices. Encrypted, no account";
        let settling = self.busy.contains("sync");
        let Some(st) = &self.sync else {
            let mut on = false;
            row(ui, "Sync your devices", ABOUT, |ui| {
                if settling {
                    ui.spinner();
                } else {
                    on = pill(ui, "Turn on sync", accent, INK).clicked();
                }
            });
            self.sync_join_row(ui, "Already syncing another device?", "Paste the link from Add a device there");
            if on {
                let relays = relay::DEFAULT_RELAYS.iter().map(|r| r.to_string()).collect();
                if let Err(e) = self.sync_begin(relay::Identity::generate().nsec(), relays) {
                    self.toast(e);
                }
            }
            return;
        };
        let line = sync_line(&self.sync_status, st, self.sync_confirm.is_some(), unix_now());
        let uri = self.sync_pair.then(|| st.pair_uri());
        let saved = st.relays.join("\n");
        let running = self.sync_status.running;
        let (mut now, mut off, mut pair, mut copied, mut edit, mut save, mut cancel) = (false, false, None, false, false, false, false);
        row(ui, "Sync is on", &line, |ui| {
            ui.horizontal(|ui| {
                if running {
                    ui.add_sized([36.0, 36.0], egui::Spinner::new().size(18.0));
                } else {
                    now = icon_btn(ui, icon::ARROWS_CLOCKWISE, None, 36.0).on_hover_text("Sync now").clicked();
                }
                off = ui.button("Turn off").clicked();
            });
        });
        let desc = match uri {
            Some(_) => "On your phone, tap your picture, then Scan code. Keep it private: anyone with it can read your library",
            None => "",
        };
        row(ui, "Add a device", desc, |ui| match &uri {
            Some(uri) => {
                qr(ui, uri, 200.0);
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Copy link").clicked() {
                        ui.ctx().copy_text(uri.clone());
                        copied = true;
                    }
                    if ui.button("Hide").clicked() {
                        pair = Some(false);
                    }
                });
            }
            None => {
                if pill(ui, "Add a device", accent, INK).clicked() {
                    pair = Some(true);
                }
            }
        });
        self.sync_join_row(ui, "Join another device instead", "Your songs here are added to its library");
        let desc = match &self.sync_relays {
            Some(_) => "Nostr servers, one address per line".to_owned(),
            None => saved.replace("wss://", "").replace('\n', ", "),
        };
        row(ui, "Relays", &desc, |ui| {
            let Some(text) = &mut self.sync_relays else {
                edit = ui.button("Edit").clicked();
                return;
            };
            ui.add(egui::TextEdit::multiline(text).font(FontId::monospace(12.0)).desired_rows(3).desired_width(300.0).margin(Margin::symmetric(12, 8)));
            ui.horizontal(|ui| {
                save = ui.button("Save").clicked();
                cancel = ui.button("Cancel").clicked();
            });
            if let Some(note) = &self.sync_relays_note {
                ui.label(RichText::new(note).size(13.0).color(TEXT2));
            }
        });
        if edit {
            self.sync_relays = Some(saved);
        }
        if cancel {
            self.sync_relays = None;
            self.sync_relays_note = None;
        }
        if now {
            self.sync_due = Instant::now();
            self.sync_asked = true;
        }
        if let Some(show) = pair {
            self.sync_pair = show;
        }
        if copied {
            self.toast("Sync link copied");
        }
        if save {
            self.sync_save_relays();
        }
        if off && self.sync_stop() {
            self.toast("Sync is off");
        }
    }

    fn sync_save_relays(&mut self) {
        let relays = sync::relay_lines(self.sync_relays.as_deref().unwrap_or_default());
        let Some(st) = self.sync.as_mut() else { return };
        if relays.is_empty() {
            self.sync_relays_note = Some("Add at least one address that starts with wss://".into());
            return;
        }
        let old = std::mem::replace(&mut st.relays, relays);
        if let Err(e) = st.save() {
            st.relays = old;
            self.sync_relays_note = Some(format!("Couldn't save the relays: {e}"));
            return;
        }
        // the editor closes on what was kept: lines that weren't wss:// addresses, and any past 8, are gone
        self.sync_relays = None;
        self.sync_relays_note = None;
        self.sync_status.relays = st.relays.len();
        self.sync_due = Instant::now();
    }
}

/// The line under Sync is on in Settings > Profile and sync.
fn sync_line(status: &SyncStatus, st: &sync::SyncState, asking: bool, now: u64) -> String {
    if asking {
        return "Waiting for your answer".into();
    }
    if status.running {
        return "Syncing…".into();
    }
    if st.unsupported {
        return "Update Sonavelt to keep syncing".into();
    }
    if let Some(e) = &status.error {
        return e.clone();
    }
    let mut line = match now.saturating_sub(st.last_sync) {
        _ if st.last_sync == 0 => "Not synced yet".to_string(),
        0..60 => "Synced just now".to_string(),
        s @ 60..3600 => format!("Synced {} min ago", s / 60),
        s @ 3600..86400 => format!("Synced {} h ago", s / 3600),
        s if s < 2 * 86400 => "Synced yesterday".to_string(),
        s => format!("Synced {} days ago", s / 86400),
    };
    if status.answered > 0 && status.answered < status.relays {
        line += &format!(" · {} of {} relays not answering", status.relays - status.answered, status.relays);
    }
    line
}

/// A QR code of `text`, dark modules on a light tile, about `size` points square with a 4-module quiet zone.
fn qr(ui: &mut Ui, text: &str, size: f32) {
    let Ok(code) = qrcode::QrCode::new(text) else { return };
    let n = code.width();
    // whole pixels per module, so no module blurs into the next
    let ppp = ui.ctx().pixels_per_point();
    let m = ((size * ppp) / (n + 8) as f32).floor().max(2.0) / ppp;
    let (r, _) = ui.allocate_exact_size(Vec2::splat(m * (n + 8) as f32), Sense::hover());
    let min = pos2((r.min.x * ppp).round() / ppp, (r.min.y * ppp).round() / ppp);
    let p = ui.painter();
    // standard polarity: many phone scanners can't read a light-on-dark code
    p.rect_filled(Rect::from_min_size(min, r.size()), 8, TEXT);
    let colors = code.to_colors();
    for (y, line) in colors.chunks(n).enumerate() {
        // one rect per run of dark modules, so no seams show between them
        let mut x = 0;
        while x < n {
            if line[x] != qrcode::Color::Dark {
                x += 1;
                continue;
            }
            let start = x;
            while x < n && line[x] == qrcode::Color::Dark {
                x += 1;
            }
            let at = min + vec2((start + 4) as f32 * m, (y + 4) as f32 * m);
            p.rect_filled(Rect::from_min_size(at, vec2((x - start) as f32 * m, m)), 0, INK);
        }
    }
}

/// A panel of settings lines, under its name when it has one.
fn group(ui: &mut Ui, name: &str, lines: impl FnOnce(&mut Ui)) {
    if !name.is_empty() {
        ui.label(RichText::new(name).font(FontId::new(15.0, semibold())).color(TEXT));
        ui.add_space(8.0);
    }
    egui::Frame::new().fill(white(10)).corner_radius(14).stroke(Stroke::new(1.0, HAIR)).inner_margin(Margin::symmetric(20, 0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        lines(ui);
    });
    ui.add_space(24.0);
}

/// One settings line: title and description on the left, the control at the right edge.
fn row(ui: &mut Ui, title: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    let first = ui.min_rect().height() <= 1.0;
    let full = ui.available_width();
    let title_font = FontId::proportional(15.0);
    if full < 540.0 {
        if !first {
            ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, HAIR));
        }
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(title).font(title_font).color(TEXT));
            if !desc.is_empty() {
                ui.label(RichText::new(desc).size(13.0).color(TEXT2));
            }
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            control(ui);
        });
        ui.add_space(16.0);
        return;
    }
    // the control's own size, from the frame before, says where it starts to end at the right edge
    let id = ui.id().with(("row", title));
    let max_w = (full * 0.7).min(full - 232.0).round();
    let last = ui.data(|d| d.get_temp::<Vec2>(id));
    let size = last.unwrap_or(vec2(max_w, 36.0));
    let label_w = (full - size.x - 32.0).clamp(120.0, 480.0);
    let head = ui.painter().layout_no_wrap(title.to_owned(), title_font, TEXT);
    let body = ui.painter().layout(desc.to_owned(), FontId::proportional(13.0), TEXT2, label_w);
    let label_h = head.size().y + if desc.is_empty() { 0.0 } else { 2.0 + body.size().y };
    let height = (label_h.max(size.y) + 28.0).round();
    let (r, resp) = ui.allocate_exact_size(vec2(full, height), Sense::hover());
    // painted below, so a screen reader is told here
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, if desc.is_empty() { title.to_owned() } else { format!("{title}. {desc}") }));
    if !first {
        ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, HAIR));
    }
    // beside something tall, like the code to scan, the words stay at the top
    let top = if size.y > 80.0 { r.top() + 16.0 } else { (r.center().y - label_h / 2.0).round() };
    let below = head.size().y + 2.0;
    ui.painter().galley(pos2(r.left(), top), head, TEXT);
    ui.painter().galley(pos2(r.left(), top + below), body, TEXT2);
    let at = pos2((r.right() - size.x).round(), (r.center().y - size.y / 2.0).round());
    let mut side = ui.new_child(egui::UiBuilder::new().id_salt(title).max_rect(Rect::from_min_size(at, vec2(max_w, size.y))));
    side.spacing_mut().item_spacing.y = 8.0;
    control(&mut side);
    let used = side.min_rect().size();
    if last.is_none_or(|l| (l - used).abs().max_elem() > 0.5) {
        ui.data_mut(|d| d.insert_temp(id, used));
        ui.ctx().request_discard("a settings control changed size");
    }
}

fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str)]) {
    let font = FontId::proportional(14.0);
    let widths: Vec<f32> = options.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x + 28.0).collect();
    let id = ui.next_auto_id();
    let (r, _) = ui.allocate_exact_size(vec2(widths.iter().sum::<f32>() + 8.0, 40.0), Sense::hover());
    ui.painter().rect_filled(r, 10, white(18));
    let mut x = r.left() + 4.0;
    for ((v, label), w) in options.iter().zip(widths) {
        let cell = Rect::from_min_size(pos2(x, r.top() + 4.0), vec2(w, 32.0));
        let resp = ui.interact(cell, id.with(label), Sense::click());
        let selected = *v == *value;
        let sel = ui.ctx().animate_bool_with_time(resp.id, selected, 0.18);
        let p = ui.painter();
        if sel > 0.0 {
            p.rect_filled(cell, 6, TEXT.gamma_multiply(sel));
        } else if resp.hovered() || resp.has_focus() {
            p.rect_filled(cell, 6, white(14));
        }
        if resp.has_focus() {
            p.rect_stroke(cell, 6, Stroke::new(2.0, TEXT), egui::StrokeKind::Inside);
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
    let w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), TEXT).size().x + 44.0;
    let (r, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let p = ui.painter();
    p.rect_filled(r, 8, white((18.0 + 12.0 * h) as u8));
    if selected {
        p.rect_stroke(r, 8, Stroke::new(1.5, TEXT), egui::StrokeKind::Inside);
    }
    if resp.has_focus() {
        p.rect_stroke(r, 8, Stroke::new(2.0, TEXT2), egui::StrokeKind::Inside);
    }
    p.circle_filled(r.left_center() + vec2(18.0, 0.0), 6.0, dot);
    p.text(r.left_center() + vec2(30.0, 0.0), egui::Align2::LEFT_CENTER, label, font, if selected { TEXT } else { TEXT2 });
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
    if resp.has_focus() {
        p.rect_stroke(r, 14, Stroke::new(2.0, TEXT2), egui::StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_to_the_screens_pace_without_piling_up() {
        let last = Instant::now();
        let after = |ms| last + Duration::from_millis(ms);
        assert_eq!(frame_due(last, after(1), 50.0), after(20), "early: not before the screen takes one");
        assert_eq!(frame_due(last, after(500), 50.0), after(500), "late: right away, without making up for those missed");
    }

    #[test]
    fn a_list_plays_in_any_order_but_not_as_part_of_another() {
        let songs = |r: std::ops::Range<u32>| -> Vec<Track> {
            let song =
                |i: u32| Track { title: String::new(), artist: String::new(), source: Source::YouTube(i.to_string()), duration: None, art: None, album: None };
            r.map(song).collect()
        };
        let (all, album) = (songs(0..20), songs(3..9));
        let mut mixed = all.clone();
        mixed.reverse();
        assert!(same_songs(&all, mixed.iter()));
        // a song was added to it, another left it
        assert!(same_songs(&songs(1..21), mixed.iter()));
        assert!(!same_songs(&album, all.iter()) && !same_songs(&all, album.iter()));
        assert!(!same_songs(&[], all.iter()));
    }

    #[test]
    fn grid_prefetch_needs_a_scroll_and_two_or_fewer_rows_left() {
        assert!(!near_grid_end(&(0..3), 3));
        assert!(!near_grid_end(&(5..9), 12));
        assert!(near_grid_end(&(6..10), 12));
        assert!(near_grid_end(&(8..12), 12));
        assert!(!near_grid_end(&(8..12), 30));
    }

    /// Windows has fonts of its own for most of these.
    #[cfg(not(windows))]
    #[test]
    fn titles_in_other_scripts_have_letters() {
        let ctx = egui::Context::default();
        style(&ctx);
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        for title in [
            "আমার সোনার বাংলা",
            "ગુજરાતી ગીત",
            "ਪੰਜਾਬੀ ਗੀਤ",
            "தமிழ் பாடல்",
            "తెలుగు పాట",
            "ಕನ್ನಡ ಹಾಡು",
            "മലയാളം പാട്ട്",
            "සිංහල ගීත",
            "ចម្រៀងខ្មែរ",
            "ເພງລາວ",
            "မြန်မာသီချင်း",
            "ქართული სიმღერა",
            "Հայկական երգ",
            "የአማርኛ ዘፈን",
            "हिन्दी गाना",
            "เพลงไทย",
            "שיר עברי",
            "أغنية",
            "Песня",
            "日本の歌",
        ] {
            for family in [FontFamily::Proportional, semibold(), serif()] {
                assert!(ctx.fonts_mut(|f| f.has_glyphs(&FontId::new(14.0, family.clone()), title)), "{title} in {family}");
            }
        }
        // the র goes under the প. Noto's Bengali 3 leaves it beside, so the font is version 2
        let width = |text: &str| ctx.fonts_mut(|f| f.layout_no_wrap(text.into(), FontId::proportional(40.0), TEXT).size().x);
        assert!(width("প্র") < width("পর") - 10.0);
    }

    #[test]
    fn sync_line_says_what_matters_most() {
        let now = 1_000_000;
        let mut st = sync::SyncState { last_sync: now - 130, ..Default::default() };
        let mut status = SyncStatus { answered: 3, relays: 3, ..Default::default() };
        assert_eq!(sync_line(&status, &st, false, now), "Synced 2 min ago");
        status.answered = 2;
        assert_eq!(sync_line(&status, &st, false, now), "Synced 2 min ago · 1 of 3 relays not answering");
        status.error = Some("Waiting for a connection".into());
        assert_eq!(sync_line(&status, &st, false, now), "Waiting for a connection");
        st.unsupported = true;
        assert_eq!(sync_line(&status, &st, false, now), "Update Sonavelt to keep syncing");
        status.running = true;
        assert_eq!(sync_line(&status, &st, false, now), "Syncing…");
        assert_eq!(sync_line(&status, &st, true, now), "Waiting for your answer");
        let fresh = SyncStatus::default();
        assert_eq!(sync_line(&fresh, &sync::SyncState::default(), false, now), "Not synced yet");
        for (ago, line) in [(5, "Synced just now"), (7_200, "Synced 2 h ago"), (90_000, "Synced yesterday"), (3 * 86_400, "Synced 3 days ago")] {
            let st = sync::SyncState { last_sync: now - ago, ..Default::default() };
            assert_eq!(sync_line(&fresh, &st, false, now), line);
        }
    }

    #[test]
    fn offline_keeps_what_plays_and_starts_at_the_next_one() {
        let t = |n: &str| Track { title: n.into(), artist: String::new(), source: Source::YouTube(n.into()), duration: None, art: None, album: None };
        let list = vec![t("a"), t("b"), t("c"), t("d")];
        let ok = |x: &Track| x.title != "b" && x.title != "c";
        let (kept, i) = playable(list.clone(), 1, ok).unwrap();
        assert_eq!(kept.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), ["a", "d"]);
        assert_eq!(i, 1);
        assert_eq!(playable(list.clone(), 0, ok).unwrap().1, 0);
        assert!(playable(list, 0, |_| false).is_none());
    }

    fn station(name: &str, tags: &str) -> Track {
        Track { title: name.into(), artist: tags.into(), source: Source::Radio(format!("http://{name}")), duration: None, art: None, album: None }
    }

    #[test]
    fn radio_picks_put_your_genres_first_and_skip_what_you_play() {
        let played = vec![station("mine", "DE · house, dance")];
        let cached = |tag: &str| match tag {
            "house" => Some((0..10).map(|i| station(&format!("house{i}"), "house")).chain([station("mine", "house")]).collect()),
            "" => Some((0..30).map(|i| station(&format!("loved{i}"), "pop")).collect()),
            _ => None,
        };
        let (list, why) = radio_picks(&played, None, 42, cached);
        assert!(list.iter().take(6).all(|t| t.title.starts_with("house")));
        assert_eq!(why.len(), 6);
        assert!(why.values().all(|w| w == "Because you listen to house"));
        assert!(!list.iter().any(|t| t.title == "mine"));
        let keys: HashSet<String> = list.iter().map(Track::key).collect();
        assert_eq!(keys.len(), list.len());
        assert_eq!(list.len(), 40);
        // same seed, same order; another seed, another order
        assert_eq!(radio_picks(&played, None, 42, cached).0.iter().map(Track::key).collect::<Vec<_>>(), list.iter().map(Track::key).collect::<Vec<_>>());
        assert_ne!(radio_picks(&played, None, 7, cached).0.iter().map(Track::key).collect::<Vec<_>>(), list.iter().map(Track::key).collect::<Vec<_>>());
        // two stations of one network show once
        let twin = |n: &str| Track { art: Some("https://logo".into()), ..station(n, "pop") };
        let (list, _) = radio_picks(&[], None, 1, |tag: &str| tag.is_empty().then(|| vec![twin("x"), twin("y")]));
        assert_eq!(list.iter().filter(|t| t.art.as_deref() == Some("https://logo")).count(), 1);
    }

    #[test]
    fn counts_say_song_for_one() {
        assert_eq!(count(0, "song"), "0 songs");
        assert_eq!(count(1, "song"), "1 song");
        assert_eq!(count(12, "song"), "12 songs");
    }

    #[test]
    fn hint_types_and_erases_only_the_search_target() {
        assert_eq!(search_hint(0.0), "Search ");
        assert_eq!(search_hint(1.0), "Search Songs");
        assert_eq!(search_hint(3.15), "Search ");
        assert_eq!(search_hint(4.4), "Search Stations");
        assert_eq!(search_hint(7.5), "Search Files");
        assert_eq!(search_hint(11.0), "Search Songs");
    }

    #[test]
    fn offline_playlist_keeps_order_without_duplicates_or_live_stations() {
        let track = |source| Track { title: String::new(), artist: String::new(), source, duration: None, art: None, album: None };
        let a = track(Source::YouTube("a".into()));
        let b = track(Source::YouTube("b".into()));
        let saved = track(Source::YouTube("saved".into()));
        let list = [a.clone(), saved.clone(), track(Source::Local("x".into())), track(Source::Radio("live".into())), b.clone(), a.clone()];
        assert_eq!(new_downloads(&list, [&saved].into_iter()), [a, b]);
    }

    #[test]
    fn search_and_sort() {
        let t = |title: &str, artist: &str, d: Option<f64>| Track {
            title: title.into(),
            artist: artist.into(),
            source: Source::Radio(title.into()),
            duration: d,
            art: None,
            album: None,
        };
        let list =
            [t("Runaway", "AURORA", Some(250.0)), t("Hello", "Adele", None), t("Murder Song", "AURORA", Some(190.0)), t("Runaway", "AURORA", Some(250.0))];
        let found = find_in(list.iter(), "aurora RUN");
        assert_eq!(found.len(), 1, "every word must match, and each song shows once");
    }

    #[test]
    fn youtube_titles_are_shown_without_upload_notes() {
        let yt = |title: &str, ch: &str| {
            shown(&Track { title: title.into(), artist: ch.into(), source: Source::YouTube("x".into()), duration: None, art: None, album: None })
        };
        assert_eq!(yt("AURORA - Runaway (Official Video)", "AURORAVEVO"), ("Runaway".into(), "AURORA".into()));
        assert_eq!(yt("Runaway", "AURORA - Topic"), ("Runaway".into(), "AURORA".into()));
        assert_eq!(yt("Top 40 Songs This Week - November 28th", "Top Hits"), ("Top 40 Songs This Week - November 28th".into(), "Top Hits".into()));
        assert_eq!(yt("Song (Remix) [Lyrics]", "Fan"), ("Song (Remix)".into(), "Fan".into()));
        assert_eq!(yt("(Official Video)", "Band"), ("(Official Video)".into(), "Band".into()));
        assert_eq!(yt("Queen – Bohemian Rhapsody (Official Video Remastered)", "Queen Official"), ("Bohemian Rhapsody".into(), "Queen".into()));
        assert_eq!(yt("Numb (Official Music Video) [4K UPGRADE] – Linkin Park", "Linkin Park"), ("Numb".into(), "Linkin Park".into()));
    }

    #[test]
    fn default_shortcuts_resolve_to_egui_keys() {
        for action in Action::ALL {
            let b = action.default_binding();
            let key = Key::from_name(&b.key).unwrap_or_else(|| panic!("unknown key {:?}", b.key));
            assert_eq!(Key::from_name(key.name()), Some(key));
        }
        assert_eq!(with_key("Mute", "M"), "Mute  M");
        assert_eq!(with_key("Mute", ""), "Mute");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn launcher_paths_are_quoted() {
        assert_eq!(super::desktop_exec("/home/u/My Apps/sonavelt"), r#""/home/u/My Apps/sonavelt""#);
        // `$` is escaped for the Exec line, then that backslash doubled for the file format
        assert_eq!(super::desktop_exec("/opt/a$b/sonavelt"), r#""/opt/a\\$b/sonavelt""#);
        // a literal `%` is `%%`, or the launcher reads `%/` as a field code
        assert_eq!(super::desktop_exec("/opt/Music 100%/sonavelt"), r#""/opt/Music 100%%/sonavelt""#);
    }
}
