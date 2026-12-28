//! Tracks and the persisted user library (favorites, playlists, play counts).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Source {
    // lossy, so a file name that isn't UTF-8 can't stop every save; the same text is already the track key
    Local(#[serde(serialize_with = "lossy_path")] PathBuf),
    YouTube(String),
    Radio(String),
    /// A song on your music server, by its id there (`subsonic.rs`).
    Server(String),
}

impl Source {
    /// Your own music, which only this device knows where to find: it isn't synced.
    pub fn own(&self) -> bool {
        matches!(self, Source::Local(_) | Source::Server(_))
    }
}

fn lossy_path<S: serde::Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&path.to_string_lossy())
}

/// How many songs Recently played keeps, and as many of your files.
pub const RECENT: usize = 50;
/// How many videos the history keeps
pub const WATCHED: usize = 1000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub source: Source,
    #[serde(default)]
    pub duration: Option<f64>,
    /// Artwork URL when the source provides one (radio favicons).
    #[serde(default)]
    pub art: Option<String>,
    /// The album, when known (tags of your files, Spotify albums you import).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
}

/// A playlist of the YouTube side. Its id stays when it's renamed; no two have one name.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoList {
    pub id: String,
    pub name: String,
    pub clips: Vec<crate::youtube::Clip>,
}

/// Small-capital look-alikes for A..Z (`x` has none, so a NUL placeholder keeps the order).
const SMALL_CAPS: [char; 26] =
    ['ᴀ', 'ʙ', 'ᴄ', 'ᴅ', 'ᴇ', 'ꜰ', 'ɢ', 'ʜ', 'ɪ', 'ᴊ', 'ᴋ', 'ʟ', 'ᴍ', 'ɴ', 'ᴏ', 'ᴘ', 'ǫ', 'ʀ', 'ꜱ', 'ᴛ', 'ᴜ', 'ᴠ', 'ᴡ', '\0', 'ʏ', 'ᴢ'];

/// Map "fancy" Unicode letters (𝘴𝘭𝘰𝘸𝘦𝘥, 𝐁𝐎𝐋𝐃 …) that YouTube titles love back to plain ASCII,
/// since no bundled font has glyphs for them. What only changes the emoji before it (its color, skin or flag) goes:
/// they're drawn in one color, and it would be a box of its own.
pub fn plain_text(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(*c as u32, 0xFE00..=0xFE0F | 0x1F3FB..=0x1F3FF | 0xE0000..=0xE007F | 0x2060..=0x2064))
        .map(|c| match c as u32 {
            cp @ 0x1D400..=0x1D6A3 => {
                let i = (cp - 0x1D400) % 52;
                char::from(if i < 26 { b'A' + i as u8 } else { b'a' + (i - 26) as u8 })
            }
            cp @ 0x1D7CE..=0x1D7FF => char::from(b'0' + ((cp - 0x1D7CE) % 10) as u8),
            cp @ 0xFF01..=0xFF5E => char::from_u32(cp - 0xFEE0).unwrap_or(c), // fullwidth Ａ
            _ => SMALL_CAPS.iter().position(|&s| s == c).map_or(c, |i| char::from(b'A' + i as u8)),
        })
        .collect()
}

