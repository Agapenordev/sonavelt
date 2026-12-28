//! Home page recommendations, modeled on how YouTube builds a home feed.
//!
//! 1. Interests. Your listening splits into separate interests instead of one blended taste:
//!    the songs you play (labeled by their style, e.g. "Slowed + reverb") and the genre families
//!    of the stations you play (Dance & electronic, Chill & ambient, ...). Each is weighted by
//!    listening time, with play counts standing in where time hasn't been recorded yet.
//! 2. Seeds per interest. Songs qualify only if you favorited them, put them in a playlist or
//!    really listened (skips subtracted); un-hearted and hidden songs never count. Genre
//!    interests are seeded with songs your own stations played: the ones heard while you
//!    listened, plus what those stations are playing right now, looked up on YouTube.
//! 3. Candidates: YouTube's own Mix for every seed, fetched in parallel, first 15 songs only
//!    (after that YouTube drifts toward generic hits).
//! 4. Ranking within each interest: songs several strong seeds agree on come first, earlier
//!    positions count more. Songs you know, hid or un-hearted are dropped, blocked artists too;
//!    artists of un-hearted songs are pushed down; picks you were shown but never played fade
//!    each time, artist by artist; at most two songs per artist.
//! 5. Shelves: Made for you mixes every interest by weight, then one shelf per interest.
//!
//! Results are cached, so Home opens instantly and refreshes in the background.

use crate::library::{Library, Source, Track, artist_key, by_artist, in_genre};
use crate::sources;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

const SONG_SEEDS: usize = 5;
const GENRE_SEEDS: usize = 3;
const MIX_LEN: usize = 15;
/// Seconds one play stands for in older history, recorded before listening time was.
const PLAY_SECS: f64 = 180.0;
/// A station needs this much listening before its genre becomes an interest.
const STATION_SECS: f64 = 300.0;

/// Genre families: radio-browser tags that belong together.
const FAMILIES: &[(&str, &[&str])] = &[
    (
        "Dance & electronic",
        &[
            "dance",
            "electronic",
            "electronica",
            "electro",
            "house",
            "deep house",
            "edm",
            "techno",
            "trance",
            "bass",
            "club",
            "mashup",
            "#mashup",
            "remix",
            "dj",
        ],
    ),
    (
        "Chill & ambient",
        &["chillout", "chill", "ambient", "downtempo", "lounge", "sensual vocals", "beach music", "atmospheric", "relax", "relaxing", "easy listening"],
    ),
    ("Lofi", &["lofi", "lo-fi", "lofi hip hop", "study", "beats"]),
    ("Jazz", &["jazz", "smooth jazz", "swing", "bossa nova", "soul"]),
    ("Hip hop", &["hiphop", "hip-hop", "hip hop", "rap", "trap", "rnb", "r&b"]),
    ("Rock", &["rock", "alternative", "indie", "metal", "punk", "grunge"]),
    ("Synthwave", &["synthwave", "retrowave", "darksynth", "chillsynth", "outrun", "80s"]),
    ("Classical", &["classical", "orchestra", "piano", "baroque", "opera"]),
];

#[derive(Clone, Serialize, Deserialize)]
pub struct Shelf {
    pub title: String,
    pub subtitle: String,
    pub tracks: Vec<Track>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Home {
    pub made_at: u64,
    pub shelves: Vec<Shelf>,
    /// Built from your listening (false: the starter page for a new library).
    #[serde(default)]
    pub seeded: bool,
    /// Why each pick is there, by track key ("Because you play Runaway").
    #[serde(default)]
    pub why: HashMap<String, String>,
    /// Playlists made for you, to play or save to your library.
    #[serde(default)]
    pub mixes: Vec<Shelf>,
}

struct Interest {
    title: String,
    subtitle: String,
    /// Share of your listening, 0..1.
    weight: f64,
    /// Seeds with their strength (0.5 to 1).
    seeds: Vec<(Track, f64)>,
    /// Genre interests: songs heard on these stations ("Artist - Song"), newest first.
    songs: Vec<String>,
    /// Genre interests: stream URLs of your stations, most listened first.
    stations: Vec<String>,
}

/// What the recommender needs from the library, copied so it can run on a worker thread.
pub struct Taste {
    interests: Vec<Interest>,
    /// Songs never to recommend: already yours, hidden or un-hearted.
    known: HashSet<String>,
    /// The same, as `song` keys: another upload of a song you know is not new.
    known_songs: HashSet<String>,
    /// Your songs are slowed or sped-up versions, so those versions are welcome in picks.
    variants: bool,
    /// Artists you asked not to see.
    blocked: Vec<String>,
    /// Genres you blocked.
    genres: Vec<String>,
    /// Artists of songs you un-hearted: still possible, but pushed down.
    cooled: Vec<String>,
    /// Times each pick was shown on Home.
    shown: HashMap<String, u32>,
    /// Evidence across songs by the same artist, including early skips.
    affinity: HashMap<String, f64>,
    radio_tag: Option<String>,
    /// Writing systems of the songs you have (see `scripts`).
    scripts: HashSet<&'static str>,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn cache_path() -> std::path::PathBuf {
    // v5: picks carry their reasons; older caches have none
    dirs::cache_dir().unwrap_or_default().join("sonavelt").join("home-v6.json")
}

impl Home {
    pub fn load() -> Self {
        std::fs::read_to_string(cache_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let p = cache_path();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, serde_json::to_vec(self).unwrap());
    }

    pub fn stale(&self) -> bool {
        // made offline it has stations only
        !self.has_songs() || !self.newer_than(if self.seeded { 3 * 3600 } else { 30 * 60 })
    }

    pub fn has_songs(&self) -> bool {
        self.shelves.iter().flat_map(|s| &s.tracks).any(|t| !t.is_radio())
    }