impl Track {
    pub fn key(&self) -> String {
        match &self.source {
            Source::Local(p) => format!("l:{}", p.display()),
            Source::YouTube(id) => format!("y:{id}"),
            Source::Radio(u) => format!("r:{u}"),
            Source::Server(id) => format!("s:{id}"),
        }
    }
    pub fn is_radio(&self) -> bool {
        matches!(self.source, Source::Radio(_))
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub enum Background {
    Aura,
    #[default]
    BlurredCover,
    Solid,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub enum Palette {
    #[default]
    Artwork,
    Midnight,
    Ember,
    Forest,
    Rose,
    Mono,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub enum Eq {
    #[default]
    Off,
    Bass,
    Vocal,
    Bright,
    Custom,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Binding {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

/// What the keys for shortcuts are called.
const CTRL: &str = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
const ALT: &str = if cfg!(target_os = "macos") { "Option" } else { "Alt" };

impl Binding {
    pub fn plain(key: &str) -> Self {
        Self { ctrl: false, alt: false, shift: false, key: key.to_owned() }
    }

    pub fn with_ctrl(key: &str) -> Self {
        Self { ctrl: true, alt: false, shift: false, key: key.to_owned() }
    }

    pub fn with_alt(key: &str) -> Self {
        Self { ctrl: false, alt: true, shift: false, key: key.to_owned() }
    }

    pub fn has_mods(&self) -> bool {
        self.ctrl || self.alt
    }

    pub fn matches_mods(&self, ctrl: bool, alt: bool, shift: bool) -> bool {
        self.ctrl == ctrl && self.alt == alt && (self.key == "Questionmark" || self.shift == shift)
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.key == other.key && self.matches_mods(other.ctrl, other.alt, other.shift)
    }

    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push(CTRL);
        }
        if self.alt {
            parts.push(ALT);
        }
        if self.shift && self.key != "Questionmark" {
            parts.push("Shift");
        }
        let key = match self.key.as_str() {
            "Left" | "ArrowLeft" => "←",
            "Right" | "ArrowRight" => "→",
            "Up" | "ArrowUp" => "↑",
            "Down" | "ArrowDown" => "↓",
            "Questionmark" => "?",
            "Exclamationmark" => "!",
            "Slash" => "/",
            "Backslash" => "\\",
            "Comma" => ",",
            "Period" => ".",
            "Minus" => "-",
            "Equals" => "=",
            "Plus" => "+",
            "Colon" => ":",
            "Semicolon" => ";",
            "Quote" => "'",
            "Backtick" => "`",
            "OpenBracket" => "[",
            "CloseBracket" => "]",
            "OpenCurlyBracket" => "{",
            "CloseCurlyBracket" => "}",
            "Pipe" => "|",
            other => other,
        };
        parts.push(key);
        parts.join(" ")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    PlayPause,
    SeekBack,
    SeekForward,
    VolumeUp,
    VolumeDown,
    Mute,
    Next,
    Prev,
    Favorite,
    Lyrics,
    Queue,
    Search,
    PageBack,
    PageForward,
    Help,
}

impl Action {
    pub const ALL: [Self; 15] = [
        Self::PlayPause,
        Self::SeekBack,
        Self::SeekForward,
        Self::VolumeUp,
        Self::VolumeDown,
        Self::Mute,
        Self::Next,
        Self::Prev,
        Self::Favorite,
        Self::Lyrics,
        Self::Queue,
        Self::Search,
        Self::PageBack,
        Self::PageForward,
        Self::Help,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::PlayPause => "Play or pause",
            Self::SeekBack => "Back 5 seconds",
            Self::SeekForward => "Forward 5 seconds",
            Self::VolumeUp => "Volume up",
            Self::VolumeDown => "Volume down",
            Self::Mute => "Mute or restore volume",
            Self::Next => "Next",
            Self::Prev => "Previous",
            Self::Favorite => "Favorite the current song",
            Self::Lyrics => "Lyrics",
            Self::Queue => "Queue",
            Self::Search => "Search",
            Self::PageBack => "Back a page",
            Self::PageForward => "Forward a page",
            Self::Help => "These shortcuts",
        }
    }

    pub fn default_binding(self) -> Binding {
        match self {
            Self::PlayPause => Binding::plain("Space"),
            Self::SeekBack => Binding::plain("Left"),
            Self::SeekForward => Binding::plain("Right"),
            Self::VolumeUp => Binding::plain("Up"),
            Self::VolumeDown => Binding::plain("Down"),
            Self::Mute => Binding::plain("M"),
            Self::Next => Binding::plain("N"),
            Self::Prev => Binding::plain("P"),
            Self::Favorite => Binding::plain("F"),
            Self::Lyrics => Binding::plain("L"),
            Self::Queue => Binding::plain("Q"),
            Self::Search => Binding::with_ctrl("K"),
            Self::PageBack => Binding::with_alt("Left"),
            Self::PageForward => Binding::with_alt("Right"),
            Self::Help => Binding::plain("Questionmark"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Shortcuts {
    pub play_pause: Option<Binding>,
    pub seek_back: Option<Binding>,
    pub seek_forward: Option<Binding>,
    pub volume_up: Option<Binding>,
    pub volume_down: Option<Binding>,
    pub mute: Option<Binding>,
    pub next: Option<Binding>,
    pub prev: Option<Binding>,
    pub favorite: Option<Binding>,
    pub lyrics: Option<Binding>,
    pub queue: Option<Binding>,
    pub search: Option<Binding>,
    pub page_back: Option<Binding>,
    pub page_forward: Option<Binding>,
    pub help: Option<Binding>,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            play_pause: Some(Action::PlayPause.default_binding()),
            seek_back: Some(Action::SeekBack.default_binding()),
            seek_forward: Some(Action::SeekForward.default_binding()),
            volume_up: Some(Action::VolumeUp.default_binding()),
            volume_down: Some(Action::VolumeDown.default_binding()),
            mute: Some(Action::Mute.default_binding()),
            next: Some(Action::Next.default_binding()),
            prev: Some(Action::Prev.default_binding()),
            favorite: Some(Action::Favorite.default_binding()),
            lyrics: Some(Action::Lyrics.default_binding()),
            queue: Some(Action::Queue.default_binding()),
            search: Some(Action::Search.default_binding()),
            page_back: Some(Action::PageBack.default_binding()),
            page_forward: Some(Action::PageForward.default_binding()),
            help: Some(Action::Help.default_binding()),
        }
    }
}

impl Shortcuts {
    pub fn get(&self, action: Action) -> Option<&Binding> {
        match action {
            Action::PlayPause => self.play_pause.as_ref(),
            Action::SeekBack => self.seek_back.as_ref(),
            Action::SeekForward => self.seek_forward.as_ref(),
            Action::VolumeUp => self.volume_up.as_ref(),
            Action::VolumeDown => self.volume_down.as_ref(),
            Action::Mute => self.mute.as_ref(),
            Action::Next => self.next.as_ref(),
            Action::Prev => self.prev.as_ref(),
            Action::Favorite => self.favorite.as_ref(),
            Action::Lyrics => self.lyrics.as_ref(),
            Action::Queue => self.queue.as_ref(),
            Action::Search => self.search.as_ref(),
            Action::PageBack => self.page_back.as_ref(),
            Action::PageForward => self.page_forward.as_ref(),
            Action::Help => self.help.as_ref(),
        }
    }

    pub fn get_mut(&mut self, action: Action) -> &mut Option<Binding> {
        match action {
            Action::PlayPause => &mut self.play_pause,
            Action::SeekBack => &mut self.seek_back,
            Action::SeekForward => &mut self.seek_forward,
            Action::VolumeUp => &mut self.volume_up,
            Action::VolumeDown => &mut self.volume_down,
            Action::Mute => &mut self.mute,
            Action::Next => &mut self.next,
            Action::Prev => &mut self.prev,
            Action::Favorite => &mut self.favorite,
            Action::Lyrics => &mut self.lyrics,
            Action::Queue => &mut self.queue,
            Action::Search => &mut self.search,
            Action::PageBack => &mut self.page_back,
            Action::PageForward => &mut self.page_forward,
            Action::Help => &mut self.help,
        }
    }

    /// Assign a binding and clear any other action that already used it.
    pub fn set(&mut self, action: Action, binding: Option<Binding>) -> Option<Action> {
        let mut cleared = None;
        if let Some(new_b) = &binding {
            for other in Action::ALL {
                if other != action && self.get(other).is_some_and(|b| b.is_same(new_b)) {
                    *self.get_mut(other) = None;
                    cleared = Some(other);
                }
            }
        }
        *self.get_mut(action) = binding;
        cleared
    }

    pub fn reset(&mut self, action: Action) -> Option<Action> {
        self.set(action, Some(action.default_binding()))
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn label(&self, action: Action) -> String {
        self.get(action).map(Binding::label).unwrap_or_default()
    }

    pub fn uses_plain_key(&self, key: &str) -> bool {
        Action::ALL.into_iter().any(|a| self.get(a).is_some_and(|b| !b.has_mods() && !b.shift && b.key == key))
    }
}

#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum SongOrder {
    #[default]
    Picks,
    Title,
    Artist,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub background: Background,
    pub palette: Palette,
    pub brightness: f32,
    pub motion: bool,
    pub search_motion: bool,
    /// Random per install: the Radio page's picks differ from one person to the next. 0 until first used.
    pub picks_seed: u64,
    pub beat: bool,
    pub ui_scale: f32,
    pub close_to_tray: bool,
    /// Show the song on your Discord profile (Rich Presence).
    pub discord: bool,
    /// Even out loudness between songs.
    pub level: bool,
    pub eq: Eq,
    /// Five-band custom equalizer gains in dB (`-12..=12`), used when `eq == Eq::Custom`.
    pub eq_bands: [f32; 5],
    /// The ten bands that came after those five.
    pub eq_curve: Option<crate::eq::Gains>,
    /// Your own equalizer presets.
    pub eq_saved: BTreeMap<String, crate::eq::Gains>,
    /// Points put anywhere, used in place of the ten bands when `eq_free`.
    pub eq_points: Vec<crate::eq::Filter>,
    pub eq_free: bool,
    /// Your own presets made of points.
    pub eq_saved_points: BTreeMap<String, Vec<crate::eq::Filter>>,
    /// What the sound comes out of, and the equalizers of the outputs used before.
    pub eq_output: Option<String>,
    pub eq_outputs: BTreeMap<String, crate::eq::Setup>,
    /// The correction for your headphones.
    pub headphones: Option<crate::eq::Headphones>,
    /// Skip the parts of music videos that aren't music (SponsorBlock).
    pub skip_offtopic: bool,
    /// Playback speed, pitch kept (1.0 is normal).
    pub speed: f32,
    /// Seconds the end of a song overlaps the start of the next; 0 is off.
    pub crossfade: f32,
    /// Custom keyboard shortcuts.
    pub shortcuts: Shortcuts,
    /// Minutes between new sets of songs suggested under a playlist; 0 keeps the first set.
    pub suggest_every: f32,
    /// When the queue ends, go on with similar songs.
    pub keep_playing: bool,
    /// How many disliked a video, from Return YouTube Dislike.
    pub dislikes: bool,
    /// Nothing you watch is added to the history of videos.
    pub pause_history: bool,
    /// Covers your files don't have are looked up on Deezer.
    pub find_covers: bool,
    pub song_order: SongOrder,
    pub albums_by_artist: bool,
    pub albums_newest: bool,
    /// The Artists page lists your artists A to Z instead of the ones with the most songs first.
    pub artists_by_name: bool,
    /// Which sides are there; None until asked, and then both are.
    pub sides: Option<Sides>,
    /// With both sides there, the app opens on YouTube instead of music.
    pub opens_youtube: bool,
}

/// What Sonavelt is used for: a side that isn't is out of sight and does nothing.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub enum Sides {
    #[default]
    Both,
    Music,
    YouTube,
}

impl Settings {
    pub fn music(&self) -> bool {
        self.sides != Some(Sides::YouTube)
    }

    pub fn youtube(&self) -> bool {
        self.sides != Some(Sides::Music)
    }

    /// The side the app opens on.
    pub fn starts_on_youtube(&self) -> bool {
        self.youtube() && (self.opens_youtube || !self.music())
    }

    pub fn eq_on(&self) -> bool {
        self.eq != Eq::Off
    }

    /// On, and not flat: something is different with it.
    pub fn eq_heard(&self) -> bool {
        let own = if self.eq_free { !self.eq_points.is_empty() } else { self.gains().iter().any(|g| *g != 0.0) };
        self.eq_on() && (self.headphones.is_some() || own)
    }

    /// The equalizer's ten bands, on or off.
    pub fn gains(&self) -> crate::eq::Gains {
        match self.eq {
            Eq::Bass => crate::eq::preset("Bass"),
            Eq::Vocal => crate::eq::preset("Vocal"),
            Eq::Bright => crate::eq::preset("Bright"),
            Eq::Off | Eq::Custom => self.eq_curve.unwrap_or_else(|| crate::eq::from_five(self.eq_bands)),
        }
    }

    /// The equalizer in a few words: its preset, and your headphones.
    pub fn eq_said(&self) -> String {
        if !self.eq_heard() {
            return String::new();
        }
        let gains = self.gains();
        let name = match self.eq_free {
            true if self.eq_points.is_empty() => Some("Flat"),
            true => self.eq_saved_points.iter().find(|p| *p.1 == self.eq_points).map(|p| p.0.as_str()),
            false => {
                let known = crate::eq::PRESETS.iter().find(|p| p.1 == gains).map(|p| p.0);
                known.or_else(|| self.eq_saved.iter().find(|p| *p.1 == gains).map(|p| p.0.as_str()))
            }
        };
        let name = name.unwrap_or("Custom");
        match &self.headphones {
            Some(h) if name == "Flat" => h.name.clone(),
            Some(h) => format!("{name} · {}", h.name),
            None => name.into(),
        }
    }

    pub fn set_gains(&mut self, gains: crate::eq::Gains) {
        (self.eq, self.eq_curve, self.eq_free) = (Eq::Custom, Some(gains), false);
    }

    pub fn set_points(&mut self, points: Vec<crate::eq::Filter>) {
        (self.eq, self.eq_points, self.eq_free) = (Eq::Custom, points, true);
    }

    /// The sound comes out of something else now: its own equalizer, as it was left there. One that's new keeps your curve,
    /// without the correction made for another pair.
    pub fn eq_goes_to(&mut self, output: &str) {
        let Some(before) = self.eq_output.replace(output.to_owned()).filter(|b| b != output) else { return };
        let gains = self.gains();
        let now = crate::eq::Setup { on: self.eq_on(), gains, free: self.eq_free, points: self.eq_points.clone(), headphones: self.headphones.take() };
        self.eq_outputs.insert(before, now);
        if let Some(s) = self.eq_outputs.get(output).cloned() {
            (self.eq_curve, self.eq_free, self.eq_points, self.headphones) = (Some(s.gains), s.free, s.points, s.headphones);
            self.eq = if s.on { Eq::Custom } else { Eq::Off };
        }
    }

    pub fn turn_eq(&mut self, on: bool) {
        self.eq_curve = Some(self.gains());
        self.eq = if on { Eq::Custom } else { Eq::Off };
    }

    /// The ffmpeg audio filter for the sound settings, if any; `speed` off for live streams, which can't run fast.
    pub fn audio_filter(&self, speed: bool) -> Option<String> {
        // dynaudnorm adapts as it plays, so it works on live streams too, unlike two-pass loudnorm
        let level = self.level.then_some("dynaudnorm=f=100:g=5".to_string());
        // atempo keeps the pitch
        let tempo = (speed && self.speed != 1.0).then(|| format!("atempo={}", self.speed.clamp(0.5, 2.0)));
        let chain: Vec<String> = [level, tempo].into_iter().flatten().collect();
        (!chain.is_empty()).then(|| chain.join(","))
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            background: Background::default(),
            palette: Palette::Artwork,
            brightness: 0.55,
            motion: true,
            search_motion: true,
            picks_seed: 0,
            beat: false,
            ui_scale: 1.0,
            close_to_tray: true,
            discord: false,
            level: true,
            eq: Eq::Off,
            eq_bands: [0.0; 5],
            eq_curve: None,
            eq_saved: BTreeMap::new(),
            eq_points: vec![],
            eq_free: false,
            eq_saved_points: BTreeMap::new(),
            eq_output: None,
            eq_outputs: BTreeMap::new(),
            headphones: None,
            skip_offtopic: true,
            speed: 1.0,
            crossfade: 0.0,
            shortcuts: Shortcuts::default(),
            suggest_every: 15.0,
            keep_playing: true,
            dislikes: true,
            pause_history: false,
            find_covers: true,
            song_order: SongOrder::Picks,
            albums_by_artist: false,
            albums_newest: false,
            artists_by_name: false,
            sides: None,
            opens_youtube: false,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub setup_pending: bool,
    /// Set when first-run setup is done; the tour clears it
    pub tour_pending: bool,
    /// The button that switches between music and YouTube was pointed out
    pub switch_shown: bool,
    /// The version whose "What's new" was opened; a newer build shows its notes as unread
    pub seen_version: String,
    pub settings: Settings,
    pub music_dir: String,
    pub favorites: Vec<Track>,
    pub downloads: Vec<Track>,
    pub playlists: BTreeMap<String, Vec<Track>>,
    pub pinned: BTreeSet<String>,
    pub plays: HashMap<String, u32>,
    pub recent: Vec<Track>,
    pub volume: f32,
    pub unmuted_volume: f32,
    pub feedback: Feedback,
    /// Seconds actually listened, per song or station: the strongest taste signal.
    pub listened: HashMap<String, f64>,
    /// Songs your stations played while you listened, newest first: (station key, "Artist - Song").
    pub radio_songs: Vec<(String, String)>,
    /// Retained for libraries from versions with manual lyric adjustments.
    pub lyric_offsets: HashMap<String, f64>,
    /// Where the last song (`recent[0]`) was when Sonavelt quit, in seconds.
    pub resume: f64,
    /// Where you stopped in long mixes and sets, per track key, to pick up there next time.
    pub positions: HashMap<String, f64>,
    /// What you searched for lately, newest first.
    pub searches: Vec<String>,
    /// The YouTube side's own, newest first
    pub video_searches: Vec<String>,
    /// Videos you watched, newest first
    pub watched: Vec<crate::youtube::Clip>,
    /// Videos to watch later, videos you liked, and the ids of those you didn't, newest first
    pub watch_later: Vec<crate::youtube::Clip>,
    pub liked: Vec<crate::youtube::Clip>,
    pub disliked: Vec<String>,
    /// Your playlists of videos, newest first
    pub video_lists: Vec<VideoList>,
    /// The subtitles you turned on ("en", or "en:auto" for those YouTube heard), empty when they're off
    pub video_subtitles: String,
    /// The picture quality you chose (720 for 720p); 0 fits it to its size on screen
    pub video_quality: u32,
    /// The YouTube side's sidebar is folded to its marks
    pub video_rail: bool,
    /// Channels you subscribed to, newest first
    pub channels: Vec<crate::youtube::Channel>,
    /// Queue preserved across restarts, with `qpos` pointing at the current entry.
    pub queue: Vec<Track>,
    pub qpos: usize,
    /// A playlist's own picture, by playlist name: the cover of an imported Spotify playlist.
    pub covers: BTreeMap<String, String>,
    /// A playlist's stable id by name, so a rename on one device isn't a new playlist on another.
    pub playlist_ids: BTreeMap<String, String>,
    /// Your name and picture, the same on every device you sync.
    pub profile: Profile,
    /// `library.json` existed but didn't parse: saving over it would destroy what's there.
    #[serde(skip)]
    pub load_failed: bool,
    /// `library.json` has no profile at all, not even an empty one: a Sonavelt from before profiles saved it.
    #[serde(skip)]
    pub profile_dropped: bool,
    /// The same for channels: a Sonavelt from before YouTube mode saved it.
    #[serde(skip)]
    pub videos_dropped: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// A small square JPEG in base64; empty when there is none.
    pub picture: String,
}

/// What you've told Sonavelt you don't want, so recommendations stop offering it.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Feedback {
    /// Songs you un-hearted.
    pub unliked: Vec<Track>,
    /// Songs marked "Not interested" (track keys).
    pub hidden: Vec<String>,
    /// Artists marked "Don't recommend" (see `artist_key`).
    pub hidden_artists: Vec<String>,
    /// Genres you blocked, lowercase ("phonk", "trap").
    pub hidden_genres: Vec<String>,
    /// Videos and channels the YouTube side shouldn't offer (ids).
    pub hidden_videos: Vec<String>,
    pub hidden_channels: Vec<String>,
    /// Times a song was skipped in its first 30 seconds.
    pub skips: HashMap<String, u32>,
    /// Times a pick was shown on Home. Picks you keep passing over fade, like on YouTube.
    pub impressions: HashMap<String, u32>,
}

/// Lowercased artist without what YouTube channels add ("Samara Officiel", "X - Topic", "XVEVO",
/// "Official X"), so a channel and the name in a title compare equal.
pub fn artist_key(a: &str) -> String {
    let mut a = a.to_lowercase().trim().to_string();
    if let Some(rest) = a.strip_prefix("official ") {
        a = rest.trim().to_string(); // "Official Arctic Monkeys"
    }
    for suffix in [" - topic", "vevo", " officiel", " official", " music", " tv"] {
        if let Some(rest) = a.strip_suffix(suffix) {
            a = rest.trim().to_string();
        }
    }
    a
}

impl Default for Library {
    fn default() -> Self {
        let music_dir = dirs::audio_dir().unwrap_or_default().display().to_string();
        Self {
            settings: Settings::default(),
            music_dir,
            favorites: vec![],
            downloads: vec![],
            playlists: BTreeMap::new(),
            pinned: BTreeSet::new(),
            plays: HashMap::new(),
            recent: vec![],
            volume: 0.7,
            unmuted_volume: 0.7,
            feedback: Feedback::default(),
            listened: HashMap::new(),
            radio_songs: vec![],
            lyric_offsets: HashMap::new(),
            resume: 0.0,
            positions: HashMap::new(),
            setup_pending: false,
            tour_pending: false,
            switch_shown: false,
            seen_version: String::new(),
            searches: vec![],
            video_searches: vec![],
            watched: vec![],
            watch_later: vec![],
            liked: vec![],
            disliked: vec![],
            video_lists: vec![],
            video_subtitles: String::new(),
            video_quality: 0,
            video_rail: false,
            channels: vec![],
            queue: vec![],
            qpos: 0,
            covers: BTreeMap::new(),
            playlist_ids: BTreeMap::new(),
            profile: Profile::default(),
            load_failed: false,
            profile_dropped: false,
            videos_dropped: false,
        }
    }
}

pub(crate) fn dir() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("sonavelt")
}

fn path() -> PathBuf {
    dir().join("library.json")
}

/// Moves a file that couldn't be read to a free name beside it (`library.unreadable.json`, then `library.unreadable-2.json`),
/// so an older copy stays. The name it got.
pub(crate) fn keep_unreadable(file: &Path) -> std::io::Result<String> {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let name = (1..)
        .map(|n| if n == 1 { format!("{stem}.unreadable.json") } else { format!("{stem}.unreadable-{n}.json") })
        .find(|name| !file.with_file_name(name).exists())
        .unwrap_or_default();
    std::fs::rename(file, file.with_file_name(&name))?;
    Ok(name)
}

/// Writes a file with a key or a token in it: write-then-rename, on the disk first so a power cut leaves no empty file, and
/// never readable by others, not even briefly.
pub fn write_private(p: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let done = opts.open(&tmp).and_then(|mut f| f.write_all(data).and_then(|()| f.sync_all())).and_then(|_| std::fs::rename(&tmp, p));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// The app used to be called rustwave: carry its library and downloads over on first launch.
pub fn migrate_from_rustwave() {
    for base in [dirs::config_dir(), dirs::cache_dir()].into_iter().flatten() {
        let (old, new) = (base.join("rustwave"), base.join("sonavelt"));
        if old.exists() && !new.exists() {
            let _ = std::fs::rename(old, new);
        }
    }
}

/// Counts up whenever the library may have changed, so what is worked out from it is only worked out again then.
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn changed() {
    CHANGES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub fn changes() -> u64 {
    CHANGES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The library on its way to the disk. That wait can last many frames, so a thread does it, always with the newest copy.
struct Writer {
    waiting: Option<(PathBuf, Vec<u8>)>,
    running: bool,
    error: Option<String>,
}

static WRITER: Mutex<Writer> = Mutex::new(Writer { waiting: None, running: false, error: None });
static WRITTEN: Condvar = Condvar::new();

fn writer() -> MutexGuard<'static, Writer> {
    WRITER.lock().unwrap_or_else(|e| e.into_inner())
}

fn write_later(file: PathBuf, data: Vec<u8>) {
    let mut w = writer();
    w.waiting = Some((file, data));
    if !std::mem::replace(&mut w.running, true) {
        std::thread::spawn(|| {
            let mut w = writer();
            while let Some((file, data)) = w.waiting.take() {
                drop(w);
                let error = write_file(&file, &data).err().map(|e| e.to_string());
                w = writer();
                w.error = error;
            }
            w.running = false;
            WRITTEN.notify_all();
        });
    }
}

/// Waits until what was saved is on the disk: before quitting, and before anything else writes the library.
pub fn flush() {
    drop(WRITTEN.wait_while(writer(), |w| w.running));
}

/// Why the last save didn't reach the disk, if it didn't.
pub fn save_error() -> Option<String> {
    writer().error.clone()
}

/// Write-then-rename, so a crash mid-write never corrupts the file; on the disk first, or a power cut right after the
/// rename leaves an empty one.
fn write_file(p: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = p.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    std::io::Write::write_all(&mut f, data)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, p)
}

impl Library {
    pub fn load() -> Self {
        Self::load_from(&path())
    }

    pub(crate) fn load_from(file: &std::path::Path) -> Self {
        if matches!(file.try_exists(), Ok(false)) {
            return Self { setup_pending: true, ..Self::default() };
        }
        #[derive(serde::Deserialize)]
        struct Has {
            profile: Option<serde::de::IgnoredAny>,
            channels: Option<serde::de::IgnoredAny>,
        }
        let text = std::fs::read_to_string(file).unwrap_or_default();
        let parsed: Option<Self> = serde_json::from_str(&text).ok();
        let load_failed = parsed.is_none();
        let mut lib = parsed.unwrap_or_default();
        lib.load_failed = load_failed;
        let has = serde_json::from_str::<Has>(&text).ok().filter(|_| !load_failed);
        lib.profile_dropped = has.as_ref().is_some_and(|h| h.profile.is_none());
        lib.videos_dropped = has.is_some_and(|h| h.channels.is_none());
        let lists = [&mut lib.favorites, &mut lib.recent].into_iter().chain(lib.playlists.values_mut());
        for t in lists.flatten() {
            t.title = plain_text(&t.title);
            t.artist = plain_text(t.artist.trim_start_matches("· ")); // radio entries saved with no country
        }
        lib
    }

    pub fn save(&self) {
        changed();
        // an unreadable library has a notice of its own
        if !self.load_failed {
            match serde_json::to_vec(self) {
                Ok(data) => write_later(path(), data),
                Err(e) => writer().error = Some(e.to_string()),
            }
        }
    }

    /// `save`, but waiting for it and saying whether the library reached the disk: sync must not record a state the file doesn't hold.
    /// Refused while `load_failed`: the file that couldn't be read is kept until it is set aside.
    pub fn try_save(&self) -> std::io::Result<()> {
        changed();
        flush();
        self.save_to(&path())
    }

    /// For a library that is missing or couldn't be read while sync is on: `reset` saves sync state with an empty
    /// snapshot, so the next sync only adds, then an unreadable file is kept under another name, returned. In that order,
    /// so no launch finds an empty library beside a full snapshot, which would remove every song from your other
    /// devices. Until both work `load_failed` stays set: nothing is saved and sync waits.
    pub fn set_aside(&mut self, reset: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<String> {
        self.set_aside_at(&path(), reset)
    }

    fn set_aside_at(&mut self, file: &std::path::Path, reset: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<String> {
        // held from the start, so a failed reset of a missing library still stops saves and sync
        self.load_failed = true;
        reset()?;
        // a missing library needs only the reset
        let kept = if self.setup_pending { String::new() } else { keep_unreadable(file)? };
        self.load_failed = false;
        Ok(kept)
    }

    fn save_to(&self, p: &std::path::Path) -> std::io::Result<()> {
        if self.load_failed {
            return Err(std::io::Error::other("your library couldn't be read"));
        }
        write_file(p, &serde_json::to_vec(self).map_err(std::io::Error::other)?)
    }

    /// What a playlist's tile shows: its own picture, else its first four songs' covers.
    pub fn playlist_covers(&self, name: &str) -> Vec<Track> {
        match self.covers.get(name) {
            Some(url) => vec![Track {
                title: name.to_owned(),
                artist: String::new(),
                source: Source::YouTube(format!("cover:{url}")),
                duration: None,
                art: Some(url.clone()),
                album: None,
            }],
            None => self.playlists.get(name).map_or_else(Vec::new, |v| v.iter().take(4).cloned().collect()),
        }
    }

    pub fn playlist_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self.playlists.keys().cloned().collect();
        names.sort_by_key(|name| !self.pinned.contains(name));
        names
    }

    pub fn backup_to(&self, path: &std::path::Path) -> Result<(), String> {
        let data = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(path, data).map_err(|e| e.to_string())
    }

    pub fn restore_from(path: &std::path::Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut lib: Self = serde_json::from_str(&text).map_err(|e| format!("Invalid backup file: {e}"))?;
        let lists = [&mut lib.favorites, &mut lib.recent].into_iter().chain(lib.playlists.values_mut());
        for t in lists.flatten() {
            t.title = plain_text(&t.title);
            t.artist = plain_text(t.artist.trim_start_matches("· "));
        }
        Ok(lib)
    }

    /// Starts the music over: favorites, playlists, history and what the picks learned. Files, settings, your profile
    /// and the YouTube side stay.
    pub fn reset_music(&mut self) {
        let new = Self::default();
        self.favorites = new.favorites;
        self.downloads = new.downloads;
        self.playlists = new.playlists;
        self.playlist_ids = new.playlist_ids;
        self.covers = new.covers;
        self.pinned = new.pinned;
        self.plays = new.plays;
        self.recent = new.recent;
        self.listened = new.listened;
        self.radio_songs = new.radio_songs;
        self.lyric_offsets = new.lyric_offsets;
        self.resume = new.resume;
        self.positions = new.positions;
        self.searches = new.searches;
        self.queue = new.queue;
        self.qpos = new.qpos;
        let old = std::mem::take(&mut self.feedback);
        self.feedback = Feedback { hidden_videos: old.hidden_videos, hidden_channels: old.hidden_channels, ..Default::default() };
    }

    /// Gone with everything kept by its name, so a new playlist with that name starts afresh.
    pub fn delete_playlist(&mut self, name: &str) {
        self.playlists.remove(name);
        self.pinned.remove(name);
        self.covers.remove(name);
        self.playlist_ids.remove(name);
    }

    pub fn rename_playlist(&mut self, from: &str, to: &str) -> Option<String> {
        let name = to.trim();
        if name.is_empty() || name == from || self.playlists.contains_key(name) {
            return None;
        }
        let tracks = self.playlists.remove(from)?;
        self.playlists.insert(name.to_owned(), tracks);
        if self.pinned.remove(from) {
            self.pinned.insert(name.to_owned());
        }
        if let Some(cover) = self.covers.remove(from) {
            self.covers.insert(name.to_owned(), cover);
        }
        if let Some(id) = self.playlist_ids.remove(from) {
            self.playlist_ids.insert(name.to_owned(), id);
        }
        Some(name.to_owned())
    }

    /// A new playlist of videos, or the one that has this name already.
    pub fn video_list(&mut self, name: &str) -> &mut VideoList {
        let i = self.video_lists.iter().position(|l| l.name == name).unwrap_or_else(|| {
            self.video_lists.insert(0, VideoList { id: new_playlist_id(), name: name.to_owned(), clips: vec![] });
            0
        });
        &mut self.video_lists[i]
    }

    pub fn toggle_mute(&mut self) {
        if self.volume > 0.0 {
            self.unmuted_volume = self.volume;
            self.volume = 0.0;
        } else {
            self.volume = self.unmuted_volume;
        }
    }

    pub fn download_path(&self, t: &Track) -> Option<PathBuf> {
        let Source::YouTube(id) = &t.source else { return None };
        self.downloads.iter().any(|d| d.source == t.source).then(|| crate::sources::offline_path(id))?
    }

    /// Whether a song plays without a connection: your files and downloaded songs.
    pub fn offline_ok(&self, t: &Track) -> bool {
        match &t.source {
            // a server at home plays without the internet
            Source::Local(_) | Source::Server(_) => true,
            Source::YouTube(_) => self.downloads.iter().any(|d| d.source == t.source),
            Source::Radio(_) => false,
        }
    }

    /// The YouTube songs kept without their length, by id, each once.
    pub fn without_length(&self) -> std::collections::BTreeSet<&str> {
        let kept = self.favorites.iter().chain(&self.downloads).chain(&self.recent).chain(self.playlists.values().flatten());
        kept.filter(|t| t.duration.is_none()).filter_map(|t| if let Source::YouTube(id) = &t.source { Some(id.as_str()) } else { None }).collect()
    }

    /// Gives songs kept without their length the one it turned out to be, by `Track::key`.
    pub fn learn_lengths(&mut self, found: &HashMap<String, f64>) -> bool {
        let kept = self.favorites.iter_mut().chain(&mut self.downloads).chain(&mut self.recent).chain(self.playlists.values_mut().flatten());
        let mut learned = false;
        for t in kept.filter(|t| t.duration.is_none()) {
            t.duration = found.get(&t.key()).copied();
            learned |= t.duration.is_some();
        }
        learned
    }

    pub fn is_fav(&self, t: &Track) -> bool {
        self.favorites.iter().any(|f| f.source == t.source)
    }

    pub fn toggle_fav(&mut self, t: &Track) {
        if self.is_fav(t) {
            return self.unfavorite(std::slice::from_ref(t));
        }
        self.favorites.insert(0, t.clone());
        let fb = &mut self.feedback;
        fb.unliked.retain(|u| u.source != t.source);
        fb.hidden.retain(|k| *k != t.key());
        fb.hidden_artists.retain(|a| *a != artist_key(&t.artist));
        self.save();
    }

    pub fn unfavorite(&mut self, tracks: &[Track]) {
        for t in tracks {
            self.favorites.retain(|f| f.source != t.source);
            // un-hearting is a signal too: stop building on this song
            if !self.feedback.unliked.iter().any(|u| u.source == t.source) {
                self.feedback.unliked.push(t.clone());
            }
        }
        self.save();
    }

    pub fn hide(&mut self, t: &Track) {
        self.feedback.hidden.push(t.key());
        self.save();
    }

    pub fn hide_artist(&mut self, t: &Track) {
        self.feedback.hidden_artists.push(artist_key(&t.artist));
        self.save();
    }

    pub fn skipped(&mut self, t: &Track) {
        *self.feedback.skips.entry(t.key()).or_default() += 1;
        self.save();
    }

    /// Marked "Not interested", un-hearted, or by an artist you asked not to see.
    pub fn dismissed(&self, t: &Track) -> bool {
        let fb = &self.feedback;
        fb.hidden.contains(&t.key())
            || fb.unliked.iter().any(|u| u.source == t.source)
            || fb.hidden_artists.iter().any(|a| by_artist(t, a))
            || fb.hidden_genres.iter().any(|g| in_genre(t, g))
    }

    /// A song started: into the history. It only counts as a play once you've listened (`listened_to`).
    pub fn played(&mut self, t: &Track) {
        self.recent.retain(|r| r.source != t.source);
        self.recent.insert(0, t.clone());
        // your files count apart: they don't sync, and shouldn't push out what does
        let mut kept = [0, 0];
        self.recent.retain(|r| {
            let n = &mut kept[r.source.own() as usize];
            *n += 1;
            *n <= RECENT
        });
        self.save();
    }

    /// Remove songs from your history and everything they taught the recommendations.
    pub fn forget(&mut self, tracks: &[Track]) {
        for t in tracks {
            self.forget_in_memory(t);
        }
        self.save();
    }

    fn forget_in_memory(&mut self, t: &Track) {
        self.recent.retain(|r| r.source != t.source);
        self.plays.remove(&t.key());
        self.feedback.skips.remove(&t.key());
        self.listened.remove(&t.key());
        self.positions.remove(&t.key());
    }

    pub fn searched(&mut self, q: &str) {
        if remember_search(&mut self.searches, q) {
            self.save();
        }
    }

    /// You listened long enough for it to count, like Spotify's 30 seconds.
    pub fn listened_to(&mut self, t: &Track) {
        *self.plays.entry(t.key()).or_default() += 1;
        self.save();
    }
}

/// Keep distinct searches newest first, excluding pasted links.
pub fn remember_search(list: &mut Vec<String>, q: &str) -> bool {
    let q = q.trim();
    if q.is_empty() || q.starts_with("http") || list.first().is_some_and(|first| first == q) {
        return false;
    }
    list.retain(|s| !s.eq_ignore_ascii_case(q));
    list.insert(0, q.to_string());
    true
}

/// Is `t` by the artist with key `a`? Checks the channel and the "Artist - Song" title, since
/// lyric and fan channels upload under their own name.
/// Is `t` in genre `g`? A station by its tags; any song or station by whole words in its title
/// and artist line ("phonk" matches "Brazilian Phonk Mix", not "Phonky Town").
pub fn in_genre(t: &Track, g: &str) -> bool {
    let words = |s: &str| {
        format!(
            " {} ",
            s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
        )
    };
    let g = words(g);
    g.trim().len() >= 2 && words(&format!("{} {}", t.title, t.artist)).contains(&g)
}

pub fn by_artist(t: &Track, a: &str) -> bool {
    if a.len() < 3 {
        return false;
    }
    let title = t.title.to_lowercase();
    // "Artist - Song", also with others beside the artist ("A ft. B - Song"), "Song - Artist" (common on lyric channels), and features
    let credit = [" - ", " – ", " — ", ": "].iter().filter_map(|d| title.find(d)).min().map_or("", |i| &title[..i]);
    let named = credit
        .strip_prefix(a)
        .is_some_and(|rest| rest.is_empty() || [" ft", " feat", " (", " & ", ", ", " x ", " and ", " with "].iter().any(|p| rest.starts_with(p)));
    artist_key(&t.artist) == a || named || ["- ", ", ", "& ", "ft. ", "feat. ", "x "].iter().any(|p| title.contains(&format!("{p}{a}")))
}

/// Shuffle off: the songs still to play go back into the order they had before shuffle. Songs
/// added while shuffling keep their place in the queue; songs taken out stay out. Everything up
/// to and including `qpos` (what has played, and what's playing) is kept as it is.
pub fn unshuffle(order: &[Track], queue: &[Track], qpos: usize) -> Vec<Track> {
    let (head, tail) = queue.split_at((qpos + 1).min(queue.len()));
    let pos = |t: &Track| order.iter().position(|o| o.source == t.source);
    let mut known: Vec<Track> = tail.iter().filter(|&t| pos(t).is_some()).cloned().collect();
    known.sort_by_key(|t| pos(t));
    let mut known = known.into_iter();
    let mut out = head.to_vec();
    for t in tail {
        match pos(t) {
            Some(_) => out.extend(known.next()),
            None => out.push(t.clone()),
        }
    }
    out
}

/// A playlist as an M3U file other players open: files by path, YouTube and radio by URL.
pub fn to_m3u(tracks: &[Track]) -> String {
    let mut out = String::from("#EXTM3U\n");
    for t in tracks {
        let at = match &t.source {
            Source::Local(p) => p.display().to_string(),
            Source::YouTube(id) => format!("https://www.youtube.com/watch?v={id}"),
            Source::Radio(url) => url.clone(),
            Source::Server(id) => format!("s:{id}"),
        };
        let secs = t.duration.map_or(-1, |d| d.round() as i64); // -1: unknown length, per the format
        out += &format!("#EXTINF:{secs},{} - {}\n{at}\n", t.artist, t.title);
    }
    out
}

/// Parse an M3U/M3U8 playlist into tracks (local paths, YouTube links, or radio streams).
pub fn from_m3u(text: &str) -> Vec<Track> {
    let mut out = Vec::new();
    let mut pending: Option<(String, String, Option<f64>)> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            let (dur_s, rest) = info.split_once(',').unwrap_or((info, ""));
            let dur = dur_s.trim().parse::<f64>().ok().filter(|&d| d > 0.0);
            let (artist, title) =
                rest.split_once(" - ").map(|(a, t)| (a.trim().to_owned(), t.trim().to_owned())).unwrap_or_else(|| (String::new(), rest.trim().to_owned()));
            pending = Some((title, artist, dur));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let source = if let Some(id) = youtube_id_from_url(line) {
            Source::YouTube(id.to_owned())
        } else if line.starts_with("http://") || line.starts_with("https://") {
            Source::Radio(line.to_owned())
        } else if let Some(id) = line.strip_prefix("s:") {
            Source::Server(id.to_owned())
        } else {
            Source::Local(PathBuf::from(line))
        };
        let fallback_title = match &source {
            Source::Local(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| line.to_owned()),
            _ => line.to_owned(),
        };
        let (title, artist, duration) = pending.take().unwrap_or((fallback_title, String::new(), None));
        let title = if title.is_empty() { line.to_owned() } else { title };
        out.push(Track { title, artist, source, duration, art: None, album: None });
    }
    out
}

/// The video id of a YouTube link. The host decides, so a `v=` in another site's URL (a station's `?dev=`) is not one.
fn youtube_id_from_url(url: &str) -> Option<&str> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, after) = rest.split_at(host_end);
    let host = host.to_ascii_lowercase();
    let id = if host == "youtu.be" {
        after.strip_prefix('/')?
    } else if host == "youtube.com" || host.ends_with(".youtube.com") {
        match after.strip_prefix("/shorts/") {
            Some(s) => s,
            None => after.split_once('?')?.1.split('&').find_map(|kv| kv.strip_prefix("v="))?,
        }
    } else {
        return None;
    };
    let id = id.split(['&', '?', '#', '/']).next()?;
    (id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))).then_some(id)
}

/// Parse a single CSV line handling quoted fields and escaped quotes (`""`).
pub fn parse_csv_row(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut quoted = false;
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur.push('"');
                } else {
                    quoted = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ',' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

/// Parse a Spotify-style CSV export into `(title, artist, duration_secs)`.
pub fn from_spotify_csv(text: &str) -> Vec<(String, String, Option<f64>)> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let Some(header) = lines.next() else { return vec![] };
    let cols: Vec<String> = parse_csv_row(header.trim_start_matches('\u{feff}')).into_iter().map(|c| c.to_lowercase()).collect();
    let col = |names: &[&str]| cols.iter().position(|c| names.iter().any(|n| c.contains(n)));
    let Some(title_i) = col(&["track name", "title", "song"]) else { return vec![] };
    let artist_i = col(&["artist name", "artist"]);
    let dur_i = col(&["duration (ms)", "duration_ms"]);
    lines
        .filter_map(|line| {
            let row = parse_csv_row(line);
            let title = row.get(title_i)?.trim().to_owned();
            if title.is_empty() {
                return None;
            }
            let artist = artist_i.and_then(|i| row.get(i)).map(|s| s.replace(';', ", ").trim().to_owned()).unwrap_or_default();
            let dur = dur_i.and_then(|i| row.get(i)).and_then(|s| s.trim().parse::<f64>().ok()).filter(|&ms| ms > 0.0).map(|ms| ms / 1000.0);
            Some((title, artist, dur))
        })
        .collect()
}

/// A fresh playlist id: 16 hex chars from the OS's random source.
pub fn new_playlist_id() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 8];
    if ring::rand::SystemRandom::new().fill(&mut b).is_err() {
        // never seen in practice; a randomly keyed hash of the clock still gives distinct ids
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        b = h.finish().to_be_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_id_follows_rename() {
        let mut lib = Library::default();
        lib.playlists.insert("A".into(), vec![]);
        lib.playlist_ids.insert("A".into(), "x".into());
        lib.rename_playlist("A", "B");
        assert_eq!(lib.playlist_ids, BTreeMap::from([("B".to_owned(), "x".to_owned())]));
    }

    #[test]
    fn both_sides_are_there_until_one_is_chosen() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(old.sides.is_none() && old.music() && old.youtube());
        let only = |sides| Settings { sides: Some(sides), ..Default::default() };
        assert!(only(Sides::Music).music() && !only(Sides::Music).youtube());
        assert!(!only(Sides::YouTube).music() && only(Sides::YouTube).youtube());
        // it opens on music, unless told otherwise or there is none
        assert!(!old.starts_on_youtube() && only(Sides::YouTube).starts_on_youtube());
        assert!(Settings { opens_youtube: true, ..only(Sides::Both) }.starts_on_youtube());
        assert!(!Settings { opens_youtube: true, ..only(Sides::Music) }.starts_on_youtube());
    }

    #[test]
    fn delete_playlist_forgets_its_id() {
        let mut lib = Library::default();
        lib.playlists.insert("A".into(), vec![]);
        lib.pinned.insert("A".into());
        lib.covers.insert("A".into(), "http://c".into());
        lib.playlist_ids.insert("A".into(), "x".into());
        lib.delete_playlist("A");
        assert!(lib.playlists.is_empty() && lib.pinned.is_empty() && lib.covers.is_empty() && lib.playlist_ids.is_empty());
    }

    #[test]
    fn save_reports_failure() {
        let dir = std::env::temp_dir().join(format!("sonavelt-lib-{}", new_playlist_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lib = Library::default();
        lib.save_to(&dir.join("library.json")).unwrap();
        assert!(!Library::load_from(&dir.join("library.json")).load_failed);
        std::fs::write(dir.join("file"), "x").unwrap();
        assert!(lib.save_to(&dir.join("file").join("library.json")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_newest_save_is_on_the_disk_after_a_flush() {
        let dir = std::env::temp_dir().join(format!("sonavelt-lib-{}", new_playlist_id()));
        let file = dir.join("library.json");
        for n in 0..20 {
            write_later(file.clone(), format!("{n}").into());
        }
        flush();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "19");
        assert_eq!(save_error(), None);
        write_later(file.join("library.json"), vec![]);
        flush();
        assert!(save_error().is_some());
        write_later(file, vec![]);
        flush();
        assert_eq!(save_error(), None, "it works again");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn bad_library_sets_load_failed() {
        let dir = std::env::temp_dir().join(format!("sonavelt-lib-{}", new_playlist_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("library.json");
        assert!(!Library::load_from(&file).load_failed);
        std::fs::write(&file, "not json {").unwrap();
        assert!(Library::load_from(&file).load_failed);
        std::fs::write(&file, "{}").unwrap();
        assert!(!Library::load_from(&file).load_failed);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn lib_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sonavelt-lib-{}", new_playlist_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unreadable_library_is_set_aside_only_after_the_reset() {
        let dir = lib_dir();
        let (file, aside) = (dir.join("library.json"), dir.join("library.unreadable.json"));
        std::fs::write(&file, "not json {").unwrap();
        std::fs::write(&aside, "an older unreadable copy").unwrap();
        let mut lib = Library::load_from(&file);
        // the snapshot reset fails: the file stays, and so does load_failed, which stops saves and sync
        assert!(lib.set_aside_at(&file, || Err(std::io::Error::other("disk full"))).is_err());
        assert!(lib.load_failed && lib.save_to(&file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "not json {");
        lib.set_aside_at(&file, || {
            assert!(file.exists(), "reset first");
            Ok(())
        })
        .unwrap();
        assert!(!lib.load_failed && !file.exists());
        // the older kept copy stays; this one goes beside it
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), "an older unreadable copy");
        assert_eq!(std::fs::read_to_string(dir.join("library.unreadable-2.json")).unwrap(), "not json {");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_move_keeps_the_library_unsaved() {
        let dir = lib_dir();
        let file = dir.join("library.json");
        std::fs::write(&file, "not json {").unwrap();
        let mut lib = Library::load_from(&file);
        std::fs::remove_file(&file).unwrap();
        assert!(lib.set_aside_at(&file, || Ok(())).is_err());
        assert!(lib.load_failed && lib.save_to(&file).is_err() && !file.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_library_holds_saves_until_the_reset() {
        let dir = lib_dir();
        let file = dir.join("library.json");
        let mut lib = Library::load_from(&file);
        assert!(lib.setup_pending && !lib.load_failed);
        assert!(lib.set_aside_at(&file, || Err(std::io::Error::other("disk full"))).is_err());
        assert!(lib.load_failed && lib.save_to(&file).is_err() && !file.exists());
        lib.set_aside_at(&file, || Ok(())).unwrap();
        assert!(!lib.load_failed && !dir.join("library.unreadable.json").exists());
        lib.save_to(&file).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_name_that_is_not_utf8_does_not_stop_saves() {
        use std::os::unix::ffi::OsStrExt;
        let dir = lib_dir();
        let file = dir.join("library.json");
        let source = Source::Local(std::ffi::OsStr::from_bytes(b"bad-\xff.mp3").into());
        let track = Track { title: "a".into(), artist: "b".into(), source, duration: None, art: None, album: None };
        Library { favorites: vec![track], ..Default::default() }.save_to(&file).unwrap();
        assert_eq!(Library::load_from(&file).favorites.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn new_playlist_id_is_16_hex() {
        let id = new_playlist_id();
        assert_eq!(id.len(), 16);
        assert!(id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
        assert_ne!(id, new_playlist_id());
    }

    #[test]
    fn old_libraries_keep_their_background_and_start_without_downloads() {
        let lib: Library = serde_json::from_str(r#"{"settings":{"background":"Aura"}}"#).unwrap();
        assert_eq!(lib.settings.background, Background::Aura);
        assert!(lib.downloads.is_empty());
        assert_eq!(Library::default().settings.background, Background::BlurredCover);
    }

    #[test]
    fn m3u_export() {
        let t = Track {
            title: "Runaway".into(),
            artist: "AURORA".into(),
            source: Source::YouTube("d_HlPboLRL8".into()),
            duration: Some(249.6),
            art: None,
            album: None,
        };
        assert_eq!(to_m3u(&[t]), "#EXTM3U\n#EXTINF:250,AURORA - Runaway\nhttps://www.youtube.com/watch?v=d_HlPboLRL8\n");
    }

    #[test]
    fn sound_settings_become_one_filter_chain() {
        let mut s = Settings { level: false, ..Default::default() };
        assert_eq!(s.audio_filter(true), None);
        s.level = true;
        assert_eq!(s.audio_filter(true).as_deref(), Some("dynaudnorm=f=100:g=5"));
        s.speed = 1.25;
        assert_eq!(s.audio_filter(true).as_deref(), Some("dynaudnorm=f=100:g=5,atempo=1.25"));
        assert_eq!(s.audio_filter(false).as_deref(), Some("dynaudnorm=f=100:g=5"), "radio plays at normal speed");
    }

    #[test]
    fn genres_match_whole_words_and_station_tags() {
        let song = |title: &str, artist: &str| Track {
            title: title.into(),
            artist: artist.into(),
            source: Source::YouTube(title.into()),
            duration: None,
            art: None,
            album: None,
        };
        let station = Track {
            title: "Deep Space".into(),
            artist: "DE · deep house, lo-fi".into(),
            source: Source::Radio("http://x".into()),
            duration: None,
            art: None,
            album: None,
        };
        assert!(in_genre(&song("Brazilian PHONK mix", "x"), "phonk"));
        assert!(!in_genre(&song("Phonky Town", "x"), "phonk"));
        assert!(in_genre(&station, "deep house") && !in_genre(&station, "lofi") && in_genre(&station, "lo-fi"));
        let mut lib = Library::default();
        lib.feedback.hidden_genres.push("phonk".into());
        assert!(lib.dismissed(&song("Sahara (Phonk)", "x")) && !lib.dismissed(&song("Runaway", "AURORA")));
    }

    #[test]
    fn pins_keep_each_group_alphabetical() {
        let mut lib = Library::default();
        for name in ["C", "A", "B", "D"] {
            lib.playlists.insert(name.into(), vec![]);
        }
        lib.pinned.extend(["D".to_string(), "B".to_string()]);
        let restored: Library = serde_json::from_str(&serde_json::to_string(&lib).unwrap()).unwrap();
        assert_eq!(restored.playlist_names(), ["B", "D", "A", "C"]);
    }

    #[test]
    fn rename_playlist_preserves_tracks_and_pin() {
        let mut lib = Library::default();
        let track = Track { title: "One".into(), artist: "Artist".into(), source: Source::YouTube("abc".into()), duration: None, art: None, album: None };
        lib.playlists.insert("Old".into(), vec![track.clone()]);
        lib.playlists.insert("Taken".into(), vec![]);
        lib.pinned.insert("Old".into());
        assert_eq!(lib.rename_playlist("Old", "   "), None);
        assert_eq!(lib.rename_playlist("Old", "Taken"), None);
        assert_eq!(lib.rename_playlist("Old", " Old "), None);
        assert_eq!(lib.rename_playlist("Old", " New Name "), Some("New Name".into()));
        assert!(!lib.playlists.contains_key("Old"));
        assert_eq!(lib.playlists["New Name"], vec![track]);
        assert!(lib.pinned.contains("New Name"));
        assert!(!lib.pinned.contains("Old"));
    }

    #[test]
    fn mute_restores_previous_volume_even_after_restart() {
        let mut lib = Library { volume: 0.37, ..Default::default() };
        lib.toggle_mute();
        assert_eq!(lib.volume, 0.0);
        let mut restored: Library = serde_json::from_str(&serde_json::to_string(&lib).unwrap()).unwrap();
        restored.toggle_mute();
        assert_eq!(restored.volume, 0.37);
    }

    #[test]
    fn recent_searches_are_newest_first_and_unique() {
        let mut list = vec![];
        for q in ["aurora", "lofi", "Aurora", "https://youtu.be/x"] {
            remember_search(&mut list, q);
        }
        assert_eq!(list, ["Aurora", "lofi"]);
        for n in 0..10 {
            remember_search(&mut list, &n.to_string());
        }
        let lib = Library { searches: list, ..Library::default() };
        let restored: Library = serde_json::from_str(&serde_json::to_string(&lib).unwrap()).unwrap();
        assert_eq!(restored.searches.len(), 12);
        assert_eq!(restored.searches.last().unwrap(), "lofi");
        assert!(!restored.setup_pending);
        assert!(!serde_json::from_str::<Library>("{}").unwrap().setup_pending);
        // libraries from before the tour don't get it
        assert!(!serde_json::from_str::<Library>("{}").unwrap().tour_pending);
    }

    #[test]
    fn forgetting_a_song_clears_its_skips() {
        let mut lib = Library::default();
        let t = Track { title: "Song".into(), artist: "Artist".into(), source: Source::YouTube("dQw4w9WgXcQ".into()), duration: None, art: None, album: None };
        lib.recent.push(t.clone());
        lib.feedback.skips.insert(t.key(), 2);
        // forget() saves to the real library file, so the part that changes memory is tested on its own
        lib.forget_in_memory(&t);
        assert!(lib.recent.is_empty());
        assert!(!lib.feedback.skips.contains_key(&t.key()));
    }

    #[test]
    fn unshuffle_keeps_edits_and_puts_the_rest_back_in_order() {
        let track = |t: &str| Track { title: t.into(), artist: String::new(), source: Source::YouTube(t.into()), duration: None, art: None, album: None };
        let titles = |v: Vec<Track>| v.into_iter().map(|t| t.title).collect::<Vec<_>>();
        let order: Vec<Track> = ["A", "B", "C", "D", "E"].map(track).to_vec();
        // B is playing; X was queued next, C was taken out, the rest is still shuffled
        let queue: Vec<Track> = ["B", "X", "D", "A", "E"].map(track).to_vec();
        assert_eq!(titles(unshuffle(&order, &queue, 0)), ["B", "X", "A", "D", "E"]);
        // what has played stays where it was
        let queue: Vec<Track> = ["E", "B", "A"].map(track).to_vec();
        assert_eq!(titles(unshuffle(&order, &queue, 0)), ["E", "A", "B"]);
    }

    #[test]
    fn unhearting_and_hiding_dismiss() {
        let mut lib = Library::default();
        let song = |title: &str, artist: &str| Track {
            title: title.into(),
            artist: artist.into(),
            source: Source::YouTube(title.into()),
            duration: None,
            art: None,
            album: None,
        };
        // toggle_fav and hide save to disk, so set the feedback directly
        let s = song("NEW SAMARA - YA 7OUMA", "Samara Officiel");
        lib.feedback.unliked.push(s.clone());
        assert!(lib.dismissed(&s));
        lib.feedback.hidden_artists.push(artist_key("Samara Officiel"));
        assert_eq!(artist_key("Samara Officiel"), "samara");
        assert_eq!(artist_key("Official Arctic Monkeys"), "arctic monkeys");
        assert!(lib.dismissed(&song("Samara - Yammi", "7clouds")), "artist named in a lyric channel's title");
        assert!(!lib.dismissed(&song("Lana Del Rey - Video Games", "Lana Del Rey")));
        lib.feedback.hidden_artists.push(artist_key("Billie Eilish"));
        assert!(lib.dismissed(&song("lovely - billie eilish ft. khalid (slowed n reverb)", "starclouds")), "song - artist titles");
        assert!(!by_artist(&song("Samaradise - X", "Other"), "samara"), "word boundary");
    }

    #[test]
    fn hiding_an_artist_keeps_songs_whose_titles_only_start_alike() {
        let song = |title: &str, artist: &str| Track {
            title: title.into(),
            artist: artist.into(),
            source: Source::YouTube(title.into()),
            duration: None,
            art: None,
            album: None,
        };
        assert!(!by_artist(&song("Blue Monday", "New Order"), "blue"));
        assert!(!by_artist(&song("Blue Bayou", "Roy Orbison"), "blue"));
        assert!(by_artist(&song("Blue - Lottery", "Other"), "blue"), "artist in front of a dash");
        assert!(by_artist(&song("Lottery", "Blue"), "blue"), "artist field");
        for t in ["Blue ft. Elton John - Sorry", "Blue & Elton John - Sorry", "Blue, Elton John – Sorry", "Blue: Sorry", "Elton John ft. Blue - Sorry"] {
            assert!(by_artist(&song(t, "Other"), "blue"), "{t}");
        }
        assert!(!by_artist(&song("Blue Monday - New Order", "Other"), "blue"));
    }

    #[test]
    fn shortcuts_move_conflicts_and_default_missing_fields() {
        let mut s = Shortcuts::default();
        assert!(s.is_default());
        assert_eq!(s.label(Action::Search), format!("{CTRL} K"));
        assert_eq!(s.label(Action::SeekBack), "←");
        assert_eq!(s.label(Action::Help), "?");
        assert!(!s.uses_plain_key("Slash"));

        assert_eq!(s.set(Action::Lyrics, Some(Binding::plain("M"))), Some(Action::Mute));
        assert_eq!(s.get(Action::Mute), None);
        assert_eq!(s.label(Action::Lyrics), "M");
        assert!(!s.is_default());

        assert_eq!(s.reset(Action::Mute), Some(Action::Lyrics));
        assert_eq!(s.get(Action::Lyrics), None);
        assert_eq!(s.label(Action::Mute), "M");

        let partial: Shortcuts = serde_json::from_str(r#"{"mute":{"ctrl":true,"alt":false,"shift":true,"key":"M"}}"#).unwrap();
        assert_eq!(partial.label(Action::Mute), format!("{CTRL} Shift M"));
        assert_eq!(partial.label(Action::PlayPause), "Space");
        assert_eq!(serde_json::from_str::<Settings>("{}").unwrap().shortcuts, Shortcuts::default());

        let mut q = Binding::plain("Questionmark");
        assert!(q.matches_mods(false, false, true));
        assert!(q.matches_mods(false, false, false));
        q.ctrl = true;
        assert!(!q.matches_mods(false, false, true));
        assert_eq!(q.label(), format!("{CTRL} ?"));
    }

    #[test]
    fn custom_eq_import_and_queue_default() {
        // what the old equalizer saved
        let old = r#"{"settings":{"eq":"Custom","eq_bands":[3.0,0.0,-2.5,4.0,0.0]}}"#;
        let mut s = serde_json::from_str::<Library>(old).unwrap().settings;
        assert!(s.eq_heard());
        assert_eq!((s.gains()[0], s.eq_said().as_str()), (3.0, "Custom"));
        s.turn_eq(false);
        assert!(!s.eq_heard() && s.eq_said().is_empty());
        s.turn_eq(true);
        assert_eq!(s.gains()[0], 3.0, "it comes back as it was");
        s.eq = Eq::Bass;
        assert_eq!(s.eq_said(), "Bass");

        // every output has its own; the first one takes what was there
        s.eq_goes_to("Speakers");
        assert_eq!(s.eq_said(), "Bass");
        s.headphones = Some(serde_json::from_str(r#"{"name":"Pair","by":"x","filters":[]}"#).unwrap());
        s.eq_goes_to("Headphones");
        assert_eq!(s.eq_said(), "Bass", "a new one keeps the curve, not the other's correction");
        s.set_gains(crate::eq::preset("Vocal"));
        s.eq_goes_to("Speakers");
        assert_eq!(s.eq_said(), "Bass · Pair");
        s.turn_eq(false);
        s.eq_goes_to("Headphones");
        assert_eq!(s.eq_said(), "Vocal");
        s.eq_goes_to("Speakers");
        assert!(!s.eq_on() && s.headphones.is_some());

        let yt = Track {
            title: "Song".into(),
            artist: "Artist".into(),
            source: Source::YouTube("dQw4w9WgXcQ".into()),
            duration: Some(212.0),
            art: None,
            album: None,
        };
        let parsed = from_m3u(&to_m3u(std::slice::from_ref(&yt)));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].source, yt.source);
        assert_eq!(parsed[0].title, "Song");
        assert_eq!(parsed[0].artist, "Artist");

        let links = from_m3u(
            "https://stream.example.net/live?dev=ABCDEFGHIJK\nhttps://www.youtube.com/watch?feature=share&v=dQw4w9WgXcQ\nhttps://youtu.be/dQw4w9WgXcQ?t=3\n",
        );
        assert!(matches!(links[0].source, Source::Radio(_)), "a station's dev= is not a video");
        assert_eq!(links[1].source, Source::YouTube("dQw4w9WgXcQ".into()));
        assert_eq!(links[2].source, Source::YouTube("dQw4w9WgXcQ".into()));

        let csv = "Track Name,Artist Name(s),Duration (ms)\n\"Hello, World\",\"A;B\",180000\n";
        assert_eq!(from_spotify_csv(csv), vec![("Hello, World".into(), "A, B".into(), Some(180.0))]);

        assert_eq!(serde_json::from_str::<Library>("{}").unwrap().queue, vec![]);
    }

    #[test]
    fn starting_over_keeps_settings_and_videos() {
        let song = from_m3u("https://youtu.be/dQw4w9WgXcQ").remove(0);
        let mut lib = Library { favorites: vec![song.clone()], recent: vec![song.clone()], music_dir: "/mnt/sdb".into(), ..Default::default() };
        lib.playlists.insert("Mine".into(), vec![song]);
        lib.disliked.push("video".into());
        lib.feedback.hidden_genres.push("trap".into());
        lib.feedback.hidden_channels.push("channel".into());
        lib.settings.close_to_tray = !lib.settings.close_to_tray;
        let settings = serde_json::to_string(&lib.settings).unwrap();
        lib.reset_music();
        assert!(lib.favorites.is_empty() && lib.recent.is_empty() && lib.playlists.is_empty() && lib.feedback.hidden_genres.is_empty());
        assert_eq!((lib.music_dir.as_str(), lib.disliked.len(), lib.feedback.hidden_channels.len()), ("/mnt/sdb", 1, 1));
        assert_eq!(serde_json::to_string(&lib.settings).unwrap(), settings);
    }

    #[test]
    fn a_length_is_learned_once_and_everywhere() {
        let song =
            |id: &str, duration| Track { title: "a".into(), artist: String::new(), source: Source::YouTube(id.into()), duration, art: None, album: None };
        let mut lib = Library { favorites: vec![song("a", None), song("b", None)], recent: vec![song("a", Some(9.0))], ..Default::default() };
        lib.playlists.insert("Mine".into(), vec![song("a", None)]);
        assert_eq!(lib.without_length().into_iter().collect::<Vec<_>>(), ["a", "b"]);
        assert!(lib.learn_lengths(&HashMap::from([("y:a".into(), 60.0)])));
        assert!(!lib.learn_lengths(&HashMap::from([("y:a".into(), 70.0)])));
        assert_eq!((lib.favorites[0].duration, lib.favorites[1].duration, lib.recent[0].duration), (Some(60.0), None, Some(9.0)));
        assert_eq!(lib.playlists["Mine"][0].duration, Some(60.0));
    }

    #[test]
    fn fancy_letters_become_ascii() {
        assert_eq!(plain_text("𝘴𝘭𝘰𝘸𝘦𝘥 + 𝐁𝐎𝐋𝐃 𝟐"), "slowed + BOLD 2");
        assert_eq!(plain_text("\u{2764}\u{fe0f} \u{1f44d}\u{1f3fd}"), "\u{2764} \u{1f44d}");
        assert_eq!(plain_text("ʏ ᴀ ᴇ ꜱ ꜱ ɪ ꜰ ʏ · Ｌｏｆｉ x"), "Y A E S S I F Y · Lofi x");
    }
}