    pub fn newer_than(&self, secs: u64) -> bool {
        now_secs().saturating_sub(self.made_at) < secs
    }
}

/// A song's name short enough for a playlist title: "1986 - Lost in Lights – Vaporwave Night Drive" -> "1986 - Lost in Lights".
fn radio_name(t: &Track) -> String {
    let cut = [" // ", " | ", " – ", " (", " ["].iter().filter_map(|sep| t.title.find(sep)).min().unwrap_or(t.title.len());
    let name = t.title[..cut].trim();
    if name.chars().count() > 32 { format!("{}…", name.chars().take(31).collect::<String>().trim_end()) } else { name.to_string() }
}

/// Who a song is really by, for "one per artist" rules: the "Artist - Song" part of the title
/// when there is one (reupload and lyric channels hide the artist), else the channel.
fn who(t: &Track) -> String {
    match t.title.split_once(" - ") {
        Some((a, _)) if !a.trim().is_empty() && a.len() < 40 => artist_key(a),
        _ => artist_key(&t.artist),
    }
}

/// Words in titles that name an upload, not a song.
const NOISE: &[&str] = &["official", "video", "audio", "lyrics", "lyric", "visualizer", "hd", "4k", "mv", "slowed", "reverb", "nightcore", "8d"];

/// One key for every upload of a song: the artist and the title without "(Official Video)",
/// "[Lyrics]" or "slowed + reverb".
pub(crate) fn song(t: &Track) -> String {
    let mut depth = 0;
    let bare: String = t
        .title
        .chars()
        .filter(|&c| match c {
            '(' | '[' => {
                depth += 1;
                false
            }
            ')' | ']' => {
                depth -= 1;
                false
            }
            _ => depth <= 0,
        })
        .collect();
    let name = bare.split_once(" - ").map_or(bare.as_str(), |(_, s)| s).to_lowercase().replace("sped up", "");
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !NOISE.contains(w)).collect();
    format!("{}|{}", who(t), words.join(" "))
}

/// Words that mark an upload as something other than a song: pranks, vlogs, podcasts...
const NOT_MUSIC: &[&str] = &[
    "prank",
    "pranks",
    "vlog",
    "reaction",
    "reacts",
    "podcast",
    "episode",
    "interview",
    "trailer",
    "gameplay",
    "tutorial",
    "unboxing",
    "challenge",
    "comedy",
    "funny",
    "shorts",
    "news",
    "asmr",
    "review",
    "documentary",
    "movie",
    "sermon",
    "skit",
];

/// A song, not a clip that a Mix or search drifted into.
fn music(t: &Track) -> bool {
    let text = format!("{} {}", t.title, t.artist).to_lowercase();
    !text.split(|c: char| !c.is_alphanumeric()).any(|w| NOT_MUSIC.contains(&w))
}

/// The non-Latin writing systems a text uses.
fn scripts(s: &str) -> HashSet<&'static str> {
    s.chars()
        .filter_map(|c| match c as u32 {
            0x0370..=0x03FF => Some("greek"),
            0x0400..=0x052F => Some("cyrillic"),
            0x0590..=0x05FF => Some("hebrew"),
            0x0600..=0x06FF | 0x0750..=0x077F => Some("arabic"),
            0x0900..=0x0DFF => Some("indic"),
            0x0E00..=0x0E7F => Some("thai"),
            0x1100..=0x11FF | 0xAC00..=0xD7AF => Some("korean"),
            0x3040..=0x30FF => Some("japanese"),
            0x4E00..=0x9FFF => Some("chinese"),
            _ => None,
        })
        .collect()
}

/// Written in a script none of your songs use: a language you don't listen to.
fn foreign(t: &Track, taste: &Taste) -> bool {
    scripts(&format!("{} {}", t.title, t.artist)).iter().any(|s| !taste.scripts.contains(s))
}

/// Slowed, sped-up and other remakes of a song.
fn variant(t: &Track) -> bool {
    let title = t.title.to_lowercase();
    ["slowed", "reverb", "sped up", "nightcore", "8d", "karaoke", "instrumental"].iter().any(|w| title.contains(w))
}

/// Seconds you really listened. Older history has only play counts, and back then a play was
/// counted on start, so one or two plays may have been a quick test: those count from three up.
fn listened(lib: &Library, t: &Track) -> f64 {
    match lib.listened.get(&t.key()) {
        Some(secs) => *secs,
        None => match *lib.plays.get(&t.key()).unwrap_or(&0) {
            n if n >= 3 => n as f64 * PLAY_SECS,
            _ => 0.0,
        },
    }
}

/// Name a song interest after the style its seeds share, the way YouTube labels a mix.
fn style_of(seeds: &[(Track, f64)]) -> &'static str {
    let share = |words: &[&str]| seeds.iter().filter(|(t, _)| words.iter().any(|w| t.title.to_lowercase().contains(w))).count() * 2 > seeds.len();
    if share(&["slowed", "reverb"]) {
        "Slowed + reverb"
    } else if share(&["sped up", "nightcore"]) {
        "Sped up"
    } else if share(&["lofi", "lo-fi"]) {
        "Lofi"
    } else if share(&["remix", "mashup"]) {
        "Remixes"
    } else {
        "Like what you play"
    }
}

pub fn taste(lib: &Library) -> Taste {
    let fb = &lib.feedback;
    let in_playlist: HashSet<String> = lib.playlists.values().flatten().map(Track::key).collect();

    // songs: what counts is how much you listened, like watch time on YouTube. Starting a song
    // (to test it, by accident) says nothing; recency only scales real listening.
    let mut recency: HashMap<String, (Track, f64)> = HashMap::new();
    for (i, t) in lib.recent.iter().enumerate() {
        recency.entry(t.key()).or_insert_with(|| (t.clone(), 0.9f64.powi(i as i32)));
    }
    for t in lib.favorites.iter().chain(lib.playlists.values().flatten()) {
        recency.entry(t.key()).or_insert_with(|| (t.clone(), 0.0));
    }
    let mut affinity = HashMap::<String, f64>::new();
    let mut songs: Vec<(Track, f64)> = recency
        .into_values()
        .filter(|(t, _)| !t.is_radio() && !lib.dismissed(t))
        .filter_map(|(t, recent)| {
            let len = t.duration.unwrap_or(200.0).max(60.0);
            let skips = *fb.skips.get(&t.key()).unwrap_or(&0) as f64;
            let listens = listened(lib, &t) / len;
            let (fav, pl) = (lib.is_fav(&t), in_playlist.contains(&t.key()));
            // A bulk playlist import is weaker evidence than replaying or hearting a song.
            let signal = (1.0 + listens).ln() + if fav { 1.5 } else { 0.0 } - 0.7 * skips;
            if fav || listens >= 0.5 || skips > 0.0 {
                *affinity.entry(who(&t)).or_default() += signal.clamp(-2.0, 2.0);
            }
            let score = 2.0 * signal.max(0.0) * (0.6 + 0.4 * recent) + if pl { 0.5 } else { 0.0 };
            (fav || (skips == 0.0 && pl) || listens - skips >= 0.6).then_some((t, score.max(0.1)))
        })
        .collect();
    songs.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.title.cmp(&b.0.title)));
    let mut artists = HashSet::new();
    // Reserve one slot for a recent strong listen so old favorites can't freeze the feed.
    let recent = lib
        .recent
        .iter()
        .take(5)
        .find_map(|t| songs.iter().find(|(s, _)| s.source == t.source && listened(lib, s) >= 0.6 * s.duration.unwrap_or(200.0)).cloned());
    let mut picked: Vec<(Track, f64)> = songs.into_iter().filter(|(t, _)| artists.insert(who(t))).take(SONG_SEEDS).collect();
    if let Some((t, score)) = recent
        && !artists.contains(&who(&t))
    {
        picked.truncate(SONG_SEEDS - 1);
        picked.push((t, score));
    }
    let top = picked.first().map_or(1.0, |(_, s)| *s);
    let song_seeds: Vec<(Track, f64)> = picked.into_iter().map(|(t, s)| (t, 0.5 + 0.5 * s / top)).collect();
    let song_time: f64 = song_seeds.iter().map(|(t, _)| listened(lib, t).max(PLAY_SECS)).sum();

    // stations: listening time per genre family, from their radio-browser tags
    let mut family_time = vec![0.0; FAMILIES.len()];
    let mut family_stations: Vec<Vec<(f64, Track)>> = vec![vec![]; FAMILIES.len()];
    let mut tag_time: HashMap<String, f64> = HashMap::new();
    let mut seen_stations = HashSet::new();
    for t in lib.recent.iter().chain(&lib.favorites).filter(|t| t.is_radio() && !lib.dismissed(t) && seen_stations.insert(t.key())) {
        let secs = listened(lib, t);
        if secs < STATION_SECS {
            continue; // tuned in for a moment: not an interest
        }
        let Some((_, list)) = t.artist.rsplit_once(" · ") else { continue };
        let tags: Vec<String> = list.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
        for tag in &tags {
            *tag_time.entry(tag.clone()).or_default() += secs;
        }
        for (f, (_, family_tags)) in FAMILIES.iter().enumerate() {
            if tags.iter().any(|tag| family_tags.contains(&tag.as_str())) {
                family_time[f] += secs;
                family_stations[f].push((secs, t.clone()));
            }
        }
    }

    let mut interests = vec![];
    if !song_seeds.is_empty() {
        let lead = &song_seeds[0].0;
        interests.push(Interest {
            title: style_of(&song_seeds).into(),
            subtitle: format!("Because you play {}", lead.title.split(" (").next().unwrap_or(&lead.title)),
            weight: song_time,
            seeds: song_seeds,
            songs: vec![],
            stations: vec![],
        });
    }
    for (f, (name, _)) in FAMILIES.iter().enumerate() {
        if family_time[f] > 0.0 {
            let mut stations = std::mem::take(&mut family_stations[f]);
            stations.sort_by(|a, b| b.0.total_cmp(&a.0));
            let keys: HashSet<String> = stations.iter().map(|(_, t)| t.key()).collect();
            let mut seen = HashSet::new();
            let songs =
                lib.radio_songs.iter().filter(|(k, s)| keys.contains(k) && seen.insert(s.to_lowercase())).map(|(_, s)| s.clone()).take(GENRE_SEEDS).collect();
            let stations = stations
                .into_iter()
                .filter_map(|(_, t)| match t.source {
                    Source::Radio(url) => Some(url),
                    _ => None,
                })
                .take(GENRE_SEEDS)
                .collect();
            interests.push(Interest {
                title: (*name).into(),
                subtitle: format!("From the songs on your {} stations", name.to_lowercase()),
                weight: family_time[f],
                seeds: vec![],
                songs,
                stations,
            });
        }
    }
    interests.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    interests.truncate(4);
    let total: f64 = interests.iter().map(|i| i.weight).sum();
    for i in &mut interests {
        i.weight /= total.max(1.0);
    }

    let known: HashSet<String> = lib
        .recent
        .iter()
        .chain(&lib.favorites)
        .chain(lib.playlists.values().flatten())
        .chain(&fb.unliked)
        .map(Track::key)
        .chain(fb.hidden.iter().cloned())
        .collect();
    let loved: HashSet<String> = lib.favorites.iter().map(|t| artist_key(&t.artist)).collect();
    let cooled = fb.unliked.iter().map(|t| artist_key(&t.artist)).filter(|a| !loved.contains(a)).collect();
    let known_songs = lib.recent.iter().chain(&lib.favorites).chain(lib.playlists.values().flatten()).chain(&fb.unliked).map(song).collect();
    let variants = interests.first().is_some_and(|i| matches!(i.title.as_str(), "Slowed + reverb" | "Sped up"));
    let scripts =
        lib.recent.iter().chain(&lib.favorites).chain(lib.playlists.values().flatten()).flat_map(|t| scripts(&format!("{} {}", t.title, t.artist))).collect();
    let radio_tag = tag_time.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))).map(|(t, _)| t);
    Taste {
        interests,
        known,
        known_songs,
        variants,
        blocked: fb.hidden_artists.clone(),
        genres: fb.hidden_genres.clone(),
        cooled,
        shown: fb.impressions.clone(),
        affinity,
        radio_tag,
        scripts,
    }
}

/// Songs only, no hour-long compilations or 20-second clips.
fn song_length(t: &Track) -> bool {
    t.duration.is_some_and(|d| (60.0..=600.0).contains(&d))
}

/// Combine one interest's weighted mixes into a ranked list of new songs, each with the reason
/// it was picked (the seed that pointed to it most strongly).
fn rank(mixes: &[(f64, String, Vec<Track>)], taste: &Taste) -> Vec<(Track, String)> {
    // unfamiliar artists: the most times any of their songs was shown to you without a play
    let mut artist_shown: HashMap<String, u32> = HashMap::new();
    for t in mixes.iter().flat_map(|(_, _, m)| m) {
        let a = who(t);
        if taste.affinity.get(&a).is_none_or(|v| *v <= 0.0) {
            let n = artist_shown.entry(a).or_default();
            *n = (*n).max(*taste.shown.get(&t.key()).unwrap_or(&0));
        }
    }

    // Count each seed once per song, preferring the original upload.
    let mut score: HashMap<String, (Track, f64)> = HashMap::new();
    let mut why: HashMap<String, (f64, &str)> = HashMap::new();
    let better = |t: &Track| (artist_key(&t.artist) == who(t), !variant(t));
    for (weight, reason, mix) in mixes {
        let mut votes = HashMap::new();
        for (pos, t) in mix.iter().take(MIX_LEN).enumerate() {
            let key = song(t);
            if taste.known.contains(&t.key())
                || taste.known_songs.contains(&key)
                || !song_length(t)
                || !music(t)
                || foreign(t, taste)
                || taste.blocked.iter().any(|a| by_artist(t, a))
                || taste.genres.iter().any(|g| in_genre(t, g))
            {
                continue;
            }
            let cooled = if taste.cooled.iter().any(|a| by_artist(t, a)) { 0.3 } else { 1.0 };
            // shown and passed over: the song fades fast, an unfamiliar artist a little slower
            let ignored = 0.6f64.powi(*taste.shown.get(&t.key()).unwrap_or(&0) as i32) * 0.8f64.powi(*artist_shown.get(&who(t)).unwrap_or(&0) as i32);
            let remake = if variant(t) && !taste.variants { 0.4 } else { 1.0 };
            let affinity = taste.affinity.get(&who(t)).copied().unwrap_or_default();
            let s = weight * cooled * ignored * remake * (1.0 + 0.3 * affinity.clamp(-2.5, 3.0)) / (1.0 + 0.12 * pos as f64);
            let entry = score.entry(key.clone()).or_insert_with(|| (t.clone(), 0.0));
            if better(t) > better(&entry.0) {
                entry.0 = t.clone();
            }
            let previous = votes.entry(key.clone()).or_insert(0.0);
            if s > *previous {
                entry.1 += s - *previous;
                *previous = s;
            }
            let best = why.entry(key).or_insert((0.0, reason));
            if s > best.0 {
                *best = (s, reason);
            }
        }
    }
    let mut ranked: Vec<(Track, f64)> = score.into_values().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.title.cmp(&b.0.title)));
    // Keep room for discovery even when one artist has a strong lead.
    let mut per_artist: HashMap<String, usize> = HashMap::new();
    ranked
        .into_iter()
        .filter(|(t, _)| {
            let a = who(t);
            let cap = if taste.affinity.get(&a).is_some_and(|v| *v < 1.0) { 1 } else { 2 };
            let n = per_artist.entry(a).or_default();
            *n += 1;
            *n <= cap
        })
        .map(|(t, _)| {
            let reason = why.get(&song(&t)).map_or("", |(_, r)| r).to_string();
            (t, reason)
        })
        .take(28)
        .collect()
}

/// Made for you: picks from every interest in proportion to its weight, interleaved.
fn blend(ranked: &[(f64, Vec<Track>)], n: usize) -> Vec<Track> {
    let mut quotas: Vec<usize> = ranked.iter().map(|(w, _)| ((w * n as f64).round() as usize).max(2)).collect();
    let mut cursors = vec![0; ranked.len()];
    let (mut out, mut seen) = (vec![], HashSet::new());
    while out.len() < n && quotas.iter().any(|&q| q > 0) {
        for (i, (_, list)) in ranked.iter().enumerate() {
            if quotas[i] == 0 {
                continue;
            }
            match list[cursors[i]..].iter().position(|t| !seen.contains(&song(t))) {
                Some(skip) => {
                    let t = &list[cursors[i] + skip];
                    cursors[i] += skip + 1;
                    seen.insert(song(t));
                    out.push(t.clone());
                    quotas[i] -= 1;
                }
                None => quotas[i] = 0,
            }
        }
    }
    out.truncate(n);
    out
}

/// Build the Home shelves. Blocking and networked: run it on a worker thread.
pub fn build(taste: Taste) -> Home {
    let mut shelves = Vec::new();
    let mut home_why = HashMap::new();
    let mut mixes = Vec::new();
    let seeded = !taste.interests.is_empty();
    if !seeded {
        // nothing to go on yet: something to start with
        // "top hits" finds hour-long chart mixes; asking for official audio finds the songs themselves
        if let Ok(popular) = sources::youtube_search("popular songs official audio", 20) {
            let ok = |t: &Track| {
                song_length(t)
                    && music(t)
                    && !foreign(t, &taste)
                    && !taste.blocked.iter().any(|a| by_artist(t, a))
                    && !taste.genres.iter().any(|g| in_genre(t, g))
            };
            let tracks: Vec<Track> = popular.into_iter().filter(ok).collect();
            // a radio of each of the two biggest, so a new library has more than a handful to try
            let radios: Vec<Shelf> = std::thread::scope(|s| {
                let jobs: Vec<_> = tracks
                    .iter()
                    .take(2)
                    .map(|seed| {
                        s.spawn(move || Shelf {
                            title: format!("{} radio", radio_name(seed)),
                            subtitle: format!("Songs like {}", radio_name(seed)),
                            tracks: mix_for(seed, MIX_LEN).into_iter().filter(|t| ok(t) && t.key() != seed.key()).collect(),
                        })
                    })
                    .collect();
                jobs.into_iter().filter_map(|j| j.join().ok()).filter(|r| r.tracks.len() >= 8).collect()
            });
            shelves.push(Shelf {
                title: "Popular right now".into(),
                subtitle: "Heart a few songs or listen a while and this page learns your taste".into(),
                tracks,
            });
            shelves.extend(radios);
        }
    } else {
        // Fetch interests in parallel, one mix at a time per interest.
        // per interest: its weight, its ranked picks with reasons, and its song radios
        type Picked = (f64, Vec<(Track, String)>, Vec<Shelf>);
        let ranked: Vec<Picked> = std::thread::scope(|s| {
            let jobs: Vec<_> = taste
                .interests
                .iter()
                .map(|interest| {
                    let taste = &taste;
                    s.spawn(move || {
                        let short = |t: &Track| t.title.split(" (").next().unwrap_or(&t.title).trim().to_string();
                        let mut seeds: Vec<(Track, f64, String)> =
                            interest.seeds.iter().map(|(t, w)| (t.clone(), *w, format!("Because you play {}", short(t)))).collect();
                        if !interest.stations.is_empty() {
                            let family = interest.title.to_lowercase();
                            seeds.extend(station_seeds(interest).into_iter().map(|t| {
                                let reason = format!("Because your {family} stations played {}", short(&t));
                                (t, 0.8, reason)
                            }));
                        }
                        // Each extraction starts yt-dlp. Keep slots free for playback and searches.
                        let mixes: Vec<_> = seeds.into_iter().map(|(t, w, why)| (w, why, mix_for(&t, MIX_LEN))).collect();
                        // a radio of each of your top songs: its own mix, cleaned like every pick
                        let radios = interest
                            .seeds
                            .iter()
                            .take(3)
                            .zip(&mixes)
                            .filter_map(|((seed, _), (_, _, mix))| {
                                let tracks: Vec<Track> = rank(&[(1.0, String::new(), mix.clone())], taste).into_iter().map(|(t, _)| t).collect();
                                (tracks.len() >= 8).then(|| Shelf {
                                    title: format!("{} radio", radio_name(seed)),
                                    subtitle: format!("Songs like {} by {}", short(seed), seed.artist),
                                    tracks,
                                })
                            })
                            .collect();
                        (interest.weight, rank(&mixes, taste), radios)
                    })
                })
                .collect();
            jobs.into_iter().map(|j| j.join().unwrap_or_default()).collect()
        });

        let why: HashMap<String, String> = ranked.iter().flat_map(|(_, l, _)| l).filter(|(_, r)| !r.is_empty()).map(|(t, r)| (t.key(), r.clone())).collect();
        let (ranked, radios): (Vec<_>, Vec<_>) = ranked.into_iter().map(|(w, l, r)| ((w, l.into_iter().map(|(t, _)| t).collect::<Vec<_>>()), r)).unzip();
        home_why = why;
        let made = blend(&ranked, 16);
        let mut used: HashSet<String> = made.iter().map(song).collect();
        if !made.is_empty() {
            shelves.push(Shelf { title: "Made for you".into(), subtitle: "A mix of everything you listen to".into(), tracks: made });
        }
        // playlists: one per interest, holding all its picks, then the song radios
        for (interest, (_, list)) in taste.interests.iter().zip(&ranked) {
            if list.len() >= 10 {
                let title = if interest.title == "Like what you play" { "Your mix".to_string() } else { format!("{} mix", interest.title) };
                mixes.push(Shelf { title, subtitle: interest.subtitle.clone(), tracks: list.clone() });
            }
        }
        mixes.extend(radios.into_iter().flatten());
        for (interest, (_, list)) in taste.interests.iter().zip(&ranked) {
            let rest: Vec<Track> = list.iter().filter(|t| used.insert(song(t))).take(12).cloned().collect();
            if rest.len() >= 6 {
                shelves.push(Shelf { title: interest.title.clone(), subtitle: interest.subtitle.clone(), tracks: rest });
            }
        }
    }
    let stations = taste.radio_tag.as_ref().and_then(|tag| {
        let found = sources::radio_search(tag, true).ok()?;
        Some(Shelf { title: "Stations".into(), subtitle: format!("Because you listen to {tag}"), tracks: found.into_iter().take(12).collect() })
    });
    shelves.push(stations.unwrap_or_else(|| Shelf {
        title: "Stations to try".into(),
        subtitle: "Hand-picked internet radio".into(),
        tracks: sources::curated_radios(),
    }));
    Home { made_at: now_secs(), shelves, seeded, why: home_why, mixes }
}

/// Seed songs for a genre interest: songs heard on its stations, topped up with what those
/// stations are playing right now, each looked up on YouTube.
fn station_seeds(interest: &Interest) -> Vec<Track> {
    let mut titles = interest.songs.clone();
    if titles.len() < GENRE_SEEDS {
        let live: Vec<String> = std::thread::scope(|s| {
            let jobs: Vec<_> = interest.stations.iter().map(|url| s.spawn(move || sources::radio_now(url))).collect();
            jobs.into_iter().filter_map(|j| j.join().ok().flatten()).collect()
        });
        for t in live {
            if !titles.iter().any(|x| x.eq_ignore_ascii_case(&t)) {
                titles.push(t);
            }
        }
    }
    std::thread::scope(|s| {
        let jobs: Vec<_> = titles
            .iter()
            .take(GENRE_SEEDS)
            .map(|title| s.spawn(move || sources::youtube_search(title, 3).ok()?.into_iter().find(|t| song_length(t) && music(t))))
            .collect();
        jobs.into_iter().filter_map(|j| j.join().ok().flatten()).collect()
    })
}

/// A seed's mix; songs from your files are looked up on YouTube first.
fn mix_for(seed: &Track, n: usize) -> Vec<Track> {
    let id = match &seed.source {
        Source::YouTube(id) => Some(id.clone()),
        _ => sources::youtube_search(&format!("{} {}", seed.artist, seed.title), 1).ok().and_then(|r| match r.first().map(|t| &t.source) {
            Some(Source::YouTube(id)) => Some(id.clone()),
            _ => None,
        }),
    };
    let mix = id.and_then(|id| sources::youtube_mix(&id, n).ok()).unwrap_or_default();
    if !mix.is_empty() || who(seed).is_empty() {
        return mix;
    }
    sources::youtube_search(&format!("{} official audio", who(seed)), n).unwrap_or_default()
}

/// Songs like this one, for the queue to go on with.
pub fn similar(seed: &Track) -> Vec<Track> {
    mix_for(seed, 40)
}

/// What to add to the queue from a mix: songs you haven't just heard, aren't about to hear and
/// haven't said no to, from more than a couple of artists.
pub fn follow_ups(mix: Vec<Track>, lib: &Library, queue: &[Track]) -> Vec<Track> {
    let mut seen: HashSet<String> = queue.iter().chain(lib.recent.iter().take(30)).map(song).collect();
    let mut by: HashMap<String, usize> = HashMap::new();
    mix.into_iter()
        .filter(|t| song_length(t) && music(t) && !lib.dismissed(t) && seen.insert(song(t)))
        .filter(|t| {
            let n = by.entry(who(t)).or_default();
            *n += 1;
            *n <= 3
        })
        .take(20)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Feedback;

    #[test]
    fn a_home_made_offline_is_made_again() {
        let shelf = |t: Track| Shelf { title: String::new(), subtitle: String::new(), tracks: vec![t] };
        let mut home = Home { made_at: now_secs(), shelves: vec![shelf(radio("Station", "jazz"))], ..Default::default() };
        assert!(home.stale());
        home.shelves.push(shelf(yt("a", "Someone", 200.0)));
        assert!(!home.stale());
    }

    #[test]
    fn home_is_stable_between_scheduled_updates() {
        let mut home = Home {
            made_at: now_secs().saturating_sub(3600),
            shelves: vec![Shelf { title: String::new(), subtitle: String::new(), tracks: vec![yt("a", "Someone", 200.0)] }],
            ..Default::default()
        };
        assert!(home.stale());
        home.seeded = true;
        assert!(!home.stale());
        home.made_at -= 2 * 3600;
        assert!(home.stale());
    }

    fn yt(id: &str, artist: &str, secs: f64) -> Track {
        Track { title: id.into(), artist: artist.into(), source: Source::YouTube(id.into()), duration: Some(secs), art: None, album: None }
    }

    fn radio(name: &str, tags: &str) -> Track {
        Track { title: name.into(), artist: format!("DE · {tags}"), source: Source::Radio(format!("http://{name}")), duration: None, art: None, album: None }
    }

    #[test]
    fn what_follows_the_queue_is_new_and_mixed() {
        let mut lib = Library::default();
        lib.recent.push(yt("Artist - Heard", "", 200.0));
        lib.feedback.hidden_artists.push("nope".into());
        let queue = [yt("Artist - Playing", "", 200.0)];
        let mix = [
            ("Artist - Playing (Official Video)", 200.0),
            ("Artist - Heard [Lyrics]", 200.0),
            ("Nope - Song", 200.0),
            ("Other - Two hours of rain", 7200.0),
            ("Artist - One", 200.0),
            ("Artist - One (Audio)", 200.0),
            ("Artist - Two", 200.0),
            ("Artist - Three", 200.0),
            ("Artist - Four", 200.0),
            ("Other - Five", 200.0),
        ];
        let mix = mix.iter().map(|(t, secs)| yt(t, t.split(" - ").next().unwrap(), *secs)).collect();
        let got: Vec<String> = follow_ups(mix, &lib, &queue).into_iter().map(|t| t.title).collect();
        assert_eq!(got, ["Artist - One", "Artist - Two", "Artist - Three", "Other - Five"]);
    }

    fn song_seeds(lib: &Library) -> Vec<String> {
        taste(lib).interests.into_iter().flat_map(|i| i.seeds).map(|(t, _)| t.title).collect()
    }

    fn taste_with(known: &[&str], blocked: &[&str], cooled: &[&str], shown: &[(&str, u32)]) -> Taste {
        Taste {
            interests: vec![],
            known: known.iter().map(|k| yt(k, "", 0.0).key()).collect(),
            known_songs: HashSet::new(),
            variants: false,
            blocked: blocked.iter().map(|s| s.to_string()).collect(),
            genres: vec![],
            cooled: cooled.iter().map(|s| s.to_string()).collect(),
            shown: shown.iter().map(|(k, n)| (yt(k, "", 0.0).key(), *n)).collect(),
            affinity: HashMap::new(),
            radio_tag: None,
            scripts: HashSet::new(),
        }
    }

    #[test]
    fn radio_names_are_short() {
        assert_eq!(radio_name(&yt("1986 - Lost in Lights – Vaporwave & Retrowave Night Drive", "x", 1.0)), "1986 - Lost in Lights");
        assert_eq!(radio_name(&yt("applause - lady gaga // slowed + reverb", "x", 1.0)), "applause - lady gaga");
        assert_eq!(radio_name(&yt("Runaway", "x", 1.0)), "Runaway");
    }

    #[test]
    fn clips_and_unfamiliar_languages_are_not_picked() {
        let mut taste = taste_with(&[], &[], &[], &[]);
        let picks = rank(
            &[(
                1.0,
                String::new(),
                vec![
                    yt("Kalax - Dream", "Kalax", 300.0),
                    yt("Ultimate Prank On Girlfriend", "Fun Channel", 300.0),
                    yt("मेरा गाना", "Some Singer", 240.0),
                    yt("Кино - Группа крови", "Kino", 280.0),
                ],
            )],
            &taste,
        );
        let titles: Vec<&str> = picks.iter().map(|(t, _)| t.title.as_str()).collect();
        assert_eq!(titles, ["Kalax - Dream"]);
        // a script you do listen to is welcome
        taste.scripts.insert("cyrillic");
        assert_eq!(rank(&[(1.0, String::new(), vec![yt("Кино - Группа крови", "Kino", 280.0)])], &taste).len(), 1);
    }

    #[test]
    fn song_seeds_must_be_earned_and_feedback_is_respected() {
        let mut lib = Library {
            recent: vec![
                yt("once", "Samara Officiel", 200.0),
                yt("a1", "Ann", 200.0),
                yt("a2", "Ann", 200.0),
                yt("b1", "Bob", 200.0),
                yt("skip", "Sid", 200.0),
            ],
            favorites: vec![yt("d1", "Dan", 200.0)],
            ..Default::default()
        };
        lib.plays = HashMap::from([
            (yt("once", "", 0.0).key(), 1),
            (yt("a1", "", 0.0).key(), 5),
            (yt("a2", "", 0.0).key(), 3),
            (yt("b1", "", 0.0).key(), 40),
            (yt("skip", "", 0.0).key(), 4),
        ]);
        lib.feedback = Feedback { skips: HashMap::from([(yt("skip", "", 0.0).key(), 4)]), ..Default::default() };
        let s = song_seeds(&lib);
        assert_eq!(s[0], "b1", "most listened leads: {s:?}");
        assert!(s.contains(&"d1".into()), "favorites qualify: {s:?}");
        assert!(s.contains(&"a1".into()) && !s.contains(&"a2".into()), "one per artist: {s:?}");
        assert!(!s.contains(&"once".into()), "one play isn't a taste: {s:?}");
        assert!(!s.contains(&"skip".into()), "every play skipped: {s:?}");

        lib.feedback.unliked.push(yt("d1", "Dan", 200.0));
        lib.favorites.clear();
        assert!(!song_seeds(&lib).contains(&"d1".into()), "un-hearted songs stop being seeds");
    }

    #[test]
    fn a_test_listen_is_not_a_taste() {
        let tried = yt("tried", "Tess", 200.0);
        let loved = yt("loved", "Lou", 200.0);
        let station = radio("dropin", "dance");
        let mut lib = Library { recent: vec![tried.clone(), loved.clone(), station.clone()], ..Default::default() };
        lib.listened = HashMap::from([(tried.key(), 20.0), (loved.key(), 210.0), (station.key(), 40.0)]);
        lib.plays = HashMap::from([(tried.key(), 2)]); // old-style counts from starting it twice
        let t = taste(&lib);
        let seeds: Vec<String> = t.interests.iter().flat_map(|i| &i.seeds).map(|(s, _)| s.title.clone()).collect();
        assert_eq!(seeds, ["loved"], "20 s is a test, one whole listen is a taste");
        assert!(t.interests.iter().all(|i| i.title != "Dance & electronic"), "40 s of a station isn't an interest");
    }

    #[test]
    fn radio_listening_becomes_genre_interests_weighted_by_time() {
        let dance = radio("dancewave", "dance, electronica");
        let chill = radio("chillzone", "chillout, ambient");
        let song = yt("Lana Del Rey - Song (slowed + reverb)", "x", 200.0);
        let mut lib = Library { recent: vec![dance.clone(), chill.clone(), song.clone()], ..Default::default() };
        lib.listened = HashMap::from([(dance.key(), 5000.0), (chill.key(), 2000.0), (song.key(), 900.0)]);
        lib.radio_songs =
            vec![(dance.key(), "Daft Punk - One More Time".into()), (chill.key(), "Bonobo - Kerala".into()), (dance.key(), "daft punk - one more time".into())];
        let t = taste(&lib);
        let titles: Vec<&str> = t.interests.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["Dance & electronic", "Chill & ambient", "Slowed + reverb"]);
        assert_eq!(t.interests[0].songs, ["Daft Punk - One More Time"], "heard songs feed their own family, once");
        assert_eq!(t.interests[0].stations, ["http://dancewave"]);
        assert!((t.interests.iter().map(|i| i.weight).sum::<f64>() - 1.0).abs() < 1e-9);
        assert_eq!(t.radio_tag.as_deref(), Some("dance"));
    }

    #[test]
    fn one_seed_per_real_artist_across_channels() {
        let mut lib = Library {
            favorites: vec![
                yt("Lana Del Rey - Summertime Sadness (Lyrics)", "flyartz", 200.0),
                yt("Lana Del Rey - Summertime Sadness (Official Video)", "Lana Del Rey", 200.0),
                yt("AURORA - Runaway", "AURORA", 200.0),
            ],
            ..Default::default()
        };
        lib.recent = lib.favorites.clone();
        assert_eq!(song_seeds(&lib).len(), 2);
    }

    #[test]
    fn rank_rewards_agreement_and_drops_known_and_blocked() {
        let mixes = vec![
            (
                1.0,
                String::new(),
                vec![yt("old", "X", 200.0), yt("both", "Y", 200.0), yt("one", "Zed", 200.0), yt("long", "L", 3600.0), yt("Samara - Yammi", "7clouds", 200.0)],
            ),
            (1.0, String::new(), vec![yt("both", "Y", 200.0), yt("two", "W", 200.0)]),
        ];
        let r: Vec<String> = rank(&mixes, &taste_with(&["old"], &["samara"], &[], &[])).into_iter().map(|(t, _)| t.title).collect();
        assert_eq!(r[0], "both", "in two mixes ranks first: {r:?}");
        for gone in ["old", "long", "Samara - Yammi"] {
            assert!(!r.contains(&gone.to_string()), "{gone} should be dropped: {r:?}");
        }
    }

    #[test]
    fn rank_weights_seeds_cools_unliked_and_fades_ignored() {
        let mixes = vec![
            (1.0, String::new(), vec![yt("strong", "Ann", 200.0)]),
            (0.5, String::new(), vec![yt("weak", "Bob", 200.0)]),
            (1.0, String::new(), vec![yt("cool", "Cat Officiel", 200.0)]),
            (1.0, String::new(), vec![yt("ignored", "Billie Eilish", 200.0)]),
        ];
        let r: Vec<String> = rank(&mixes, &taste_with(&[], &[], &["cat"], &[("ignored", 3)])).into_iter().map(|(t, _)| t.title).collect();
        assert_eq!(r, ["strong", "weak", "cool", "ignored"]);
    }

    #[test]
    fn each_pick_keeps_the_seed_that_chose_it() {
        let mixes = vec![
            (0.9, "Because you play Runaway".to_string(), vec![yt("pick", "Ann", 200.0)]),
            (0.7, "Because you play Daylight".to_string(), vec![yt("x", "Bob", 200.0), yt("pick", "Ann", 200.0)]),
        ];
        let r = rank(&mixes, &taste_with(&[], &[], &[], &[]));
        let pick = r.iter().find(|(t, _)| t.title == "pick").unwrap();
        assert_eq!(pick.1, "Because you play Runaway", "first in a 0.9 mix beats second in a 0.7 mix");
    }

    #[test]
    fn repeat_listens_raise_new_songs_and_skips_lower_them() {
        let liked = yt("repeat", "Ann", 180.0);
        let skipped = yt("skip", "Bob", 180.0);
        let mut lib = Library { recent: vec![skipped.clone(), liked.clone()], ..Default::default() };
        lib.listened.insert(liked.key(), 540.0);
        lib.feedback.skips.insert(skipped.key(), 2);
        let mix = vec![yt("next", "Bob", 180.0), yt("new", "Carol", 180.0), yt("more", "Ann", 180.0)];
        let ranked = rank(&[(1.0, String::new(), mix)], &taste(&lib));
        assert_eq!(ranked.iter().map(|(t, _)| t.artist.as_str()).collect::<Vec<_>>(), ["Ann", "Carol", "Bob"]);
    }

    #[test]
    fn recent_listens_can_displace_old_favorites() {
        let latest = yt("latest", "New", 180.0);
        let mut lib = Library { recent: vec![latest.clone()], ..Default::default() };
        lib.listened.insert(latest.key(), 120.0);
        lib.favorites = (0..8).map(|i| yt(&format!("old{i}"), &format!("artist{i}"), 180.0)).collect();
        let seeds = song_seeds(&lib);
        assert_eq!(seeds.len(), SONG_SEEDS);
        assert!(seeds.contains(&latest.title));
    }

    #[test]
    fn duplicate_uploads_in_one_mix_do_not_fake_agreement() {
        let mix = vec![yt("original", "A", 190.0), yt("other", "B", 190.0), yt("other (lyrics)", "B", 190.0)];
        let picks = rank(&[(1.0, String::new(), mix)], &taste_with(&[], &[], &[], &[]));
        assert_eq!(picks.len(), 2);
        assert_eq!(picks[0].0.title, "original");
    }

    #[test]
    fn rank_caps_each_artist_at_two() {
        let mix: Vec<Track> = (0..5).map(|i| yt(&format!("s{i}"), "Same Artist - Topic", 200.0)).collect();
        assert_eq!(rank(&[(1.0, String::new(), mix)], &taste_with(&[], &[], &[], &[])).len(), 2);
    }

    #[test]
    fn other_uploads_of_a_song_count_as_that_song() {
        let up = |title: &str, channel: &str| Track { source: Source::YouTube(format!("{title}{channel}")), ..yt(title, channel, 200.0) };
        let mut taste = taste_with(&[], &[], &[], &[]);
        taste.known_songs.insert(song(&up("David Kushner - Daylight (Official Music Video)", "David Kushner")));
        taste.affinity.insert("david kushner".into(), 0.8);
        let mix = vec![
            up("David Kushner - Daylight [Lyrics]", "7clouds"),
            up("David Kushner - California (slowed + reverb)", "Maria Males"),
            up("David Kushner - California (Official Audio)", "David Kushner"),
            up("David Kushner - Hero", "David Kushner"),
            up("Gigi Perez - Sailor Song (sped up)", "Some Edits"),
            up("Temper City - Self Aware", "Temper City"),
        ];
        let r: Vec<(String, String)> = rank(&[(1.0, String::new(), mix)], &taste).into_iter().map(|(t, _)| (t.title, t.artist)).collect();
        let titles: Vec<&str> = r.iter().map(|(t, _)| t.as_str()).collect();
        assert!(!titles.iter().any(|t| t.contains("Daylight")), "a known song in another upload: {titles:?}");
        assert_eq!(r[0], ("David Kushner - California (Official Audio)".into(), "David Kushner".into()), "the artist's own upload shows");
        assert!(!titles.contains(&"David Kushner - Hero"), "one pick for a casual listen: {titles:?}");
        assert_eq!(titles.last(), Some(&"Gigi Perez - Sailor Song (sped up)"), "remakes sink: {titles:?}");
    }

    #[test]
    fn blend_takes_from_every_interest_by_weight() {
        let list = |p: &str| (0..10).map(|i| yt(&format!("{p}{i}"), &format!("{p}{i}"), 200.0)).collect::<Vec<_>>();
        let made = blend(&[(0.75, list("dance")), (0.25, list("pop"))], 8);
        let dance = made.iter().filter(|t| t.title.starts_with("dance")).count();
        assert_eq!(made.len(), 8);
        assert!((5..=6).contains(&dance), "about three quarters dance: {dance}");
    }
}
