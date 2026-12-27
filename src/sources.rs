//! Where music comes from: local folder, YouTube (via yt-dlp), internet radio (radio-browser.info),
//! and lyrics (lrclib.net). All functions block; call them from a worker thread.

use crate::library::{Source, Track};
use crate::outside::{OUTSIDE, is_web};
use crate::subtitles::Caption;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::Stdio;

/// For stations: some servers send a browser their web page in place of the sound, and some refuse ffmpeg's own name.
pub const RADIO_UA: &str = "sonavelt/0.1";
const UA: &str = "sonavelt/0.1 (https://github.com/)";
const AUDIO_EXT: &[&str] = &["mp3", "flac", "ogg", "opus", "m4a", "aac", "wav", "wma", "webm"];

/// Start one of the helper programs (ffmpeg, yt-dlp). On Windows without this a console window
/// would flash up for every song.
pub fn tool(program: &str) -> Command {
    // wherever it's installed, even after Sonavelt started; yt-dlp finds deno and ffmpeg the same way
    let mut cmd = Command::new(crate::tools::find(program).unwrap_or_else(|| program.into()));
    // the ffmpeg Sonavelt downloads there only looks for certificates where it was built, and refuses every https address
    #[cfg(target_os = "macos")]
    if std::env::var_os("SSL_CERT_FILE").is_none() {
        cmd.env("SSL_CERT_FILE", "/etc/ssl/cert.pem");
    }
    cmd.env("PATH", crate::tools::child_path());
    // the downloaded static ffmpeg has its own OpenSSL, which rejects distro configs it doesn't know (every https input fails)
    #[cfg(unix)]
    if crate::tools::bin_dir().join("ffmpeg").is_file() {
        cmd.env("OPENSSL_CONF", "/dev/null");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Most audio files one scan reads. Links are followed, so a link to a big tree (the root, a network share)
/// would otherwise have every file's tags read.
const MAX_SCAN: usize = 50_000;

/// A file in the music folder, and where it belongs.
pub struct Filed {
    pub track: Track,
    /// Its album, by its tag, else by the folder it's in.
    pub album: Option<String>,
    /// Whose album it is, when the file says so.
    pub by: Option<String>,
    /// That folder, for one without a tag.
    pub folder: Option<PathBuf>,
    /// Disc and number, 0 when unknown.
    pub place: (u32, u32),
    pub year: Option<u16>,
}

pub fn scan_folder(dir: &str) -> Vec<Filed> {
    scan_limited(dir, MAX_SCAN)
}

fn scan_limited(dir: &str, max: usize) -> Vec<Filed> {
    let root = PathBuf::from(shellexpand(dir));
    let mut v: Vec<Filed> = walkdir::WalkDir::new(&root)
        .follow_links(true)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| AUDIO_EXT.contains(&x.to_lowercase().as_str())))
        .take(max)
        .map(|e| {
            let stem = e.path().file_stem().unwrap_or_default().to_string_lossy().to_string();
            // untagged files: "Artist - Title" filenames, else the folder name as the artist
            let (mut artist, mut title) = match stem.split_once(" - ") {
                Some((a, t)) => (a.trim().to_string(), t.trim().to_string()),
                None => (parent_name(e.path()), stem),
            };
            let (mut duration, mut album, mut by, mut place, mut year) = (None, None, None, (0, 0), None);
            if let Ok(file) = lofty::read_from_path(e.path()) {
                use lofty::prelude::*;
                duration = Some(file.properties().duration().as_secs_f64()).filter(|d| *d > 0.0);
                if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
                    let clean = |v: Option<std::borrow::Cow<str>>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
                    title = clean(tag.title()).unwrap_or(title);
                    artist = clean(tag.artist()).unwrap_or(artist);
                    album = clean(tag.album());
                    by = clean(tag.get_string(lofty::tag::ItemKey::AlbumArtist).map(Into::into));
                    place = (tag.disk().unwrap_or(0), tag.track().unwrap_or(0));
                    year = tag.date().map(|d| d.year).filter(|y| *y > 0);
                }
            }
            // the music folder itself is no album
            let folder = e.path().parent().filter(|p| album.is_none() && *p != root && !parent_name(e.path()).is_empty()).map(Path::to_path_buf);
            let shelf = album.clone().or_else(|| folder.as_ref().map(|_| parent_name(e.path())));
            let track = Track { title, artist, source: Source::Local(e.path().to_path_buf()), duration, art: None, album };
            Filed { track, album: shelf, by, folder, place, year }
        })
        .collect();
    // albums in the order they play
    v.sort_by(|a, b| (&a.album, a.place, &a.track.artist, &a.track.title).cmp(&(&b.album, b.place, &b.track.artist, &b.track.title)));
    v
}

/// The folder's name, unless it is no name at all ("2026-11-25", "01").
fn parent_name(p: &Path) -> String {
    let name = p.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if name.chars().any(char::is_alphabetic) { name } else { String::new() }
}

fn shellexpand(dir: &str) -> String {
    match dir.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest).display().to_string(),
        None => dir.to_string(),
    }
}

/// Search YouTube, or list a pasted video/playlist URL.
pub fn youtube_search(query: &str, n: usize) -> Result<Vec<Track>, String> {
    let query = query.trim();
    let target = if is_link(query) { query.to_string() } else { format!("ytsearch{n}:{query}") };
    yt_flat(&[&target])
}

/// A web address, not search text: "httpdocs - Song" is a search.
fn is_link(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

/// A song to find on YouTube: title, artist and length in seconds when known.
pub type Wanted = (String, String, Option<f64>);

/// The kind ("playlist" or "album") and id of an open.spotify.com link.
pub fn spotify_link(url: &str) -> Option<(&str, &str)> {
    let rest = url.trim().split("open.spotify.com/").nth(1)?;
    // localized links: open.spotify.com/intl-de/playlist/…
    let rest = if rest.starts_with("intl-") { rest.split_once('/')?.1 } else { rest };
    let (kind, rest) = rest.split_once('/')?;
    let id = rest.split(['?', '/', '#']).next().filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric()))?;
    matches!(kind, "playlist" | "album").then_some((kind, id))
}

/// A public Spotify playlist or album: its name, whether it is an album, and its songs.
/// Read from Spotify's embed page, which needs no login (and lists up to 100 songs).
/// A Spotify playlist or album, read from its public page.
pub struct SpotifyList {
    pub name: String,
    pub album: bool,
    pub songs: Vec<Wanted>,
    /// The playlist's own picture
    pub cover: Option<String>,
}

pub fn spotify_list(url: &str) -> Result<SpotifyList, String> {
    let (kind, id) = spotify_link(url).ok_or("Not a Spotify playlist or album link")?;
    let html = WEB
        .get(&format!("https://open.spotify.com/embed/{kind}/{id}"))
        .set("User-Agent", PLAYER_UA)
        .timeout(std::time::Duration::from_secs(10))
        .call()
        .map_err(|_| "Couldn't reach Spotify")?
        .into_string()
        .map_err(|_| "Couldn't read Spotify's page")?;
    let (name, songs, cover) = spotify_embed(&html).ok_or("Couldn't read that playlist. Is it public?")?;
    Ok(SpotifyList { name, album: kind == "album", songs, cover })
}

fn spotify_embed(html: &str) -> Option<(String, Vec<Wanted>, Option<String>)> {
    let json = html.split(r#"<script id="__NEXT_DATA__" type="application/json">"#).nth(1)?.split("</script>").next()?;
    let data: Value = serde_json::from_str(json).ok()?;
    let entity = &data["props"]["pageProps"]["state"]["data"]["entity"];
    let name = entity["name"].as_str().or(entity["title"].as_str())?.trim().to_string();
    let songs: Vec<Wanted> = entity["trackList"]
        .as_array()?
        .iter()
        .filter_map(|t| {
            let title = t["title"].as_str()?.trim().to_string();
            let artist = t["subtitle"].as_str().unwrap_or("").replace('\u{a0}', " ").trim().to_string();
            (!title.is_empty()).then(|| (title, artist, t["duration"].as_f64().map(|ms| ms / 1000.0)))
        })
        .collect();
    // the largest of the sizes offered; the embed often gives one without a size
    let cover = entity["coverArt"]["sources"]
        .as_array()
        .and_then(|s| s.iter().max_by_key(|c| c["width"].as_u64().unwrap_or(0)))
        .and_then(|c| c["url"].as_str())
        .filter(|u| u.starts_with("https://"))
        .map(str::to_string);
    (!songs.is_empty()).then_some((name, songs, cover))
}

/// Each wanted song's best YouTube match, in order, a few searches at a time; songs not found are left out.
/// `done` counts the songs looked up so far, for showing progress.
pub fn find_on_youtube(wanted: Vec<Wanted>, done: &std::sync::atomic::AtomicUsize) -> Vec<Track> {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let next = AtomicUsize::new(0);
    let found: Vec<std::sync::Mutex<Option<Track>>> = wanted.iter().map(|_| Default::default()).collect();
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    let Some((title, artist, secs)) = wanted.get(i) else { return };
                    let results = youtube_search(format!("{artist} {title}").trim(), 3);
                    done.fetch_add(1, Relaxed);
                    if let Some(mut t) = results.ok().and_then(|r| best_match(r, *secs)) {
                        t.duration = t.duration.or(*secs);
                        *found[i].lock().unwrap() = Some(t);
                    }
                }
            });
        }
    });
    found.into_iter().filter_map(|m| m.into_inner().unwrap()).collect()
}

/// The upload closest in length to the song (within 15 s) is the song itself, not a live take or an
/// extended mix; without a length to compare, the first result.
fn best_match(results: Vec<Track>, secs: Option<f64>) -> Option<Track> {
    let off = |t: &Track| match (t.duration, secs) {
        (Some(d), Some(want)) => (d - want).abs(),
        _ => f64::INFINITY,
    };
    let close = results.iter().filter(|t| off(t) <= 15.0).min_by(|a, b| off(a).total_cmp(&off(b))).cloned();
    close.or_else(|| results.into_iter().next())
}

/// A release by one of the artists you play: from Deezer's catalog, with its songs from YouTube
/// Music once it's opened.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct AlbumPick {
    pub title: String,
    pub artist: String,
    pub tracks: Vec<Track>,
    /// "Album", "EP" or "Single"
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub cover: Option<String>,
    #[serde(default)]
    pub year: String,
    /// Deezer's; 0 when it isn't known
    #[serde(default)]
    pub id: u64,
}

/// Albums for you: everything these artists released, from Deezer, one request per artist and ten at once. Each artist's
/// are kept in the cache folder, so when who you play changes only the new ones are asked for; what's kept stands in when
/// Deezer can't be reached. With it, whether there are artists left to ask for: a few come at a time, so a page can fill in.
pub fn albums_for(artists: &[String]) -> (Vec<AlbumPick>, bool) {
    let file = dirs::cache_dir().unwrap_or_default().join("sonavelt").join("albums-v5.json");
    let mut kept: HashMap<String, (u64, Vec<AlbumPick>)> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let key = |name: &String| crate::library::artist_key(name);
    // a day for who you play most, whose new ones you'd miss first, and a week for the others
    let fresh = |n: usize| if n < ALBUM_ARTISTS { 86_400 } else { 7 * 86_400 };
    let due = artists.iter().enumerate().filter(|(n, a)| kept.get(&key(a)).is_none_or(|(at, _)| now.saturating_sub(*at) >= fresh(*n)));
    let mut old: Vec<String> = due.map(|(_, a)| a.clone()).collect();
    let more = old.len() > ALBUM_ARTISTS;
    old.truncate(ALBUM_ARTISTS);
    let found: Vec<(String, Vec<AlbumPick>)> = std::thread::scope(|s| {
        let jobs: Vec<_> = old
            .iter()
            .map(|name| {
                s.spawn(move || {
                    // one Deezer doesn't know has none, which is worth keeping too
                    let Some(a) = artist_photos(vec![name.clone()]).0.pop()?.1 else { return Some((key(name), vec![])) };
                    let body = deezer(&format!("artist/{}/albums", a.id), &[("limit", "300")]).ok()?;
                    Some((key(name), releases_from(&body, &a.name)))
                })
            })
            .collect();
        jobs.into_iter().filter_map(|j| j.join().ok().flatten()).collect()
    });
    let answered = found.len() == old.len();
    if !found.is_empty() {
        kept.extend(found.into_iter().map(|(k, albums)| (k, (now, albums))));
        kept.retain(|_, (at, _)| now.saturating_sub(*at) < 30 * 86_400);
        let _ = std::fs::create_dir_all(file.parent().unwrap());
        let _ = std::fs::write(&file, serde_json::to_vec(&kept).unwrap_or_default());
    }
    // artists you play less come below, so what's on the page stays where it is while they arrive
    let mut seen = HashSet::new();
    let albums = artists.chunks(ALBUM_ARTISTS).flat_map(|some| {
        let theirs = some.iter().filter_map(|a| kept.get(&key(a))).enumerate();
        mix_artists(theirs.flat_map(|(who, (_, albums))| albums.iter().cloned().enumerate().map(move |(n, a)| (who, n, a))).collect())
    });
    (albums.filter(|a| seen.insert(a.title.to_lowercase())).collect(), more && answered)
}

/// How many artists' albums are asked for at once.
const ALBUM_ARTISTS: usize = 10;

/// Asks Deezer's public catalog. Asked too often it answers with an error for a few seconds, which passes for "nothing
/// found" unless told apart: that is waited out.
fn deezer(path: &str, query: &[(&str, &str)]) -> Result<Value, String> {
    for wait in [2, 4, 0] {
        let ask = query.iter().fold(WEB.get(&format!("https://api.deezer.com/{path}")), |r, (k, v)| r.query(k, v));
        let answer = ask.timeout(std::time::Duration::from_secs(10)).call().map_err(|_| "Couldn't reach Deezer")?;
        let body: Value = answer.into_json().map_err(|_| "Deezer's answer couldn't be read")?;
        if body["data"].is_array() {
            return Ok(body);
        }
        if body["error"]["code"] != 4 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(wait));
    }
    Err("Deezer didn't answer".into())
}

/// What was found for an artist, kept in the cache folder for a week, and longer when it can't be asked again.
fn kept_for_artist<T: serde::Serialize + serde::de::DeserializeOwned + Clone>(
    file: &str,
    name: &str,
    find: impl FnOnce() -> Result<Vec<T>, String>,
) -> Result<Vec<T>, String> {
    // two artists can be looked up at once, and the later one mustn't write over the first
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let file = dirs::cache_dir().unwrap_or_default().join("sonavelt").join(file);
    let read = || -> HashMap<String, (u64, Vec<T>)> { std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() };
    let (key, now) = (crate::library::artist_key(name), crate::unix_now());
    let old = read().remove(&key);
    if let Some((at, found)) = &old
        && now.saturating_sub(*at) < 7 * 86_400
    {
        return Ok(found.clone());
    }
    let found = match find() {
        Ok(found) => found,
        Err(why) => return old.map(|(_, found)| found).ok_or(why),
    };
    if !found.is_empty() {
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let mut kept = read();
        kept.retain(|_, (at, _)| now.saturating_sub(*at) < 60 * 86_400);
        kept.insert(key, (now, found.clone()));
        let _ = std::fs::create_dir_all(file.parent().unwrap());
        let _ = std::fs::write(&file, serde_json::to_vec(&kept).unwrap_or_default());
    }
    Ok(found)
}

/// An artist's albums and EPs, oldest first.
pub fn artist_albums(name: &str) -> Result<Vec<AlbumPick>, String> {
    kept_for_artist("artist-albums-v2.json", name, || {
        let Some((_, Some(a))) = artist_photos(vec![name.to_owned()]).0.pop() else { return Ok(vec![]) };
        let mut body = deezer(&format!("artist/{}/albums", a.id), &[("limit", "300")])?;
        if let Some(all) = body["data"].as_array_mut() {
            // a song's remixes are often sold as an album
            let remixes = |r: &Value| r["title"].as_str().is_some_and(|t| t.to_lowercase().contains("remixes"));
            all.retain(|r| r["record_type"] != "single" && !remixes(r));
        }
        let mut albums = releases_from(&body, &a.name);
        albums.sort_by(|a, b| a.year.cmp(&b.year));
        Ok(albums)
    })
}

/// An artist's songs, best known first: YouTube Music's list, which answers at once, else a search with yt-dlp.
/// `first` gets the first twenty while the rest are on their way.
pub fn artist_songs(name: &str, first: impl FnOnce(Vec<Track>)) -> Result<Vec<Track>, String> {
    kept_for_artist("artist-songs.json", name, || {
        let mut found: Vec<Track> = vec![];
        let mut more = None;
        if let Ok((songs, next)) = crate::youtube::songs(name, None) {
            found.extend(theirs(songs, name));
            more = next;
        }
        if found.is_empty() {
            return youtube_search(&format!("{name} official audio"), 24);
        }
        first(found.clone());
        for _ in 0..2 {
            let Some((songs, next)) = more.and_then(|m| crate::youtube::songs(name, Some(&m)).ok()) else { break };
            more = next;
            for t in theirs(songs, name) {
                if !found.iter().any(|f| f.source == t.source) {
                    found.push(t);
                }
            }
        }
        Ok(found)
    })
}

/// The songs that are by this artist or with them, each once: an album and its other edition both have it.
fn theirs(songs: Vec<crate::youtube::Song>, name: &str) -> Vec<Track> {
    let plain = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let want = plain(&crate::library::artist_key(name));
    let mut seen = std::collections::HashSet::new();
    let by = |s: &crate::youtube::Song| s.artist.split([',', '&']).any(|a| plain(a) == want) || plain(&s.artist) == want;
    songs
        .into_iter()
        .filter(|s| (by(s) || plain(&s.title).contains(&format!("feat{want}"))) && seen.insert(plain(&s.title)))
        .map(|s| Track { title: s.title, artist: s.artist, source: Source::YouTube(s.id), duration: Some(s.length), art: None, album: s.album })
        .collect()
}

/// Artists whose name is like these words, for the search on the Artists page.
pub fn find_artists(words: &str) -> Vec<ArtistInfo> {
    let body = deezer("search/artist", &[("q", words), ("limit", "20")]).unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let found = body["data"].as_array().into_iter().flatten().filter_map(artist_info);
    found.filter(|a| a.fans >= 1000 && seen.insert(crate::library::artist_key(&a.name))).collect()
}

/// What the songs with these ids are, by id: of songs you played long ago only that is kept. `None` for one that is gone;
/// those that couldn't be asked about are left out. Kept in the cache folder.
pub fn heard(ids: Vec<String>) -> Vec<(String, Option<Track>)> {
    let file = dirs::cache_dir().unwrap_or_default().join("sonavelt").join("heard.json");
    let mut saved: HashMap<String, Option<Track>> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let missing: Vec<String> = ids.iter().filter(|id| !saved.contains_key(*id)).cloned().collect();
    for some in missing.chunks(50) {
        let Some(found) = crate::youtube::named(some) else { break };
        saved.extend(some.iter().map(|id| (id.clone(), None)));
        saved.extend(found.into_iter().map(|c| {
            let t = Track { title: c.title, artist: c.channel, source: Source::YouTube(c.id.clone()), duration: Some(c.length), art: None, album: None };
            (c.id, Some(t))
        }));
    }
    if !missing.is_empty() {
        // a song taken out of your history isn't kept here either
        saved.retain(|id, _| ids.contains(id));
        let _ = std::fs::create_dir_all(file.parent().unwrap());
        let _ = std::fs::write(&file, serde_json::to_vec(&saved).unwrap_or_default());
    }
    ids.into_iter().filter_map(|id| saved.get(&id).cloned().map(|t| (id, t))).collect()
}

/// An artist's albums, EPs and singles from a Deezer artist/albums page, best known first; editions
/// of one release count once, compilations not at all.
fn releases_from(body: &Value, artist: &str) -> Vec<AlbumPick> {
    let mut all: Vec<(u64, AlbumPick)> = body["data"]
        .as_array()
        .map(|d| {
            d.iter()
                .filter_map(|r| {
                    let kind = match r["record_type"].as_str()? {
                        "album" => "Album",
                        "ep" => "EP",
                        "single" => "Single",
                        _ => return None,
                    };
                    let pick = AlbumPick {
                        title: without_edition(r["title"].as_str()?),
                        artist: artist.to_string(),
                        tracks: vec![],
                        kind: kind.into(),
                        cover: r["cover_xl"].as_str().filter(|c| c.starts_with("https://")).map(str::to_string),
                        year: r["release_date"].as_str().unwrap_or_default().chars().take(4).collect(),
                        id: r["id"].as_u64().unwrap_or(0),
                    };
                    Some((r["fans"].as_u64().unwrap_or(0), pick))
                })
                .collect()
        })
        .unwrap_or_default();
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut picks: Vec<AlbumPick> = vec![];
    for (_, a) in all {
        if !picks.iter().any(|b| b.title.eq_ignore_ascii_case(&a.title)) {
            picks.push(a);
        }
    }
    picks
}

/// "Born This Way (International Special Edition Version)" is Born This Way.
pub fn without_edition(title: &str) -> String {
    let mut t = title.trim();
    while let Some(open) = t.strip_suffix(')').and_then(|r| r.rfind('(')).or_else(|| t.strip_suffix(']').and_then(|r| r.rfind('[')))
        && open > 0
    {
        t = t[..open].trim_end();
    }
    // "Born To Die - The Paradise Edition"
    if let Some((name, after)) = [" - ", " – "].iter().find_map(|d| t.rsplit_once(d))
        && after.to_lowercase().ends_with("edition")
    {
        t = name.trim_end();
    }
    t.to_string()
}

/// The songs of a release, from the YouTube Music album of that name; none when it isn't there. Kept in the cache folder.
pub fn album_tracks(album: &AlbumPick) -> Result<Vec<Track>, String> {
    // v2: entries saved by the older, looser album match are not reused
    let file = dirs::cache_dir().unwrap_or_default().join("sonavelt").join("album-songs-v2.json");
    let mut saved: HashMap<String, Vec<Track>> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let key = format!("{}/{}", crate::library::artist_key(&album.artist), album.title.to_lowercase());
    if let Some(tracks) = saved.get(&key) {
        return Ok(tracks.clone());
    }
    let tracks = youtube_album(album)?;
    if !tracks.is_empty() {
        saved.insert(key, tracks.clone());
        let _ = std::fs::write(&file, serde_json::to_vec(&saved).unwrap_or_default());
    }
    Ok(tracks)
}

fn youtube_album(album: &AlbumPick) -> Result<Vec<Track>, String> {
    use crate::youtube;
    let found = youtube::releases(&format!("{} {}", album.artist, album.title))?;
    let Some(r) = closest_release(&found, album) else { return song_by_song(album) };
    let name = album.artist.to_lowercase();
    let track = |c: youtube::Clip| Track {
        title: c.title,
        // some of an artist's songs are under their name and label: "Ice Cube / Cubevision"
        artist: if c.channel.to_lowercase().starts_with(&name) { album.artist.clone() } else { c.channel },
        source: Source::YouTube(c.id),
        duration: Some(c.length),
        art: None,
        album: Some(album.title.clone()),
    };
    Ok(youtube::playlist(&r.list)?.1.into_iter().map(track).collect())
}

/// An album YouTube Music doesn't have by that name: the songs Deezer lists on it, found among the artist's and in one
/// search for the album. Of the rest only a few are looked for by themselves, as YouTube refuses whoever asks a lot.
fn song_by_song(album: &AlbumPick) -> Result<Vec<Track>, String> {
    if album.id == 0 {
        return Ok(vec![]);
    }
    let body = deezer(&format!("album/{}/tracks", album.id), &[("limit", "60")])?;
    let listed = body["data"].as_array().into_iter().flatten();
    let wanted: Vec<(&str, f64)> = listed.filter_map(|t| Some((t["title"].as_str()?, t["duration"].as_f64()?))).collect();
    let (mut known, _) = crate::youtube::songs(&format!("{} {}", album.artist, album.title), None)?;
    known.extend(artist_songs(&album.artist, |_| ()).unwrap_or_default().into_iter().filter_map(|t| {
        let Source::YouTube(id) = t.source else { return None };
        Some(crate::youtube::Song { id, title: t.title, artist: t.artist, album: t.album, length: t.duration? })
    }));
    let mut left = 8;
    let mut found: Vec<Track> = vec![];
    for (title, length) in wanted {
        let mut song = same_song(&known, &album.artist, title, length);
        if song.is_none() && left > 0 {
            left -= 1;
            let (songs, _) = crate::youtube::songs(&format!("{} {title}", album.artist), None)?;
            song = same_song(&songs, &album.artist, title, length);
        }
        if let Some(s) = song.filter(|s| !found.iter().any(|t| t.source == Source::YouTube(s.id.clone()))) {
            let source = Source::YouTube(s.id);
            found.push(Track { title: s.title, artist: s.artist, source, duration: Some(s.length), art: None, album: Some(album.title.clone()) });
        }
    }
    Ok(found)
}

/// The song itself among those found: the same artist and name, or the same length to a second or two where another
/// alphabet's names are spelled in several ways.
fn same_song(songs: &[crate::youtube::Song], artist: &str, title: &str, length: f64) -> Option<crate::youtube::Song> {
    let sounds =
        |t: &str| t.chars().filter(|c| c.is_alphanumeric() && !"aeiouy".contains(c.to_ascii_lowercase())).flat_map(char::to_lowercase).collect::<String>();
    let off = |s: &crate::youtube::Song| (s.length - length).abs();
    let by = |s: &crate::youtube::Song| s.artist.split([',', '&']).any(|a| sounds(a) == sounds(artist));
    let named = |s: &crate::youtube::Song| sounds(&without_edition(&s.title)) == sounds(&without_edition(title));
    songs.iter().filter(|s| by(s) && (named(s) && off(s) <= 15.0 || off(s) <= 2.0)).min_by_key(|s| (!named(s), off(s) as u32)).cloned()
}

/// The release of that name by that artist, else one with an edition after its name ("Harlequin (Deluxe)"), else
/// one of the same name and year whose artist is spelled a little differently ("Fairuz", "Fairouz") or a soundtrack's
/// "Various Artists". Else none: another album would play the wrong songs.
fn closest_release<'a>(found: &'a [crate::youtube::Release], album: &AlbumPick) -> Option<&'a crate::youtube::Release> {
    let plain = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let sounds = |t: &str| plain(t).replace(['a', 'e', 'i', 'o', 'u', 'y'], "");
    let key = crate::library::artist_key;
    let want = plain(&album.title);
    let rank = |r: &crate::youtube::Release| {
        let edition = plain(&r.title) != want;
        if want.is_empty() || edition && plain(&without_edition(&r.title)) != want {
            return None;
        }
        let theirs = key(&r.artist) == key(&album.artist) || r.artist.split([',', '&']).any(|a| key(a) == key(&album.artist));
        let alike = r.year == album.year && (r.artist == "Various Artists" || sounds(&r.artist) == sounds(&album.artist));
        (theirs || alike).then_some((!theirs, edition, r.kind != album.kind))
    };
    found.iter().filter_map(|r| Some((rank(r)?, r))).min_by_key(|(k, _)| *k).map(|(_, r)| r)
}

/// Each artist's best match, then each one's second, and so on, so every artist shows near the top;
/// the same title only once.
fn mix_artists(mut found: Vec<(usize, usize, AlbumPick)>) -> Vec<AlbumPick> {
    found.sort_by_key(|(who, order, _)| (*who, *order));
    let mut rank: HashMap<usize, usize> = HashMap::new();
    let mut ranked: Vec<(usize, usize, AlbumPick)> = found
        .into_iter()
        .map(|(who, _, a)| {
            let r = rank.entry(who).or_default();
            *r += 1;
            (*r, who, a)
        })
        .collect();
    ranked.sort_by_key(|(r, who, _)| (*r, *who));
    let mut albums: Vec<AlbumPick> = vec![];
    for (_, _, a) in ranked {
        if !albums.iter().any(|b| b.title.eq_ignore_ascii_case(&a.title)) {
            albums.push(a);
        }
    }
    albums
}

/// An artist as Deezer's public catalog knows them: the name as they write it and a photo.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ArtistInfo {
    pub name: String,
    pub photo: String,
    pub id: u64,
    pub fans: u64,
}

/// None for a name that isn't a known artist (a channel, an uploader).
pub type ArtistPhoto = Option<ArtistInfo>;

const PHOTOS: usize = 30;

/// Photos for these artists, by `artist_key`. Kept in the cache folder; a failed lookup is
/// tried again next time, an artist Deezer doesn't know isn't. So many are asked for at a time, a few seconds' worth, and the
/// names left over come back too: a page with hundreds of artists fills in instead of waiting for the last one.
pub fn artist_photos(names: Vec<String>) -> (Vec<(String, ArtistPhoto)>, Vec<String>) {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let dir = dirs::cache_dir().unwrap_or_default().join("sonavelt");
    let read = |file: &str| -> Option<HashMap<String, ArtistPhoto>> { serde_json::from_slice(&std::fs::read(dir.join(file)).ok()?).ok() };
    // v2 also kept artists as unknown when Deezer had only been asked too often: those are asked for again
    let mut saved = read("artists-v3.json").unwrap_or_else(|| read("artists-v2.json").unwrap_or_default().into_iter().filter(|(_, a)| a.is_some()).collect());
    let mut missing: Vec<&String> = names.iter().filter(|n| !saved.contains_key(&crate::library::artist_key(n))).collect();
    let later: Vec<String> = missing.split_off(missing.len().min(PHOTOS)).into_iter().cloned().collect();
    let next = AtomicUsize::new(0);
    let found: Vec<(String, ArtistPhoto)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..6)
            .map(|_| {
                s.spawn(|| {
                    let mut got = vec![];
                    while let Some(name) = missing.get(next.fetch_add(1, Relaxed)) {
                        if let Ok(photo) = deezer_artist(name) {
                            got.push((crate::library::artist_key(name), photo));
                        }
                    }
                    got
                })
            })
            .collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    if !found.is_empty() {
        saved.extend(found);
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("artists-v3.json"), serde_json::to_vec(&saved).unwrap_or_default());
    }
    (names.iter().filter_map(|n| saved.get_key_value(&crate::library::artist_key(n)).map(|(k, v)| (k.clone(), v.clone()))).collect(), later)
}

fn deezer_artist(name: &str) -> Result<ArtistPhoto, String> {
    let find = |name: &str| Ok::<_, String>(artist_match(&deezer("search/artist", &[("q", name), ("limit", "5")])?, name));
    // as the channel calls itself Deezer finds nothing: "LanaDelReyVEVO"
    let key = crate::library::artist_key(name);
    match find(name)? {
        None if key != name.to_lowercase() => find(&key),
        found => Ok(found),
    }
}

/// The best-known artist of exactly that name with a real photo; a stranger with the same name
/// and a handful of fans would put the wrong face on the page.
fn artist_match(body: &Value, name: &str) -> ArtistPhoto {
    let same = |a: &str| a.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    body["data"].as_array()?.iter().filter_map(artist_info).filter(|a| same(&a.name) == same(name) && a.fans >= 1000).max_by_key(|a| a.fans)
}

fn artist_info(a: &Value) -> Option<ArtistInfo> {
    let photo = a["picture_xl"].as_str()?;
    // artists without a photo get Deezer's grey silhouette, whose address has no image id
    if photo.contains("/artist//") {
        return None;
    }
    Some(ArtistInfo { name: a["name"].as_str()?.to_string(), photo: photo.to_string(), id: a["id"].as_u64()?, fans: a["nb_fan"].as_u64().unwrap_or(0) })
}

/// The largest cover of an album among your files, from Deezer. Kept in the cache folder, an album it doesn't know too;
/// a failed lookup is an error and tried again. All songs of an album wait for one lookup.
pub fn album_cover(artist: &str, album: &str) -> Result<Option<String>, ()> {
    type Known = HashMap<String, std::sync::Arc<std::sync::Mutex<Option<Option<String>>>>>;
    static KNOWN: std::sync::Mutex<Option<Known>> = std::sync::Mutex::new(None);
    let file = dirs::cache_dir().unwrap_or_default().join("sonavelt").join("album-covers.json");
    let slot = {
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        let known = known.get_or_insert_with(|| {
            let saved: HashMap<String, Option<String>> = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
            saved.into_iter().map(|(k, url)| (k, std::sync::Arc::new(std::sync::Mutex::new(Some(url))))).collect()
        });
        known.entry(format!("{}/{}", crate::library::artist_key(artist), album.to_lowercase())).or_default().clone()
    };
    let mut cover = slot.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(url) = &*cover {
        return Ok(url.clone());
    }
    let quoted = |t: &str| t.replace('"', " ");
    let body: Value = WEB
        .get("https://api.deezer.com/search/album")
        .query("q", &format!("artist:\"{}\" album:\"{}\"", quoted(artist), quoted(&without_edition(album))))
        .query("limit", "25")
        .timeout(std::time::Duration::from_secs(10))
        .call()
        .map_err(|_| ())?
        .into_json()
        .map_err(|_| ())?;
    // asked too often it answers with an error, not with a list
    let url = cover_match(body["data"].as_array().ok_or(())?, artist, album);
    *cover = Some(url.clone());
    drop(cover);
    let known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    // one still being looked up is left out
    let known = known.iter().flatten().filter_map(|(k, c)| Some((k, c.try_lock().ok()?.clone()?)));
    let _ = std::fs::create_dir_all(file.parent().unwrap());
    let _ = std::fs::write(&file, serde_json::to_vec(&known.collect::<HashMap<_, _>>()).unwrap_or_default());
    Ok(url)
}

/// The cover of the album of that name by that artist, else of another edition of it. Another album's would be wrong.
fn cover_match(found: &[Value], artist: &str, album: &str) -> Option<String> {
    let plain = |t: &str| t.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let key = crate::library::artist_key;
    let theirs = found.iter().filter(|a| a["artist"]["name"].as_str().is_some_and(|n| key(n) == key(artist)));
    let rank = |a: &Value| {
        let title = a["title"].as_str()?;
        let edition = plain(title) != plain(album);
        (!edition || plain(&without_edition(title)) == plain(&without_edition(album))).then_some(edition)
    };
    let best = theirs.filter_map(|a| Some((rank(a)?, a))).min_by_key(|(edition, _)| *edition)?.1;
    // one without a cover has an address without an image id
    best["cover_xl"].as_str().filter(|u| u.starts_with("https://") && !u.contains("/cover//")).map(str::to_string)
}

/// Artists like yours, each with the one of yours that led to it: first those several of yours
/// lead to, then the best known. `yours` is (Deezer id, name), most played first.
pub fn related_artists(yours: Vec<(u64, String)>) -> Vec<(ArtistInfo, String)> {
    let lists: Vec<Vec<ArtistInfo>> = std::thread::scope(|s| {
        let jobs: Vec<_> = yours
            .iter()
            .take(12)
            .map(|(id, _)| {
                s.spawn(move || {
                    let url = format!("https://api.deezer.com/artist/{id}/related");
                    let body: Option<Value> =
                        WEB.get(&url).query("limit", "12").timeout(std::time::Duration::from_secs(10)).call().ok().and_then(|r| r.into_json().ok());
                    body.and_then(|b| b["data"].as_array().map(|d| d.iter().filter_map(artist_info).collect())).unwrap_or_default()
                })
            })
            .collect();
        jobs.into_iter().map(|j| j.join().unwrap_or_default()).collect()
    });
    rank_related(lists, &yours)
}

fn rank_related(lists: Vec<Vec<ArtistInfo>>, yours: &[(u64, String)]) -> Vec<(ArtistInfo, String)> {
    let mut tally: Vec<(ArtistInfo, String, usize)> = vec![];
    for (list, (_, because)) in lists.into_iter().zip(yours) {
        for a in list {
            if yours.iter().any(|(id, _)| *id == a.id) {
                continue;
            }
            match tally.iter_mut().find(|t| t.0.id == a.id) {
                Some(t) => t.2 += 1,
                None => tally.push((a, because.clone(), 1)),
            }
        }
    }
    tally.sort_by(|a, b| b.2.cmp(&a.2).then(b.0.fans.cmp(&a.0.fans)));
    tally.into_iter().take(24).map(|(a, because, _)| (a, because)).collect()
}

/// A YouTube playlist's title, for saving it under the same name.
pub fn youtube_playlist_title(url: &str) -> Option<String> {
    let out = youtube_command().ok()?.args(["--flat-playlist", "-I", "1", "--no-warnings", "--print", "playlist_title", "--", url]).output().ok()?;
    let title = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().to_string();
    (!title.is_empty() && title != "NA").then(|| crate::library::plain_text(&title))
}

/// YouTube Music's radio for a video: the songs it would play after it. The plain YouTube Mix
/// (`RD`) drifts into global hits within a few songs; this one stays closer to the seed. Mixes
/// never end, so only the first `n` are listed.
pub fn youtube_mix(id: &str, n: usize) -> Result<Vec<Track>, String> {
    yt_flat(&["-I", &format!("1:{n}"), &format!("https://www.youtube.com/watch?v={id}&list=RDAMVM{id}")])
}

/// yt-dlp's last words, for people: without its own label, and plainly when there was no way through.
fn yt_dlp_says(stderr: &str) -> String {
    // the reason can be followed by advice for its command line
    let last = stderr.lines().rev().find(|l| l.starts_with("ERROR: ")).or(stderr.lines().last()).unwrap_or("YouTube search failed");
    if ["Failed to resolve", "Unable to download", "Connection refused", "timed out"].iter().any(|e| last.contains(e)) {
        return "Couldn't reach YouTube".into();
    }
    if last.contains("not a bot") {
        return "YouTube refuses for now. Try again later".into();
    }
    if last.contains("available in your country") || last.contains("available from your location") {
        return "Its channel doesn't offer it in your country".into();
    }
    // "[youtube] dQw4w9WgXcQ: " is the part of yt-dlp that failed, and the video
    let last = last.trim_start_matches("ERROR: ");
    last.strip_prefix('[').and_then(|l| l.split_once("] ")?.1.split_once(": ")).map_or(last, |(_, why)| why).to_string()
}

fn yt_flat(args: &[&str]) -> Result<Vec<Track>, String> {
    // Start the session while the first search is running, before a song is selected.
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| {
        std::thread::spawn(visitor);
    });
    let out = youtube_command()?.args(["--flat-playlist", "-j", "--no-warnings"]).args(args).output().map_err(|e| format!("yt-dlp not found: {e}"))?;
    if !out.status.success() && out.stdout.is_empty() {
        return Err(yt_dlp_says(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|j| {
            Some(Track {
                title: crate::library::plain_text(j["title"].as_str()?),
                artist: crate::library::plain_text(j["channel"].as_str().or(j["uploader"].as_str()).unwrap_or("YouTube")),
                source: Source::YouTube(j["id"].as_str()?.to_string()),
                duration: j["duration"].as_f64(),
                art: None,
                album: j["album"].as_str().map(str::to_string),
            })
        })
        .collect())
}

fn yt_dir() -> std::path::PathBuf {
    dirs::cache_dir().unwrap_or_default().join("sonavelt").join("youtube")
}

pub fn playback_cache_size() -> u64 {
    walkdir::WalkDir::new(yt_dir()).into_iter().filter_map(Result::ok).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

pub fn clear_playback_cache() -> Result<u64, String> {
    // yt-dlp uses this as its working directory, including during an offline save.
    for file in std::fs::read_dir(yt_dir()).map_err(|e| e.to_string())? {
        let path = file.map_err(|e| e.to_string())?.path();
        if path.is_file() && path.extension().is_some_and(|ext| ext != "part") {
            std::fs::remove_file(path).map_err(|e| e.to_string())?;
        }
    }
    Ok(playback_cache_size())
}

fn youtube_command() -> Result<Command, String> {
    let dir = yt_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut cmd = tool("yt-dlp");
    cmd.current_dir(dir).arg("--ignore-config");
    Ok(cmd)
}

/// The visionos client skips the ~5 s "watch the ad" wait other YouTube clients get.
const FAST_CLIENT: &str = "youtube:player_client=visionos";
const BEST_AUDIO: &str = "bestaudio[protocol^=http]/bestaudio/best";

fn audio_command(id: &str, fast: bool) -> Result<Command, String> {
    let mut cmd = youtube_command()?;
    cmd.args(["--no-warnings", "--no-playlist", "--no-progress", "--socket-timeout", if fast { "5" } else { "10" }]);
    if fast {
        cmd.args(["--extractor-args", FAST_CLIENT]);
    }
    cmd.arg(format!("https://www.youtube.com/watch?v={id}"));
    Ok(cmd)
}

/// A click, a background lookup and subsequent seeks share the same in-flight requests.
pub type Address = std::sync::Arc<Stream>;

#[derive(Default)]
pub struct Stream {
    direct: std::sync::OnceLock<Vec<String>>,
    fallback: std::sync::OnceLock<Vec<String>>,
    standard: std::sync::OnceLock<Vec<String>>,
    rejected: std::sync::atomic::AtomicUsize,
}

impl Stream {
    pub fn failed(&self) -> bool {
        let (Some(direct), Some(fallback), Some(standard)) = (self.direct.get(), self.fallback.get(), self.standard.get()) else { return false };
        self.rejected.load(std::sync::atomic::Ordering::Relaxed) >= direct.len() + fallback.len() + standard.len()
    }

    pub fn resolving(&self) -> bool {
        self.direct.get().is_none()
    }
}

pub const PLAYER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
pub static PLAYER: std::sync::LazyLock<ureq::Agent> =
    std::sync::LazyLock::new(|| ureq::AgentBuilder::new().user_agent(PLAYER_UA).timeout(std::time::Duration::from_secs(3)).resolver(resolve).build());

/// For pictures, lyrics, stations and the catalogs. Kept, as a new agent would make a new connection for each request.
pub static WEB: std::sync::LazyLock<ureq::Agent> =
    std::sync::LazyLock::new(|| ureq::AgentBuilder::new().max_idle_connections(48).max_idle_connections_per_host(12).build());

/// For a video's bytes, which take as long as they take: only a silent server is given up on.
pub static MEDIA: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| {
    let wait = std::time::Duration::from_secs(8);
    // a live stream's sound and picture come from the same server, a piece of each at a time
    ureq::AgentBuilder::new().user_agent(PLAYER_UA).timeout_connect(wait).timeout_read(wait).max_idle_connections_per_host(4).resolver(resolve).build()
});

/// Remembers addresses: where a DNS server is down each lookup takes many seconds, longer than a request may.
/// Forgotten after a few minutes, since a change of network can leave the old addresses unreachable.
fn resolve(host: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    static FOUND: std::sync::Mutex<BTreeMap<String, (std::time::Instant, Vec<std::net::SocketAddr>)>> = std::sync::Mutex::new(BTreeMap::new());
    let now = std::time::Instant::now();
    if let Some(found) = FOUND.lock().ok().and_then(|f| f.get(host).filter(|(at, _)| fresh(*at, now)).map(|(_, a)| a.clone())) {
        return Ok(found);
    }
    let found: Vec<_> = std::net::ToSocketAddrs::to_socket_addrs(host)?.collect();
    if let Ok(mut f) = FOUND.lock() {
        f.insert(host.to_owned(), (now, found.clone()));
    }
    Ok(found)
}

const ADDRESS_TTL: std::time::Duration = std::time::Duration::from_secs(300);

/// Whether an address looked up at `at` may still be used at `now`.
fn fresh(at: std::time::Instant, now: std::time::Instant) -> bool {
    now.saturating_duration_since(at) < ADDRESS_TTL
}

// Share a short-lived anonymous YouTube session in memory. Never read browser cookies.
fn visitor() -> Option<String> {
    use std::io::Read;
    use std::time::Instant;
    static SESSION: std::sync::Mutex<Option<(Instant, Option<String>)>> = std::sync::Mutex::new(None);
    let mut session = SESSION.lock().ok()?;
    if let Some((at, value)) = session.as_ref()
        && at.elapsed().as_secs() < if value.is_some() { 3600 } else { 30 }
    {
        return value.clone();
    }
    let on_page = || {
        let page = PLAYER.get("https://www.youtube.com/").timeout(std::time::Duration::from_secs(12)).call().ok()?;
        let mut head = Vec::new();
        page.into_reader().take(256 * 1024).read_to_end(&mut head).ok()?;
        visitor_in(&String::from_utf8_lossy(&head))
    };
    // should the page change again: YouTube also hands one out by itself
    let value = on_page().or_else(|| {
        let web = serde_json::json!({ "context": { "client": { "clientName": "WEB", "clientVersion": "2.20260101.00.00" } } });
        let answer = PLAYER.post("https://www.youtube.com/youtubei/v1/visitor_id?prettyPrint=false").send_json(web).ok()?;
        visitor_in(&answer.into_string().ok()?)
    });
    *session = Some((Instant::now(), value.clone()));
    value
}

/// Named twice on YouTube's page: early on in the player's own settings, and in the page's, which now come after most of it.
fn visitor_in(html: &str) -> Option<String> {
    let token = ["\"visitorData\":\"", "\"VISITOR_DATA\":\""].iter().find_map(|name| Some(html.split_once(name)?.1.split_once('"')?.0))?;
    let token = token.replace("\\u003d", "=");
    (!token.is_empty() && token.len() <= 4096 && token.bytes().all(|c| c.is_ascii_graphic())).then_some(token)
}

fn player_urls(data: &Value, id: &str) -> Vec<String> {
    if data["playabilityStatus"]["status"] != "OK" || data["videoDetails"]["videoId"] != id {
        return vec![];
    }
    let Some(formats) = data["streamingData"]["adaptiveFormats"].as_array() else { return vec![] };
    // Opus and AAC have seek indexes.
    [251, 140]
        .into_iter()
        .filter_map(|itag| {
            let f = formats.iter().find(|f| f["itag"] == itag && f["audioTrack"]["audioIsDefault"] != false)?;
            media_url(f)
        })
        .collect()
}

/// Only direct HTTPS links to YouTube's media servers go to ffmpeg.
fn media_url(format: &Value) -> Option<String> {
    media(format["url"].as_str()?)
}

pub fn media(url: &str) -> Option<String> {
    let (host, _) = url.strip_prefix("https://")?.split_once('/')?;
    (host.ends_with(".googlevideo.com") && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-')) && !url.contains(char::is_whitespace))
        .then(|| url.to_owned())
}

/// A picture without sound, as YouTube serves it.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoFormat {
    pub url: String,
    pub width: usize,
    pub height: usize,
    pub fps: u32,
    pub vp9: bool,
    /// In pieces from a list (HLS), which YouTube still sends when it refuses the plain files.
    pub pieces: bool,
}

/// Whether an address of YouTube's is the list of a stream that's live, which grows while it's read.
pub fn is_live(url: &str) -> bool {
    url.contains(".googlevideo.com/") && url.contains("/hls_playlist/") && url.contains("/live/1/")
}

/// What a stream that's live comes in: its sound, best first, and its pictures. The usual formats hold only a few seconds
/// of it each.
fn live(data: &Value, id: &str) -> Option<(Vec<String>, Vec<VideoFormat>)> {
    if data["playabilityStatus"]["status"] != "OK" || data["videoDetails"]["videoId"] != id || data["videoDetails"]["isLive"] != true {
        return None;
    }
    let list = data["streamingData"]["hlsManifestUrl"].as_str().and_then(media)?;
    Some(parse_live(&PLAYER.get(&list).call().ok()?.into_string().ok()?))
}

fn parse_live(list: &str) -> (Vec<String>, Vec<VideoFormat>) {
    let said = |line: &str, key: &str| Some(line.split_once(&format!("{key}="))?.1.split([',', '"']).next()?.to_owned());
    let (mut sound, mut pictures) = (vec![], vec![]);
    let mut lines = list.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("#EXT-X-MEDIA:") && line.contains("TYPE=AUDIO") {
            sound.extend(line.split_once("URI=\"").and_then(|(_, u)| media(u.split('"').next()?)));
        } else if line.starts_with("#EXT-X-STREAM-INF:") && line.contains("\"avc1") && !line.contains("VIDEO-RANGE=PQ") && !line.contains("VIDEO-RANGE=HLG") {
            let picture = || {
                let (w, h) = said(line, "RESOLUTION")?.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))?;
                let fps = said(line, "FRAME-RATE").and_then(|f| f.parse::<f64>().ok()).unwrap_or(30.0).round().clamp(1.0, 60.0) as u32;
                let fits = (16..=8192).contains(&w) && (16..=8192).contains(&h);
                fits.then_some(VideoFormat { url: media(lines.next()?)?, width: w, height: h, fps, vp9: false, pieces: true })
            };
            pictures.extend({ picture }());
        }
    }
    // the one with the most bits comes last
    sound.reverse();
    // each comes once for every quality of the sound
    pictures.dedup_by(|a, b| a.url == b.url);
    (sound, pictures)
}

/// Whether a stream that broke off is still going, asked anew. None when YouTube doesn't say.
pub fn still_live(id: &str) -> Option<bool> {
    ANSWERS.lock().ok()?.retain(|(of, ..)| of != id);
    let answer = player_answer(id)?;
    if answer["videoDetails"]["isLive"] != true {
        return Some(false);
    }
    // it's called live a little longer than it is, and its last seconds would play again
    let list = PLAYER.get(live(&answer, id)?.0.first()?).call().ok()?.into_string().ok()?;
    Some(!list.contains("#EXT-X-ENDLIST"))
}

impl VideoFormat {
    /// What YouTube calls 720p: the short side, so an upright video counts the same.
    pub fn quality(&self) -> usize {
        self.width.min(self.height)
    }
}

/// The pictures and subtitles YouTube has of a video. Empty when it refuses or can't be reached.
#[derive(Default)]
pub struct Looks {
    pub formats: Vec<VideoFormat>,
    pub captions: Vec<Caption>,
}

pub fn video_looks(id: &str) -> Looks {
    let Some(a) = player_answer(id) else { return Looks::default() };
    // the subtitles of a live stream come in pieces too, which `subtitles` doesn't read
    live(&a, id)
        .map_or_else(|| Looks { formats: parse_video_formats(&a, id), captions: parse_captions(&a) }, |(_, formats)| Looks { formats, captions: vec![] })
}

fn parse_captions(data: &Value) -> Vec<Caption> {
    let tracks = data["captions"]["playerCaptionsTracklistRenderer"]["captionTracks"].as_array().map(Vec::as_slice).unwrap_or_default();
    let name = |t: &Value| t["name"]["simpleText"].as_str().or(t["name"]["runs"][0]["text"].as_str()).unwrap_or_default().to_owned();
    tracks
        .iter()
        .filter_map(|t| {
            let url = t["baseUrl"].as_str().filter(|u| u.starts_with("https://www.youtube.com/"))?;
            Some(Caption { lang: t["languageCode"].as_str()?.to_owned(), name: name(t), auto: t["kind"] == "asr", url: url.to_owned() })
        })
        .collect()
}

fn parse_video_formats(data: &Value, id: &str) -> Vec<VideoFormat> {
    if data["playabilityStatus"]["status"] != "OK" || data["videoDetails"]["videoId"] != id {
        return vec![];
    }
    let formats = data["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
    formats
        .iter()
        .filter_map(|f| {
            let mime = f["mimeType"].as_str()?;
            // not VP9 profile 2, which is HDR
            let vp9 = mime.contains("\"vp9\"") || mime.contains("\"vp09.00");
            if !mime.starts_with("video/") || !(vp9 || mime.contains("\"avc1")) {
                return None;
            }
            let side = |k: &str| f[k].as_u64().filter(|n| (16..=8192).contains(n)).map(|n| n as usize);
            let fps = f["fps"].as_u64().unwrap_or(30).clamp(1, 60) as u32;
            Some(VideoFormat { url: media_url(f)?, width: side("width")?, height: side("height")?, fps, vp9, pieces: false })
        })
        .collect()
}

/// `video_looks` as yt-dlp finds them: it takes a few seconds, but works when YouTube refuses the quick way.
pub fn slow_looks(id: &str) -> Looks {
    let Ok(mut cmd) = audio_command(id, false) else { return Looks::default() };
    let list = "%(formats.:.{url,width,height,fps,vcodec,protocol,dynamic_range})j";
    let Ok(out) = cmd.args(["--extractor-retries", "0", "--retries", "1", "-O", list, "-O", "%(subtitles)j", "-O", "%(automatic_captions)j"]).output() else {
        return Looks::default();
    };
    let mut lines = out.stdout.split(|b| *b == b'\n').map(|l| serde_json::from_slice(l).unwrap_or_default());
    let mut next = || lines.next().unwrap_or_default();
    let formats = parse_slow_formats(&next());
    let captions = [slow_captions(&next(), false), slow_captions(&next(), true)].concat();
    Looks { formats, captions }
}

/// Subtitles by language. Of those YouTube heard only the one it wrote down counts, not its translations.
fn slow_captions(all: &Value, auto: bool) -> Vec<Caption> {
    let read = |(lang, kinds): (&String, &Value)| {
        let lang = if auto { lang.strip_suffix("-orig")? } else { lang };
        let kind = kinds.as_array()?.iter().find(|k| k["ext"] == "json3")?;
        // without a format named YouTube sends the one `subtitles` reads
        let url = kind["url"].as_str().filter(|u| u.starts_with("https://www.youtube.com/"))?.replace("&fmt=json3", "");
        let name = kind["name"].as_str().unwrap_or(lang);
        let name = if auto { format!("{} (auto-generated)", name.trim_end_matches(" (Original)")) } else { name.to_owned() };
        Some(Caption { lang: lang.to_owned(), name, auto, url })
    };
    all.as_object().into_iter().flatten().filter_map(read).collect()
}

fn parse_slow_formats(list: &Value) -> Vec<VideoFormat> {
    let formats = list.as_array().map(Vec::as_slice).unwrap_or_default();
    formats
        .iter()
        .filter_map(|f| {
            let codec = f["vcodec"].as_str()?;
            let vp9 = codec == "vp9" || codec.starts_with("vp09.00");
            let pieces = match f["protocol"].as_str()? {
                "https" => false,
                "m3u8_native" | "m3u8" => true,
                _ => return None,
            };
            if !(vp9 || codec.starts_with("avc1")) || f["dynamic_range"].as_str().is_some_and(|r| r != "SDR") {
                return None;
            }
            let side = |k: &str| f[k].as_u64().filter(|n| (16..=8192).contains(n)).map(|n| n as usize);
            let fps = f["fps"].as_f64().unwrap_or(30.0).round().clamp(1.0, 60.0) as u32;
            Some(VideoFormat { url: media_url(f)?, width: side("width")?, height: side("height")?, fps, vp9, pieces })
        })
        .collect()
}

/// Best first for a picture shown `height` pixels tall: the largest that isn't larger, whole files first, VP9 before
/// H.264 (smaller, so a jump shows sooner, and in every ffmpeg).
pub fn video_choices(formats: &[VideoFormat], height: u32) -> Vec<&VideoFormat> {
    let mut fit: Vec<_> = formats.iter().filter(|f| f.quality() <= height as usize).collect();
    if fit.is_empty() {
        fit.extend(formats.iter().min_by_key(|f| f.quality()));
    }
    fit.sort_by_key(|f| std::cmp::Reverse((f.quality(), !f.pieces, f.vp9)));
    fit
}

fn player(id: &str) -> Option<Vec<String>> {
    let answer = player_answer(id)?;
    Some(live(&answer, id).map_or_else(|| player_urls(&answer, id), |(sound, _)| sound))
}

/// The audio address of a video, looked up now.
pub fn audio_url(id: &str) -> Option<String> {
    player(id)?.pop()
}

/// The album recording of a song on YouTube Music: its id and audio address, by being as long as `length`. `Err` when
/// YouTube can't be reached.
pub fn recording(artist: &str, title: &str, length: f64) -> Result<Option<(String, String)>, ()> {
    let q: String = format!("{artist} {title}").split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("+");
    let mut search = youtube_command().map_err(|_| ())?;
    let out = search.args(["--flat-playlist", "-j", "--no-warnings", "-I", "1:6"]).arg(format!("https://music.youtube.com/search?q={q}#songs")).output();
    let ids: Vec<String> = String::from_utf8_lossy(&out.map_err(|_| ())?.stdout)
        .lines()
        .filter_map(|l| Some(serde_json::from_str::<Value>(l).ok()?["id"].as_str()?.to_string()))
        .collect();
    if ids.is_empty() {
        return Err(());
    }
    let mut unsure = false;
    for id in ids {
        let answer = player_answer(&id).ok_or(())?;
        match answer["videoDetails"]["lengthSeconds"].as_str().and_then(|s| s.parse::<f64>().ok()) {
            Some(secs) if (secs - length).abs() > 2.0 => {}
            // refused or without an address: this may have been the one, so "no recording" isn't certain
            _ => match player_urls(&answer, &id).pop() {
                Some(url) => return Ok(Some((id, url))),
                None => unsure = true,
            },
        }
    }
    // not every album version is on YouTube Music everywhere: any upload as long that isn't an edit itself
    let mut search = youtube_command().map_err(|_| ())?;
    let out = search.args(["--flat-playlist", "-j", "--no-warnings"]).arg(format!("ytsearch10:{artist} {title} audio")).output().map_err(|_| ())?;
    let same = |v: &Value| v["duration"].as_f64().is_some_and(|d| (d - length).abs() <= 2.0) && !speed_edit(v["title"].as_str().unwrap_or_default());
    let found = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find(same);
    match found.as_ref().and_then(|v| v["id"].as_str()) {
        Some(id) => audio_url(id).map(|url| Some((id.to_owned(), url))).ok_or(()),
        None if unsure => Err(()),
        None => Ok(None),
    }
}

type Answer = std::sync::Arc<std::sync::OnceLock<Option<Value>>>;
static ANSWERS: std::sync::Mutex<Vec<(String, std::time::Instant, Answer)>> = std::sync::Mutex::new(Vec::new());

/// What YouTube's player says of a video. Its sound, its picture and a look ahead share one answer: asked too often,
/// YouTube refuses.
fn player_answer(id: &str) -> Option<Value> {
    let answer = {
        let mut last = ANSWERS.lock().ok()?;
        // a refusal isn't kept: the next try may do better
        last.retain(|(_, at, a)| at.elapsed().as_secs() < 600 && a.get().is_none_or(|a| a.as_ref().is_some_and(|a| a["streamingData"].is_object())));
        match last.iter().find(|(of, ..)| of == id) {
            Some((.., a)) => a.clone(),
            None => {
                let excess = last.len().saturating_sub(5);
                last.drain(..excess);
                last.push((id.to_owned(), std::time::Instant::now(), Answer::default()));
                last.last()?.2.clone()
            }
        }
    };
    answer.get_or_init(|| ask_player(id)).clone()
}

fn ask_player(id: &str) -> Option<Value> {
    let visitor = visitor()?;
    let body = serde_json::json!({
        "videoId": id,
        "context": { "client": {
            "clientName": "VISIONOS", "clientVersion": "1.02", "hl": "en",
            "deviceMake": "Apple", "deviceModel": "RealityDevice17,1", "osName": "visionOS",
            "osVersion": "26.5.23O471", "userAgent": PLAYER_UA, "visitorData": visitor,
        }}
    });
    let response = PLAYER
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .set("Origin", "https://www.youtube.com")
        .set("X-YouTube-Client-Name", "101")
        .set("X-YouTube-Client-Version", "1.02")
        .set("X-Goog-Visitor-Id", &visitor)
        .send_json(body)
        .ok()?;
    let answer: Value = response.into_json().ok()?;
    if answer["playabilityStatus"]["status"] == "LOGIN_REQUIRED" {
        refused();
    }
    Some(answer)
}

static REFUSED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

pub fn refused() {
    if let Ok(mut at) = REFUSED.lock() {
        *at = Some(std::time::Instant::now());
    }
}

/// YouTube just refused, which it does after many questions in a short time: nothing is looked up ahead for a while,
/// so what you pick has the better chance.
pub fn refused_lately() -> bool {
    REFUSED.lock().is_ok_and(|at| at.is_some_and(|at| at.elapsed().as_secs() < 300))
}

pub fn youtube_urls<'a>(id: &str, address: &'a Address) -> &'a [String] {
    address.direct.get_or_init(|| player(id).unwrap_or_default())
}

fn stream_urls(output: &str) -> Vec<String> {
    let mut urls = Vec::new();
    for url in output.lines().map(str::trim) {
        if url.starts_with("https://") && !url.contains(char::is_whitespace) && urls.iter().all(|other| other != url) {
            urls.push(url.to_owned());
        }
    }
    urls
}

/// Remember rejected formats so seeking starts with the same stream that played.
pub fn play_stream(id: &str, address: &Address, mut play: impl FnMut(&str) -> bool, cancelled: impl Fn() -> bool) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    let mut index = 0;
    if cancelled() {
        return false;
    }
    // addresses that are refused would be again if yt-dlp got them the same way: its own way goes first then
    let ways: [for<'a> fn(&str, &'a Address) -> &'a [String]; 3] =
        if youtube_urls(id, address).is_empty() { [youtube_urls, fallback_urls, standard_urls] } else { [youtube_urls, standard_urls, fallback_urls] };
    for resolve in ways {
        if cancelled() {
            return false;
        }
        for url in resolve(id, address) {
            index += 1;
            if address.rejected.load(Relaxed) >= index {
                continue;
            }
            if cancelled() {
                return false;
            }
            if play(url) {
                return true;
            }
            if !cancelled() {
                address.rejected.fetch_max(index, Relaxed);
            }
        }
    }
    false
}

fn fallback_urls<'a>(id: &str, address: &'a Address) -> &'a [String] {
    address.fallback.get_or_init(|| extract_urls(id, true))
}

// Keep a seekable URL even when only yt-dlp's default client works. A pipe must start over on every seek.
fn standard_urls<'a>(id: &str, address: &'a Address) -> &'a [String] {
    address.standard.get_or_init(|| extract_urls(id, false))
}

fn extract_urls(id: &str, fast: bool) -> Vec<String> {
    let formats = if fast {
        format!("{BEST_AUDIO},bestaudio[protocol^=http][ext=m4a]/bestaudio/best")
    } else {
        // Include audio-only HLS as a seekable backup when direct TVHTML5 links return 403.
        format!("{BEST_AUDIO},bestaudio[protocol^=m3u8]")
    };
    let Ok(mut cmd) = audio_command(id, fast) else { return vec![] };
    let Ok(out) = cmd.args(["--extractor-retries", "0", "--retries", "1", "-f", &formats, "-g"]).output() else {
        return vec![];
    };
    stream_urls(&String::from_utf8_lossy(&out.stdout))
}

/// Retry a rejected direct URL through yt-dlp's own HTTP client, with pipe backpressure.
pub fn youtube_pipe(id: &str) -> Result<std::process::Child, String> {
    audio_command(id, false)?.args(["-f", BEST_AUDIO, "-q", "-o", "-"]).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())
}

/// Why a pipe brought nothing to play, if yt-dlp gave a reason. ffmpeg only knows that nothing came.
pub fn pipe_error(stderr: &str) -> Option<String> {
    // that one is ffmpeg having ended first
    (stderr.contains("ERROR: ") && !stderr.contains("Broken pipe")).then(|| yt_dlp_says(stderr))
}

/// Whether YouTube can be reached: a TCP connection to it, no request sent.
pub fn online() -> bool {
    use std::net::{TcpStream, ToSocketAddrs};
    let Some(addr) = ("www.youtube.com", 443).to_socket_addrs().ok().and_then(|mut a| a.next()) else { return false };
    TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(4)).is_ok()
}

pub fn offline_path(id: &str) -> Option<PathBuf> {
    if id.len() != 11 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return None;
    }
    Some(dirs::data_local_dir()?.join("sonavelt").join("downloads").join(format!("{id}.audio")))
}

pub fn download(id: &str) -> Result<(), String> {
    let file = offline_path(id).ok_or("Invalid download path")?;
    if file.is_file() {
        return Ok(());
    }
    std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
    let part = file.with_extension("part");
    let result = download_to(id, &part).and_then(|()| std::fs::rename(&part, &file).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

fn download_to(id: &str, part: &Path) -> Result<(), String> {
    // Reuse complete files from earlier versions, even without a network connection.
    for ext in ["audio", "webm", "m4a", "opus", "mp4"] {
        let old = yt_dir().join(format!("{id}.{ext}"));
        if old.metadata().is_ok_and(|m| m.len() > 0 && m.is_file()) {
            std::fs::copy(old, part).map_err(|e| e.to_string())?;
            return Ok(());
        }
    }
    for fast in [true, false] {
        let dest = std::fs::File::create(part).map_err(|e| e.to_string())?;
        let out = audio_command(id, fast)?
            .args(["-f", BEST_AUDIO, "--abort-on-unavailable-fragments", "-q", "-o", "-"])
            .stdout(dest)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() && part.metadata().is_ok_and(|m| m.len() > 0) {
            return Ok(());
        }
    }
    Err("Couldn't download audio".into())
}

pub fn remove_download(id: &str) -> Result<(), String> {
    match std::fs::remove_file(offline_path(id).ok_or("Invalid download path")?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// The song a station is playing right now, from the stream's ICY metadata. Reads only up to
/// the first metadata block (a few KB), so it's cheap to call every so often.
pub fn radio_now(url: &str) -> Option<String> {
    use std::io::Read;
    let resp = WEB.get(url).set("User-Agent", RADIO_UA).set("Icy-MetaData", "1").timeout(std::time::Duration::from_secs(10)).call().ok()?;
    let every: u64 = resp.header("icy-metaint")?.trim().parse().ok()?;
    let mut r = resp.into_reader();
    std::io::copy(&mut (&mut r).take(every), &mut std::io::sink()).ok()?;
    let mut len = [0u8];
    r.read_exact(&mut len).ok()?;
    let mut meta = vec![0; len[0] as usize * 16];
    r.read_exact(&mut meta).ok()?;
    parse_icy(&String::from_utf8_lossy(&meta))
}

/// `StreamTitle='Artist - Song';StreamUrl='';` -> "Artist - Song"
fn parse_icy(meta: &str) -> Option<String> {
    let title = meta.split("StreamTitle='").nth(1)?.split("';").next()?.trim();
    // some stations put their web address there instead of a song ("Tracklist: https://...")
    let link = title.contains("://") || title.contains("www.");
    (!title.is_empty() && title != "-" && !link).then(|| crate::library::plain_text(title))
}

/// Hand-picked stations that are reliably great.
pub fn curated_radios() -> Vec<Track> {
    [
        ("Groove Salad", "SomaFM · ambient downtempo", "https://ice1.somafm.com/groovesalad-128-mp3", "https://somafm.com/img3/groovesalad-400.jpg"),
        ("Drone Zone", "SomaFM · atmospheric", "https://ice1.somafm.com/dronezone-128-mp3", "https://somafm.com/img3/dronezone-400.jpg"),
        ("Secret Agent", "SomaFM · spy lounge", "https://ice1.somafm.com/secretagent-128-mp3", "https://somafm.com/img3/secretagent-400.jpg"),
        ("DEF CON Radio", "SomaFM · hacker beats", "https://ice1.somafm.com/defcon-128-mp3", "https://somafm.com/img3/defcon-400.jpg"),
        ("Lush", "SomaFM · sensual vocals", "https://ice1.somafm.com/lush-128-mp3", "https://somafm.com/img3/lush-400.jpg"),
        ("Radio Paradise", "eclectic rock & more", "https://stream.radioparadise.com/mp3-192", "https://radioparadise.com/android-chrome-512x512.png"),
        (
            "FIP",
            "Radio France · jazz/world/everything",
            "https://icecast.radiofrance.fr/fip-midfi.mp3",
            "https://upload.wikimedia.org/wikipedia/commons/thumb/1/16/FIP_logo_2021.svg/960px-FIP_logo_2021.svg.png",
        ),
        (
            "FIP Groove",
            "Radio France · funk & soul",
            "https://icecast.radiofrance.fr/fipgroove-midfi.mp3",
            "https://upload.wikimedia.org/wikipedia/commons/thumb/1/16/FIP_logo_2021.svg/960px-FIP_logo_2021.svg.png",
        ),
        (
            "KEXP 90.3",
            "Seattle · indie",
            "https://kexp-mp3-128.streamguys1.com/kexp128.mp3",
            "https://upload.wikimedia.org/wikipedia/commons/thumb/d/dd/KEXP_logo_%28black_on_orange%29.svg/960px-KEXP_logo_%28black_on_orange%29.svg.png",
        ),
        ("NTS 1", "London · underground", "https://stream-relay-geo.ntslive.net/stream", "http://cdn-profiles.tunein.com/s150238/images/logog.jpg"),
        ("Nightride FM", "synthwave", "https://stream.nightride.fm/nightride.mp3", "https://nightride.fm/android-chrome-512x512.png"),
        ("Chillsynth", "chill synthwave", "https://stream.nightride.fm/chillsynth.mp3", "https://nightride.fm/android-chrome-512x512.png"),
        ("Jazz24", "straight-ahead jazz", "https://live.wostreaming.net/direct/ppm-jazz24mp3-ibc1", "http://cdn-profiles.tunein.com/s34682/images/logog.jpg"),
        ("Indie Pop Rocks", "SomaFM · indie pop", "https://ice1.somafm.com/indiepop-128-mp3", "https://somafm.com/img3/indiepop-400.jpg"),
        ("Boot Liquor", "SomaFM · americana", "https://ice1.somafm.com/bootliquor-128-mp3", "https://somafm.com/img3/bootliquor-400.jpg"),
        ("Space Station Soma", "SomaFM · space electronica", "https://ice1.somafm.com/spacestation-128-mp3", "https://somafm.com/img3/spacestation-400.jpg"),
        ("Seven Inch Soul", "SomaFM · vintage soul", "https://ice1.somafm.com/7soul-128-mp3", "https://somafm.com/img3/7soul-400.jpg"),
        ("Sonic Universe", "SomaFM · jazz from far out", "https://ice1.somafm.com/sonicuniverse-128-mp3", "https://somafm.com/img3/sonicuniverse-400.jpg"),
        ("Beat Blender", "SomaFM · deep house", "https://ice1.somafm.com/beatblender-128-mp3", "https://somafm.com/img3/beatblender-400.jpg"),
        ("Fluid", "SomaFM · instrumental hip-hop", "https://ice1.somafm.com/fluid-128-mp3", "https://somafm.com/img3/fluid-400.jpg"),
        ("Suburbs of Goa", "SomaFM · desi beats", "https://ice1.somafm.com/suburbsofgoa-128-mp3", "https://somafm.com/img3/suburbsofgoa-400.jpg"),
        ("Folk Forward", "SomaFM · indie folk", "https://ice1.somafm.com/folkfwd-128-mp3", "https://somafm.com/img3/folkfwd-400.jpg"),
        (
            "Radio Meuh",
            "France · grooves from everywhere",
            "https://radiomeuh.ice.infomaniak.ch/radiomeuh-128.mp3",
            "http://cdn-radiotime-logos.tunein.com/s96629g.png",
        ),
        ("WFMU", "New Jersey · freeform", "https://stream0.wfmu.org/freeform-128k", "http://cdn-profiles.tunein.com/s28808/images/logog.jpg"),
        (
            "BBC Radio 1",
            "UK · pop & dance",
            "https://as-hls-ww-live.akamaized.net/pool_01505109/live/ww/bbc_radio_one/bbc_radio_one.isml/bbc_radio_one-audio%3d96000.norewind.m3u8",
            "https://cdn-radiotime-logos.tunein.com/s24939g.png",
        ),
    ]
    .into_iter()
    .map(|(name, desc, url, art)| Track {
        title: name.into(),
        artist: desc.into(),
        source: Source::Radio(url.into()),
        duration: None,
        art: Some(art.into()),
        album: None,
    })
    .collect()
}

/// Where a station list (Most loved, a genre) is kept between visits; name searches aren't kept.
fn radio_list_file(query: &str, by_tag: bool) -> Option<std::path::PathBuf> {
    let name = if query.is_empty() {
        "most-loved".to_string()
    } else if by_tag {
        format!("tag-{}", query.replace(|c: char| !c.is_alphanumeric(), "-"))
    } else {
        return None;
    };
    Some(dirs::cache_dir()?.join("sonavelt").join("radio").join(format!("{name}.json")))
}

/// Saved station lists are a day old or missing: time to fetch them all again in the background.
pub fn radio_lists_stale() -> bool {
    let age = radio_list_file("", false).and_then(|f| std::fs::metadata(f).ok()?.modified().ok()?.elapsed().ok());
    age.is_none_or(|a| a.as_secs() > 24 * 3600)
}

/// The station list from the last visit, to show at once while a fresh one loads.
pub fn radio_cached(query: &str, by_tag: bool) -> Option<Vec<Track>> {
    serde_json::from_slice(&std::fs::read(radio_list_file(query, by_tag)?).ok()?).ok()
}

/// Search radio-browser.info by tag (genre) or name; empty query = most voted worldwide.
pub fn radio_search(query: &str, by_tag: bool) -> Result<Vec<Track>, String> {
    let base = "https://de1.api.radio-browser.info/json/stations";
    let req = if query.is_empty() {
        WEB.get(&format!("{base}/topvote/80")).query("hidebroken", "true")
    } else {
        WEB.get(&format!("{base}/search"))
            .query(if by_tag { "tag" } else { "name" }, query)
            .query("order", "votes")
            .query("reverse", "true")
            .query("hidebroken", "true")
            .query("limit", "80")
    };
    let list: Vec<Value> = req.set("User-Agent", UA).call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    // a name search is a station you asked for; lists and genres should hold music only
    let stations: Vec<Track> = list.iter().filter(|s| !query.is_empty() && !by_tag || music_station(s)).filter_map(station).collect();
    let stations = playable_stations(stations);
    if let Some(file) = radio_list_file(query, by_tag)
        && let Ok(json) = serde_json::to_vec(&stations)
    {
        let _ = std::fs::create_dir_all(file.parent().unwrap());
        let _ = std::fs::write(file, json);
    }
    Ok(stations)
}

/// Tags of talk, news, sport and religious stations.
const TALK: &[&str] = &[
    "news",
    "talk",
    "politics",
    "political",
    "information",
    "info",
    "sport",
    "sports",
    "culture",
    "religion",
    "religious",
    "quran",
    "coran",
    "islamic",
    "sermon",
    "comedy",
    "новости",
    "اسلامي",
    "دين",
];

/// A station that plays music: tagged (untagged ones are often talk), and with no talk or news tag.
fn music_station(s: &Value) -> bool {
    let tags = s["tags"].as_str().unwrap_or("").to_lowercase();
    !tags.trim().is_empty() && !tags.split(|c: char| !c.is_alphanumeric()).any(|w| TALK.contains(&w))
}

fn station(s: &Value) -> Option<Track> {
    let url = s["url_resolved"].as_str().filter(|u| is_web(u))?;
    let tags: Vec<&str> = s["tags"].as_str().unwrap_or("").split(',').filter(|t| !t.is_empty()).take(3).collect();
    let country = s["countrycode"].as_str().unwrap_or("");
    // logo candidates, best first: the listed logo, then the station's website to find one on
    let art: Vec<&str> = [s["favicon"].as_str(), s["homepage"].as_str()].into_iter().flatten().filter(|u| is_web(u)).collect();
    Some(Track {
        title: s["name"].as_str()?.trim().to_string(),
        artist: [country.to_string(), tags.join(", ")].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · "),
        source: Source::Radio(url.to_string()),
        duration: None,
        art: (!art.is_empty()).then(|| art.join(" ")),
        album: None,
    })
}

/// Radio-browser still lists some streams that have moved or died. Check them together, keeping the directory's order.
fn playable_stations(stations: Vec<Track>) -> Vec<Track> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = stations.into_iter().map(|t| s.spawn(move || (stream_alive(&t.source) != Some(false)).then_some(t))).collect();
        jobs.into_iter().filter_map(|j| j.join().ok().flatten()).collect()
    })
}

/// Does this stream answer? `Some(false)` only when it surely won't (an HTTP error, no such
/// host, refused); slow or odd servers are given the benefit of the doubt.
fn stream_alive(source: &Source) -> Option<bool> {
    let Source::Radio(url) = source else { return Some(true) };
    match OUTSIDE.get(url).set("User-Agent", RADIO_UA).timeout(std::time::Duration::from_secs(5)).call() {
        Ok(_) => Some(true),
        Err(ureq::Error::Status(code, _)) => Some(code < 400),
        Err(ureq::Error::Transport(t)) => match t.kind() {
            ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed => Some(false),
            _ => None,
        },
    }
}

/// A working stream for a station whose address stopped answering: radio-browser often lists
/// the same station more than once, under its old and new addresses.
pub fn station_moved(name: &str, dead: &str) -> Option<Track> {
    let list: Vec<Value> = WEB
        .get("https://de1.api.radio-browser.info/json/stations/search")
        .set("User-Agent", UA)
        .query("name", name)
        .query("name_exact", "true")
        .query("hidebroken", "true")
        .query("order", "votes")
        .query("reverse", "true")
        .call()
        .ok()?
        .into_json()
        .ok()?;
    list.iter().filter_map(station).filter(|t| t.source != Source::Radio(dead.to_string())).find(|t| stream_alive(&t.source) == Some(true))
}

/// A song's words. Synced ones also keep LRCLIB's own timings (`raw`, for the album recording of `length` seconds), so
/// they can be fitted to the upload by its sound.
pub struct Lyrics {
    pub synced: bool,
    pub lines: Vec<(f64, String)>,
    /// The words of each line, where they were timed too
    pub words: Vec<Vec<crate::words::Word>>,
    /// How many seconds of the upload one of the recording takes
    pub pace: f64,
    pub raw: Vec<(f64, String)>,
    pub length: f64,
    pub artist: String,
    pub title: String,
}

impl Default for Lyrics {
    fn default() -> Self {
        Self { synced: false, lines: vec![], words: vec![], pace: 1.0, raw: vec![], length: 0.0, artist: String::new(), title: String::new() }
    }
}

pub fn lyrics(t: &Track) -> Result<Lyrics, String> {
    // the search drops "(Instrumental)" with the other brackets, and would find the sung version's words
    if plain(&t.title).to_lowercase().contains("instrumental") {
        return Err("No lyrics: instrumental".into());
    }
    let (mut artist, mut title) = clean_title(t);
    let search = |query: &[(&str, &str)]| -> Result<Vec<Value>, String> {
        let mut req = WEB.get("https://lrclib.net/api/search").set("User-Agent", UA);
        for (k, v) in query {
            req = req.query(k, v);
        }
        req.call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())
    };
    let channel = t.artist.trim_end_matches(" - Topic");
    let sure = artist != channel || t.title.contains(" - ") && !speed_edit(&t.title);
    let pick = |hits: &[Value], artist: &str, title: &str| {
        let length = if speed_edit(&t.title) { usual_length(hits, artist, title) } else { t.duration };
        let hit = best_lyrics(hits, artist, sure, title, length)?;
        // the words may have been timed for another entry of the same song
        let by = |h: &Value| crate::library::artist_key(h["artistName"].as_str().unwrap_or_default());
        let files = hits.iter().filter(|h| h["hasWordSync"] == true && names(h, title) && by(h) == by(hit));
        Some((hit.clone(), files.filter_map(|h| h["lyricsfile"].as_str().map(str::to_owned)).collect::<Vec<_>>()))
    };
    let mut hits = if artist.is_empty() { vec![] } else { search(&[("track_name", &title), ("artist_name", lead(&artist))])? };
    // "poker face - lady gaga": when few know it this way round, the other way may be the song
    if hits.len() < 10 && artist != channel {
        let swapped = search(&[("track_name", &artist), ("artist_name", lead(&title))])?;
        if swapped.len() > hits.len() {
            hits = swapped;
            (artist, title) = (lead(&title).to_owned(), artist);
        }
    }
    let mut hit = pick(&hits, &artist, &title);
    // the channel isn't always the artist (lyrics channels, re-uploads)
    for q in [format!("{artist} {title}"), title.clone()] {
        if hit.is_none() {
            hit = pick(&search(&[("q", &q)])?, &artist, &title);
        }
    }
    let (hit, files) = hit.ok_or("No lyrics found")?;
    lyrics_from_hit(t, &hit, &files)
}

/// The singer without the guests: lyrics are listed under the one or with them all.
fn lead(artist: &str) -> &str {
    [" ft.", " ft ", " feat"].iter().filter_map(|w| artist.find(w)).min().map_or(artist, |i| artist[..i].trim())
}

/// Styled letters (𝘴𝘭𝘰𝘸𝘦𝘥, ｓｌｏｗｅｄ, "s l o w e d") as plain ones: uploaders write tags in them to stand out.
fn plain(s: &str) -> String {
    let s: String = s
        .chars()
        .map(|c| match c as u32 {
            n @ 0x1D400..=0x1D6A3 => {
                let i = ((n - 0x1D400) % 52) as u8;
                (if i < 26 { b'A' + i } else { b'a' + i - 26 }) as char
            }
            n @ 0x1D7CE..=0x1D7FF => (b'0' + ((n - 0x1D7CE) % 10) as u8) as char,
            n @ 0xFF01..=0xFF5E => char::from_u32(n - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect();
    // three letters or more with a space between each are one word; two spaces part words
    let tokens: Vec<&str> = s.split(' ').collect();
    let letter = |t: &&str| t.chars().count() <= 3 && t.chars().filter(|c| c.is_alphanumeric()).count() == 1; // "(s" too
    let words: Vec<String> = tokens.chunk_by(|a, b| letter(a) && letter(b)).map(|run| run.join(if run.len() > 2 { "" } else { " " })).collect();
    words.join(" ")
}

pub fn speed_edit(title: &str) -> bool {
    let lower = plain(title).to_lowercase().replace('-', " ");
    ["slowed", "slower", "sped up", "speed up", "nightcore"].iter().any(|s| lower.contains(s))
}

fn lyrics_from_hit(t: &Track, hit: &Value, files: &[String]) -> Result<Lyrics, String> {
    if let Some(synced) = hit["syncedLyrics"].as_str() {
        let mut raw = parse_lrc(synced);
        let mut words = vec![];
        if let Some(sheet) = crate::words::best(files.iter().map(String::as_str), &raw) {
            (raw, words) = (sheet.lines, sheet.words);
        }
        let mut lines = raw.clone();
        let mut pace = 1.0;
        // Only a speed edit stretches the entire recording. A video intro or outro doesn't.
        let mut reliable = true;
        if let (Some(actual), Some(original)) = (t.duration, hit["duration"].as_f64())
            && actual > 0.0
            && original > 0.0
            && (actual - original).abs() > 2.0
        {
            // reverb rings on for a few seconds after the music ends: not part of the stretch
            let tail = if plain(&t.title).to_lowercase().contains("reverb") { 2.5 } else { 0.0 };
            let ratio = (actual - tail) / original;
            if speed_edit(&t.title) && (0.65..=1.5).contains(&ratio) {
                pace = ratio;
                for (ts, _) in &mut lines {
                    *ts *= ratio;
                }
            } else {
                reliable = (actual - original).abs() < 8.0;
            }
        }
        if !lines.is_empty() {
            let name = |k: &str| hit[k].as_str().unwrap_or_default().to_string();
            let length = hit["duration"].as_f64().unwrap_or(0.0);
            return Ok(Lyrics { synced: reliable, lines, words, pace, raw, length, artist: name("artistName"), title: name("trackName") });
        }
    }
    let plain = hit["plainLyrics"].as_str().filter(|s| !s.trim().is_empty()).ok_or("No lyrics found")?;
    Ok(Lyrics { lines: plain.lines().map(|l| (0.0, l.to_string())).collect(), ..Default::default() })
}

/// Whether a hit is a song of this name, or has it in its own ("Lady Gaga - Poker Face").
fn names(hit: &Value, title: &str) -> bool {
    let key = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let want = key(title);
    !want.is_empty() && key(hit["trackName"].as_str().unwrap_or_default()).contains(&want)
}

/// How long the recording is that most of an artist's synced hits were timed to. A slowed upload's own length says
/// nothing here: the nearest hit in length is then the oddest one, a video's or one timed to another edit.
fn usual_length(hits: &[Value], artist: &str, title: &str) -> Option<f64> {
    let want = crate::library::artist_key(artist);
    let of = |h: &Value| crate::library::artist_key(h["artistName"].as_str().unwrap_or_default());
    let timed = |any: bool| -> Vec<f64> {
        hits.iter()
            .filter(|h| h["syncedLyrics"].is_string() && if any { names(h, title) } else { of(h).contains(&want) })
            .filter_map(|h| h["duration"].as_f64())
            .collect()
    };
    // the channel isn't the artist: the best known song of that name, then
    let lengths = Some(timed(false)).filter(|l| !l.is_empty()).unwrap_or_else(|| timed(true));
    lengths.iter().copied().rev().max_by_key(|a| lengths.iter().filter(|b| (*a - **b).abs() <= 1.0).count())
}

/// The search hit that is this song: by the same artist (or, when the artist is only a guess, of the
/// same length), synced if possible. A title-only search otherwise returns another artist's song with the same name.
fn best_lyrics<'a>(hits: &'a [Value], artist: &str, artist_sure: bool, title: &str, duration: Option<f64>) -> Option<&'a Value> {
    let want = crate::library::artist_key(artist);
    let ranked: Vec<_> = hits
        .iter()
        .enumerate()
        .filter(|(_, h)| h["syncedLyrics"].is_string() || h["plainLyrics"].is_string())
        .map(|(i, h)| {
            let theirs = crate::library::artist_key(h["artistName"].as_str().unwrap_or_default());
            let same_artist = want.is_empty() || (!theirs.is_empty() && (theirs.contains(&want) || want.contains(&theirs)));
            // music videos often run a few seconds longer than the song
            let delta = duration.zip(h["duration"].as_f64()).map_or(f64::INFINITY, |(a, b)| (a - b).abs());
            let exact = h["trackName"].as_str().is_some_and(|name| name.eq_ignore_ascii_case(title));
            let synced = h["syncedLyrics"].as_str().is_some_and(|s| !s.trim().is_empty());
            let distance = std::cmp::Reverse((delta * 1000.0) as u64);
            ((same_artist, delta < 8.0, exact, synced, distance, std::cmp::Reverse(i)), h)
        })
        .filter(|((same_artist, same_length, ..), _)| *same_artist || (!artist_sure && *same_length))
        .filter(|(rank, h)| rank.0 || names(h, title))
        .collect();
    let (best, chosen) = ranked.iter().max_by_key(|(rank, _)| *rank)?;
    // people time the same recording a little apart, a few far off: take the one in the middle
    let first = |h: &Value| h["syncedLyrics"].as_str().and_then(|s| parse_lrc(s).first().map(|l| l.0));
    let same = |h: &Value| chosen["duration"].as_f64().zip(h["duration"].as_f64()).is_some_and(|(a, b)| (a - b).abs() <= 1.0);
    let mut peers: Vec<(f64, &Value)> =
        ranked.iter().filter(|(r, h)| (r.0, r.1, r.3) == (best.0, best.1, best.3) && same(h)).filter_map(|(_, h)| Some((first(h)?, *h))).collect();
    peers.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(peers.get(peers.len() / 2).map_or(*chosen, |p| p.1))
}

/// A speed edit's title without what the uploader added: "band ~ song | slowed & reverb" -> "band - song".
fn untagged(title: &str) -> String {
    let cut = title.split(['|', 'ﾉ']).next().unwrap_or(title).split("//").next().unwrap_or(title);
    let s = if cut.contains(" - ") { cut.to_owned() } else { cut.replacen(" ~ ", " - ", 1) };
    let words: Vec<&str> = s.split_whitespace().collect();
    let is = |i: usize, w: &str| words.get(i).is_some_and(|x| x.trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case(w));
    let tag =
        |i: usize| ["slowed", "slower", "reverb", "reverbed", "nightcore"].iter().any(|w| is(i, w)) || (is(i, "sped") || is(i, "speed")) && is(i + 1, "up");
    let from = if tag(0) { words.iter().position(|w| *w == "-").map_or(0, |i| i + 1) } else { 0 };
    let mut to = (from..words.len()).find(|&i| i > from && tag(i)).unwrap_or(words.len());
    while to > from + 1 && (["ultra", "super", "and", "n"].iter().any(|w| is(to - 1, w)) || !words[to - 1].contains(char::is_alphanumeric)) {
        to -= 1;
    }
    words[from..to].join(" ")
}

/// "Artist - Song (Official Video) [4K]" -> ("Artist", "Song")
pub fn clean_title(t: &Track) -> (String, String) {
    let mut s = String::new();
    let mut depth = 0;
    for c in plain(&t.title).chars() {
        match c {
            '(' | '[' => depth += 1,
            // a closer with nothing open is part of the title (":)")
            ')' | ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => s.push(c),
            _ => {}
        }
    }
    let s = s.replace("Official Video", "").replace("Lyrics", "");
    let s = s.replace(['–', '—'], " - ");
    let s = if speed_edit(&t.title) { untagged(&s) } else { s };
    let pair = s.split_once(" - ").or_else(|| s.split_once('-').filter(|(a, b)| speed_edit(&t.title) && a.contains(' ') && !b.trim().is_empty()));
    match pair {
        Some((a, b)) => (a.trim().into(), b.trim().into()),
        // an artist's own upload is often just "SONG", with the artist as the channel
        None => (t.artist.trim_end_matches(" - Topic").into(), s.trim().into()),
    }
}

/// The parts of a music video that aren't music (intros, skits, outros), as SponsorBlock's users
/// marked them. Asked by a 4-character hash prefix, so SponsorBlock never learns which video plays.
pub fn offtopic(id: &str) -> Vec<(f64, f64)> {
    let mut h = crate::tools::Sha256::new();
    h.update(id.as_bytes());
    let url = format!("https://sponsor.ajay.app/api/skipSegments/{}", &h.hex()[..4]);
    // a 404 means no video with this prefix has any
    let list = WEB.get(&url).set("User-Agent", UA).query("categories", r#"["music_offtopic"]"#).timeout(std::time::Duration::from_secs(5)).call();
    list.ok().and_then(|r| r.into_json::<Value>().ok()).map_or(vec![], |v| segments_of(&v, id))
}

fn segments_of(list: &Value, id: &str) -> Vec<(f64, f64)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["videoID"] == id)
        .flat_map(|v| v["segments"].as_array().into_iter().flatten())
        .filter(|s| s["actionType"] == "skip")
        .filter_map(|s| Some((s["segment"][0].as_f64()?, s["segment"][1].as_f64()?)))
        .filter(|(a, b)| b - a >= 1.0)
        .collect()
}

pub(crate) fn parse_lrc(s: &str) -> Vec<(f64, String)> {
    let mut lines: Vec<(f64, String)> = vec![];
    let mut offset = 0.0;
    for l in s.lines() {
        if let Some(ms) = l.trim().strip_prefix("[offset:").and_then(|s| s.strip_suffix(']')).and_then(|s| s.trim().parse::<i32>().ok()) {
            offset = ms as f64 / 1000.0;
            continue;
        }
        // "[00:12.00][00:45.00]chorus": one line, sung at every timestamp in front of it
        let (mut stamps, mut rest) = (vec![], l.trim());
        while let Some((stamp, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(t) = stamp.split_once(':').and_then(|(m, sec)| Some(m.parse::<f64>().ok()? * 60.0 + sec.parse::<f64>().ok()?)) else { break };
            if t.is_finite() && t >= 0.0 {
                stamps.push(t);
            }
            rest = after;
        }
        lines.extend(stamps.into_iter().map(|t| (t, rest.trim().to_string())));
    }
    for (ts, _) in &mut lines {
        *ts = (*ts - offset).max(0.0);
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_is_of_that_album_by_that_artist() {
        let a = |title: &str, artist: &str, id: &str| serde_json::json!({"title": title, "artist": {"name": artist}, "cover_xl": format!("https://x/cover/{id}/1000x1000-000000-80-0-0.jpg")});
        let found = [
            a("Discovery", "Someone", "1"),
            a("Discovery (Deluxe)", "Daft Punk", "2"),
            a("Discovery", "Daft Punk", "3"),
            a("Discovery Live", "Daft Punk", "4"),
            a("Homework", "Daft Punk", ""),
        ];
        let id = |artist, album| cover_match(&found, artist, album).map(|u| u.split('/').nth(4).unwrap().to_owned());
        assert_eq!(id("daft punk", "discovery").as_deref(), Some("3"));
        assert_eq!(id("Daft Punk", "Discovery [Remastered]").as_deref(), Some("2"));
        assert_eq!(id("Daft Punk", "Alive"), None);
        assert_eq!(id("Daft Punk", "Homework"), None, "no picture there");
    }

    #[test]
    fn yt_dlp_errors_are_readable() {
        let lost = "WARNING: x\nERROR: query \"zzz\" page 1: Unable to download API page: HTTPSConnection(host='www.youtube.com', port=443): Failed to resolve";
        assert_eq!(yt_dlp_says(lost), "Couldn't reach YouTube");
        assert_eq!(yt_dlp_says("ERROR: [youtube:tab] PL1: The playlist does not exist."), "The playlist does not exist.");
        let abroad = "ERROR: [youtube] Ln6wZHDFDtg: The uploader has not made this video available in your country\nThis video is available in Germany.\nYou might want to use a VPN or a proxy server (with --proxy) to workaround.";
        assert_eq!(pipe_error(abroad).as_deref(), Some("Its channel doesn't offer it in your country"));
        assert_eq!(yt_dlp_says("ERROR: [youtube] Ln6wZHDFDtg: Private video. Sign in: you may have access"), "Private video. Sign in: you may have access");
        let bot = "ERROR: [youtube] dQw4w9WgXcQ: Sign in to confirm you’re not a bot. Use --cookies-from-browser or --cookies for the authentication.";
        assert_eq!(pipe_error(bot).as_deref(), Some("YouTube refuses for now. Try again later"));
        assert_eq!(pipe_error("ERROR: unable to write data: [Errno 32] Broken pipe"), None);
        assert_eq!(pipe_error(""), None);
    }

    #[test]
    fn spotify_links_give_kind_and_id() {
        assert_eq!(spotify_link("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=ab12"), Some(("playlist", "37i9dQZF1DXcBWIGoYBM5M")));
        assert_eq!(spotify_link("open.spotify.com/intl-de/album/4yP0hdKOZPNshxUOjY0cZj"), Some(("album", "4yP0hdKOZPNshxUOjY0cZj")));
        assert_eq!(spotify_link("https://open.spotify.com/track/abc"), None);
        assert_eq!(spotify_link("https://example.com/playlist/abc"), None);
    }

    #[test]
    fn spotify_embed_page_gives_name_and_songs() {
        let html = r#"<html><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Road trip","coverArt":{"sources":[{"url":"https://i.scdn.co/image/small","width":60},{"url":"https://i.scdn.co/image/big","width":640}]},"trackList":[{"title":"Dreams","subtitle":"Fleetwood\u00a0Mac","duration":257800},{"title":"","subtitle":"x"}]}}}}}}</script></html>"#;
        let (name, songs, cover) = spotify_embed(html).unwrap();
        assert_eq!(name, "Road trip");
        assert_eq!(cover.as_deref(), Some("https://i.scdn.co/image/big"));
        assert_eq!(songs, vec![("Dreams".to_string(), "Fleetwood Mac".to_string(), Some(257.8))]);
        assert!(spotify_embed("<html></html>").is_none());
    }

    #[test]
    fn the_closest_length_wins() {
        let t = |id: &str, d: Option<f64>| Track {
            title: id.into(),
            artist: String::new(),
            source: Source::YouTube(id.into()),
            duration: d,
            art: None,
            album: None,
        };
        let pick = |secs| best_match(vec![t("live", Some(300.0)), t("song", Some(212.0)), t("edit", Some(205.0))], secs).unwrap().title;
        assert_eq!(pick(Some(211.0)), "song");
        assert_eq!(pick(None), "live");
        assert_eq!(pick(Some(100.0)), "live");
    }

    #[test]
    fn every_artist_shows_before_anyone_gets_a_second_album() {
        let a = |t: &str| AlbumPick { title: t.into(), artist: String::new(), tracks: vec![], kind: "Album".into(), cover: None, year: String::new(), id: 0 };
        let found = vec![(1, 5, a("B2")), (0, 1, a("A1")), (1, 2, a("B1")), (0, 9, a("A2")), (0, 4, a("b1"))];
        let titles: Vec<String> = mix_artists(found).into_iter().map(|a| a.title).collect();
        assert_eq!(titles, ["A1", "B1", "B2", "A2"]);
    }

    #[test]
    fn artist_photos_only_for_the_same_name_with_fans() {
        let body: Value = serde_json::from_str(
            r#"{"data":[{"id":1,"name":"KeyChange","nb_fan":6,"picture_xl":"https://x/artist/abc/1.jpg"},
            {"id":2,"name":"Lady Gaga","nb_fan":9000000,"picture_xl":"https://x/artist/def/1.jpg"},
            {"id":3,"name":"Nobody","nb_fan":5000,"picture_xl":"https://x/images/artist//1.jpg"}]}"#,
        )
        .unwrap();
        assert_eq!(artist_match(&body, "lady gaga").map(|a| (a.name, a.photo)), Some(("Lady Gaga".into(), "https://x/artist/def/1.jpg".into())));
        assert_eq!(artist_match(&body, "keychange"), None);
        assert_eq!(artist_match(&body, "nobody"), None);
    }

    #[test]
    fn artists_several_of_yours_lead_to_come_first_and_yours_are_left_out() {
        let a = |id: u64, fans: u64| ArtistInfo { name: format!("a{id}"), photo: String::new(), id, fans };
        let yours = vec![(1, "One".to_string()), (2, "Two".to_string())];
        let lists = vec![vec![a(10, 5), a(11, 900), a(2, 1)], vec![a(10, 5), a(12, 50)]];
        let ranked: Vec<(u64, String)> = rank_related(lists, &yours).into_iter().map(|(a, why)| (a.id, why)).collect();
        assert_eq!(ranked, [(10, "One".to_string()), (11, "One".to_string()), (12, "Two".to_string())]);
    }

    /// cargo test -- --ignored another_name
    #[test]
    #[ignore]
    fn an_album_under_another_name_live() {
        // on YouTube Music it's only there as part of Born To Die's Paradise Edition
        let paradise = artist_albums("Lana Del Rey").unwrap().into_iter().find(|a| a.title == "Paradise").unwrap();
        let songs = youtube_album(&paradise).unwrap();
        assert!(songs.len() >= 7 && songs.iter().any(|t| t.title.starts_with("Ride")), "{songs:?}");
    }

    #[test]
    fn a_song_is_the_same_by_name_or_by_length() {
        let song = |id: &str, title: &str, artist: &str, length| crate::youtube::Song {
            id: id.into(),
            title: title.into(),
            artist: artist.into(),
            album: None,
            length,
        };
        let found = || {
            vec![
                song("cover", "Ride", "Somebody", 290.0),
                song("live", "Ride", "Lana Del Rey", 400.0),
                song("other", "Blue Jeans", "Lana Del Rey", 289.0),
                song("it", "Ride (Album Version)", "Lana Del Rey", 285.0),
            ]
        };
        assert_eq!(same_song(&found(), "Lana Del Rey", "Ride", 289.0).unwrap().id, "it");
        assert_eq!(same_song(&found(), "Lana Del Rey", "Cola", 260.0), None);
        assert_eq!(same_song(&[song("a", "نسم علينا الهوى", "Fairouz", 201.0)], "Fairuz", "Nassam Alayna", 200.0).unwrap().id, "a");
    }

    #[test]
    fn an_edition_is_no_part_of_an_albums_name() {
        assert_eq!(without_edition("Born To Die – Paradise Edition (Special Version)"), "Born To Die");
        assert_eq!(without_edition("Ultraviolence (Deluxe) [Remastered]"), "Ultraviolence");
        assert_eq!(without_edition("Lovers - Part 1"), "Lovers - Part 1");
    }

    #[test]
    fn releases_are_the_best_known_once_each_without_compilations() {
        let body = serde_json::json!({"data": [
            {"title": "Mayhem", "record_type": "album", "fans": 10, "release_date": "2025-09-03", "cover_xl": "https://c/2"},
            {"title": "MAYHEM", "record_type": "album", "fans": 40, "release_date": "2025-03-07", "cover_xl": "https://c/1"},
            {"title": "Hits", "record_type": "compile", "fans": 99},
            {"title": "Abracadabra", "record_type": "single", "fans": 30},
            {"title": "The Fame Monster", "record_type": "ep", "fans": 20},
            {"title": "Mayhem (Deluxe) [Remastered]", "record_type": "album", "fans": 5},
            {"title": "(Untitled)", "record_type": "single", "fans": 1}
        ]});
        let r = releases_from(&body, "Lady Gaga");
        let got: Vec<(&str, &str, &str)> = r.iter().map(|a| (a.title.as_str(), a.kind.as_str(), a.year.as_str())).collect();
        assert_eq!(got, [("MAYHEM", "Album", "2025"), ("Abracadabra", "Single", ""), ("The Fame Monster", "EP", ""), ("(Untitled)", "Single", "")]);
        assert_eq!(r[0].cover.as_deref(), Some("https://c/1"));
    }

    #[test]
    fn an_album_opens_only_with_its_own_songs() {
        let release = |title: &str, artist: &str, kind: &str, year: &str| crate::youtube::Release {
            title: title.into(),
            artist: artist.into(),
            kind: kind.into(),
            year: year.into(),
            list: format!("{title} {artist} {kind}"),
        };
        let pick = |found: &[crate::youtube::Release], artist: &str, title: &str| {
            let album = AlbumPick { title: title.into(), artist: artist.into(), tracks: vec![], kind: "Album".into(), cover: None, year: "2001".into(), id: 0 };
            closest_release(found, &album).map(|r| r.list.clone())
        };
        let hits = [
            release("Greatest Hits", "2Pac", "Album", "2001"),
            release("Greatest Hits", "Ice Cube", "Album", "2001"),
            release("Lethal Injection", "Ice Cube", "Album", "1993"),
        ];
        assert_eq!(pick(&hits, "Ice Cube", "Greatest Hits").as_deref(), Some("Greatest Hits Ice Cube Album"));
        assert_eq!(pick(&hits, "Queen", "Greatest Hits"), None);
        assert_eq!(pick(&hits, "Ice Cube", "Death Certificate"), None);
        // the album before a single or an edition of the same name
        let same = [
            release("Harlequin (Deluxe)", "Lady Gaga", "Album", "2024"),
            release("Harlequin", "Lady Gaga", "Single", "2024"),
            release("Harlequin", "Lady Gaga & Someone", "Album", "2024"),
        ];
        assert_eq!(pick(&same, "Lady Gaga", "Harlequin").as_deref(), Some("Harlequin Lady Gaga & Someone Album"));
        assert_eq!(pick(&same[..1], "Lady Gaga", "Harlequin").as_deref(), Some("Harlequin (Deluxe) Lady Gaga Album"));
        // another spelling, or a soundtrack, only from the same year
        let world = [
            release("World", "Fairouz", "Album", "2001"),
            release("Maverick (Music From The Motion Picture)", "Various Artists", "Album", "2001"),
            release("Old", "Various Artists", "Album", "1999"),
        ];
        assert!(pick(&world, "Fairuz", "World").is_some() && pick(&world, "Hans Zimmer", "Maverick").is_some());
        assert_eq!(pick(&world, "Hans Zimmer", "Old"), None);
    }

    #[test]
    fn only_web_addresses_are_taken_as_links() {
        assert!(is_link("https://youtu.be/x"));
        assert!(is_link("http://example.com/a"));
        assert!(!is_link("httpdocs - Song"));
        assert!(!is_link("http"));
    }

    #[test]
    fn remembered_addresses_expire() {
        let at = std::time::Instant::now();
        assert!(fresh(at, at + std::time::Duration::from_secs(299)));
        assert!(!fresh(at, at + std::time::Duration::from_secs(300)));
    }

    #[test]
    fn scan_stops_at_its_limit() {
        let dir = std::env::temp_dir().join(format!("sonavelt-scan-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["A - a.mp3", "B - b.mp3", "C - c.mp3"] {
            std::fs::write(dir.join(name), b"").unwrap();
        }
        let found = scan_limited(dir.to_str().unwrap(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.len(), 2);
    }

    /// Run with `cargo test -- --ignored albums_live --nocapture`: needs the network.
    #[test]
    #[ignore]
    fn albums_live() {
        let t = std::time::Instant::now();
        let photo = artist_photos(vec!["Lady Gaga".into()]).0;
        let gaga = photo[0].1.clone().unwrap();
        let body: Value = WEB.get(&format!("https://api.deezer.com/artist/{}/albums", gaga.id)).query("limit", "100").call().unwrap().into_json().unwrap();
        let albums = releases_from(&body, &gaga.name);
        for a in &albums {
            println!("{} ({}, {}) {:?}", a.title, a.kind, a.year, a.cover);
        }
        println!("listed in {:?}", t.elapsed());
        assert!(albums.len() >= 5 && albums.iter().all(|a| a.cover.is_some()));
        let t = std::time::Instant::now();
        let album = albums.iter().find(|a| a.kind == "Album").unwrap();
        let tracks = youtube_album(album).unwrap();
        println!("{}: {} songs in {:?}", album.title, tracks.len(), t.elapsed());
        assert!(tracks.len() >= 5);
        // its songs are listed under the artist and the label
        let cube = AlbumPick {
            title: "Greatest Hits".into(),
            artist: "Ice Cube".into(),
            tracks: vec![],
            kind: "Album".into(),
            cover: None,
            year: "2001".into(),
            id: 0,
        };
        let t = std::time::Instant::now();
        let tracks = youtube_album(&cube).unwrap();
        println!("{}: {} songs in {:?}, first {} by {}", cube.title, tracks.len(), t.elapsed(), tracks[0].title, tracks[0].artist);
        assert!(tracks.len() >= 15 && tracks[0].artist == "Ice Cube");
    }

    /// Run with `cargo test -- --ignored spotify_live`: needs the network.
    #[test]
    #[ignore]
    fn spotify_live() {
        let list = spotify_list("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M").unwrap();
        println!("{}: {} songs, cover {:?}", list.name, list.songs.len(), list.cover);
        assert!(!list.album && list.songs.len() >= 20 && list.cover.is_some());
        let SpotifyList { name, album, songs, .. } = spotify_list("https://open.spotify.com/album/2noRn2Aes5aoNVsU6iWThc").unwrap();
        assert!(album);
        let done = std::sync::atomic::AtomicUsize::new(0);
        let found = find_on_youtube(songs.into_iter().take(4).collect(), &done);
        assert_eq!(done.into_inner(), 4);
        for t in &found {
            println!("{name}: {} / {} {:?}", t.title, t.artist, t.duration);
        }
        assert_eq!(found.len(), 4);
    }

    #[test]
    fn scan_reads_tags_and_falls_back_to_filenames() {
        use lofty::prelude::*;
        let dir = std::env::temp_dir().join(format!("sonavelt-scan-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // one second of silent 8 kHz mono WAV
        let wav = |path: &std::path::Path| {
            let n: u32 = 8000;
            let mut b = Vec::new();
            for part in [&b"RIFF"[..], &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes()] {
                b.extend_from_slice(part);
            }
            for part in [&n.to_le_bytes()[..], &n.to_le_bytes(), &1u16.to_le_bytes(), &8u16.to_le_bytes(), b"data", &n.to_le_bytes()] {
                b.extend_from_slice(part);
            }
            b.resize(b.len() + n as usize, 128);
            std::fs::write(path, b).unwrap();
        };
        let tagged = dir.join("track01.wav");
        wav(&tagged);
        let mut tag = lofty::tag::Tag::new(lofty::tag::TagType::Id3v2);
        tag.set_title("Real Title".into());
        tag.set_artist("Real Artist".into());
        tag.save_to_path(&tagged, lofty::config::WriteOptions::default()).unwrap();
        wav(&dir.join("Some Band - Some Song.wav"));
        for (file, title, track) in [("a.wav", "Closer", 10), ("b.wav", "Opener", 1), ("c.wav", "Middle", 2)] {
            wav(&dir.join(file));
            let mut tag = lofty::tag::Tag::new(lofty::tag::TagType::Id3v2);
            tag.set_title(title.into());
            tag.set_album("An Album".into());
            tag.set_track(track);
            tag.save_to_path(dir.join(file), lofty::config::WriteOptions::default()).unwrap();
        }

        std::fs::create_dir_all(dir.join("Demos")).unwrap();
        wav(&dir.join("Demos").join("Some Band - Rough.wav"));

        let files = scan_folder(dir.to_str().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        let shelf = |t: &str| files.iter().find(|f| f.track.title == t).unwrap().album.as_deref();
        assert_eq!((shelf("Rough"), shelf("Some Song"), shelf("Opener")), (Some("Demos"), None, Some("An Album")));
        let found: Vec<Track> = files.iter().map(|f| f.track.clone()).collect();
        assert_eq!(found.iter().find(|t| t.title == "Rough").unwrap().album, None, "a folder isn't what the song says");
        let get = |t: &str| found.iter().find(|x| x.title == t).unwrap_or_else(|| panic!("{t} missing from {found:?}"));
        assert_eq!(get("Real Title").artist, "Real Artist");
        assert_eq!(get("Some Song").artist, "Some Band");
        let album: Vec<&str> = found.iter().filter(|t| t.album.as_deref() == Some("An Album")).map(|t| t.title.as_str()).collect();
        assert_eq!(album, ["Opener", "Middle", "Closer"], "in the order it plays");
        assert!(get("Real Title").duration.is_some_and(|d| (d - 1.0).abs() < 0.05));
    }

    #[test]
    fn icy_titles() {
        assert_eq!(parse_icy("StreamTitle='Boards of Canada - Roygbiv';StreamUrl='';\0\0").as_deref(), Some("Boards of Canada - Roygbiv"));
        assert_eq!(parse_icy("StreamTitle='It's Here - Song';"), Some("It's Here - Song".into()));
        assert_eq!(parse_icy("StreamTitle='';"), None);
        assert_eq!(parse_icy("StreamUrl='x';"), None);
        assert_eq!(parse_icy("StreamTitle='Tracklist: https://dancewave.online/';"), None);
    }

    #[test]
    fn lrc_lines_with_several_timestamps() {
        let lrc = "[ar:Someone]\n[00:01.00]first\n[00:03.50][00:10.00]chorus\n[00:05.00]second";
        let parsed = parse_lrc(lrc);
        let got: Vec<(f64, &str)> = parsed.iter().map(|(t, l)| (*t, l.as_str())).collect();
        assert_eq!(got, [(1.0, "first"), (3.5, "chorus"), (5.0, "second"), (10.0, "chorus")]);
    }

    #[test]
    fn a_station_is_on_the_web() {
        let at = |url: &str| station(&serde_json::json!({ "name": "FM", "url_resolved": url, "favicon": "file:///x.png", "homepage": "https://fm.example" }));
        assert_eq!(at("https://fm.example/live").unwrap().art.as_deref(), Some("https://fm.example"));
        for other in ["file:///home/me/song.mp3", "concat:a|b", "data:,", ""] {
            assert!(at(other).is_none(), "{other}");
        }
    }

    #[test]
    fn radio_search_drops_unreachable_streams() {
        // The resolver refuses this address without going out on the network.
        let blocked = station(&serde_json::json!({"name": "Blocked", "url_resolved": "http://127.0.0.1/stream"})).unwrap();
        assert!(playable_stations(vec![blocked]).is_empty());
    }

    #[test]
    fn talk_and_untagged_stations_are_not_music() {
        let tagged = |tags: &str| serde_json::json!({ "tags": tags });
        assert!(music_station(&tagged("club dance electronic house trance")));
        assert!(music_station(&tagged("80s,national,pop,public radio,variety")));
        assert!(!music_station(&tagged("music,news,persian,rfe-rl,talk")));
        assert!(!music_station(&tagged("aac,information,public radio,radio france")));
        assert!(!music_station(&tagged("اسلامي,دين")));
        assert!(!music_station(&tagged("")));
    }

    #[test]
    fn lrc_and_title_cleaning() {
        assert_eq!(parse_lrc("[01:02.50] hello\n[ti:x]")[0], (62.5, "hello".to_string()));
        let t = Track {
            title: "Daft Punk - One More Time (Official Video)".into(),
            artist: "x".into(),
            source: Source::YouTube("i".into()),
            duration: None,
            art: None,
            album: None,
        };
        assert_eq!(clean_title(&t), ("Daft Punk".into(), "One More Time".into()));
        let t = Track { title: "Runaway".into(), artist: "AURORA - Topic".into(), ..t };
        assert_eq!(clean_title(&t), ("AURORA".into(), "Runaway".into()));
        for (title, artist, song) in [
            ("lana del rey - summertime sadness | slowed & reverb (lyrics)", "lana del rey", "summertime sadness"),
            ("tame impala ~ the less i know the better ﾉ slowed + reverb ﾉ", "tame impala", "the less i know the better"),
            ("Glass Animals - Heat Waves ( s l o w e d + r e v e r b )", "Glass Animals", "Heat Waves"),
            ("b a d  r o m a n c e : ( slowed + reverb )", "AURORA", "bad romance"),
            ("Lady Gaga-Judas (S L O W E D):", "Lady Gaga", "Judas"),
            ("Avicii - Wake Me Up ultra slowed", "Avicii", "Wake Me Up"),
            ("Nightcore - Rockefeller Street", "AURORA", "Rockefeller Street"),
            ("Avicii - Wake Me Up", "Avicii", "Wake Me Up"),
        ] {
            assert_eq!(clean_title(&Track { title: title.into(), ..t.clone() }), (artist.into(), song.into()));
        }
        // a stray closer is text, and doesn't turn off the rest of the title
        for (title, song) in [("Band - Hey :) Yeah", "Hey :) Yeah"), ("Band - Song :) (Official Video)", "Song :)")] {
            assert_eq!(clean_title(&Track { title: title.into(), ..t.clone() }), ("Band".into(), song.into()));
        }
    }

    #[test]
    fn offtopic_segments_only_for_this_video() {
        let list = serde_json::json!([
            { "videoID": "abc", "segments": [
                { "segment": [0.0, 14.5], "actionType": "skip" },
                { "segment": [200.0, 200.4], "actionType": "skip" },
                { "segment": [210.0, 230.0], "actionType": "mute" },
            ]},
            { "videoID": "abd", "segments": [{ "segment": [5.0, 9.0], "actionType": "skip" }] },
        ]);
        assert_eq!(segments_of(&list, "abc"), [(0.0, 14.5)]);
        assert!(segments_of(&list, "zzz").is_empty());
    }

    #[test]
    #[ignore] // network: cargo test -- --ignored offtopic_live
    fn offtopic_live() {
        // a music video with a non-music intro marked on SponsorBlock
        let parts = super::offtopic("W5qVWHwcf20");
        assert!(parts.iter().any(|(a, _)| *a < 1.0), "{parts:?}");
    }

    #[test]
    fn direct_audio_requires_the_requested_song_and_a_media_host() {
        let mut data = serde_json::json!({
            "playabilityStatus": {"status":"OK"}, "videoDetails":{"videoId":"song"},
            "streamingData":{"adaptiveFormats":[
                {"itag":140,"url":"https://cdn.googlevideo.com/aac"},
                {"itag":251,"url":"https://cdn.googlevideo.com/dub","audioTrack":{"audioIsDefault":false}},
                {"itag":251,"url":"https://cdn.googlevideo.com/opus"},
                {"itag":18,"url":"https://cdn.googlevideo.com/video"}
            ]}
        });
        assert_eq!(player_urls(&data, "song"), ["https://cdn.googlevideo.com/opus", "https://cdn.googlevideo.com/aac"]);
        assert!(player_urls(&data, "other").is_empty());
        data["playabilityStatus"]["status"] = "ERROR".into();
        assert!(player_urls(&data, "song").is_empty());
        data["playabilityStatus"]["status"] = "OK".into();
        data["streamingData"]["adaptiveFormats"] = serde_json::json!([
            {"itag":251,"url":"https://cdn.googlevideo.com.example.org/path"},
            {"itag":140,"url":"file:///local"}
        ]);
        assert!(player_urls(&data, "song").is_empty());
    }

    #[test]
    fn video_is_the_largest_that_fits_and_vp9_first() {
        let f = |mime: &str, w: u32, h: u32, name: &str| serde_json::json!({"mimeType":mime,"width":w,"height":h,"fps":25,"url":format!("https://cdn.googlevideo.com/{name}")});
        let (vp9, avc) = ("video/webm; codecs=\"vp9\"", "video/mp4; codecs=\"avc1.4d401f\"");
        let data = serde_json::json!({
            "playabilityStatus": {"status":"OK"}, "videoDetails":{"videoId":"song"},
            "streamingData":{"adaptiveFormats":[
                f(avc, 1920, 1080, "avc1080"), f(vp9, 1920, 1080, "vp1080"), f(avc, 1280, 720, "avc720"), f(vp9, 1280, 720, "vp720"),
                f("video/webm; codecs=\"vp09.02.51.10.01.09.16.09.00\"", 1280, 720, "hdr"), f("video/mp4; codecs=\"av01.0.05M.08\"", 1280, 720, "av1"),
                f("audio/webm; codecs=\"opus\"", 0, 0, "sound"),
            ]}
        });
        let formats = parse_video_formats(&data, "song");
        let names = |h| video_choices(&formats, h).iter().map(|f| f.url.rsplit('/').next().unwrap()).collect::<Vec<_>>();
        assert_eq!(names(720), ["vp720", "avc720"]);
        assert_eq!(names(2000), ["vp1080", "avc1080", "vp720", "avc720"]);
        assert_eq!(names(240).len(), 1, "the smallest there is");
        assert!(parse_video_formats(&data, "other").is_empty());
    }

    #[test]
    fn a_refused_picture_is_one_yt_dlp_finds() {
        let f = |url: &str, codec: &str, protocol: &str, range: &str| serde_json::json!({ "url": format!("https://a.googlevideo.com/{url}"), "width": 1280, "height": 720, "fps": 23.976, "vcodec": codec, "protocol": protocol, "dynamic_range": range });
        let formats = parse_slow_formats(&serde_json::json!([
            f("list", "vp09.00.31.08", "m3u8_native", "SDR"),
            f("avc", "avc1.4D401F", "https", "SDR"),
            f("vp9", "vp9", "https", "SDR"),
            f("hdr", "vp9", "https", "HDR10"),
            f("av1", "av01.0.05M.08", "https", "SDR"),
            { "url": "https://a.googlevideo.com/sound", "vcodec": "none", "protocol": "https" },
            { "url": "https://elsewhere.com/x", "width": 1280, "height": 720, "vcodec": "vp9", "protocol": "https" },
        ]));
        assert_eq!(formats[0].fps, 24);
        assert_eq!(video_choices(&formats, 720).iter().map(|f| f.url.rsplit('/').next().unwrap()).collect::<Vec<_>>(), ["vp9", "avc", "list"]);
        assert!(parse_slow_formats(&Value::Null).is_empty());
        let kinds = |name: &str| serde_json::json!([{ "ext": "vtt", "url": "https://m/x" }, { "ext": "json3", "url": "https://www.youtube.com/t?a=1&fmt=json3", "name": name }]);
        let heard = slow_captions(&serde_json::json!({ "en-orig": kinds("English (Original)"), "fr": kinds("French") }), true);
        assert_eq!(heard, [Caption { lang: "en".into(), name: "English (auto-generated)".into(), auto: true, url: "https://www.youtube.com/t?a=1".into() }]);
        assert_eq!(slow_captions(&serde_json::json!({ "live_chat": [{ "ext": "json" }], "en": kinds("English") }), false).len(), 1);
    }

    #[test]
    fn seek_reuses_the_first_working_format() {
        let stream = Address::default();
        stream.direct.set(vec!["rejected".into(), "works".into()]).unwrap();
        let mut calls = vec![];
        for _ in 0..2 {
            assert!(play_stream(
                "song",
                &stream,
                |url| {
                    calls.push(url.to_owned());
                    url == "works"
                },
                || false
            ));
        }
        assert_eq!(calls, ["rejected", "works", "works"]);
        assert!(stream.fallback.get().is_none());
        assert!(!play_stream("song", &stream, |_| panic!("cancelled"), || true));
        assert!(!stream.failed());
        stream.fallback.set(vec![]).unwrap();
        stream.standard.set(vec!["standard".into()]).unwrap();
        assert!(play_stream("song", &stream, |url| url == "standard", || false));
        assert!(play_stream(
            "song",
            &stream,
            |url| {
                assert_eq!(url, "standard");
                true
            },
            || false
        ));
        assert!(!play_stream("song", &stream, |_| false, || false));
        assert!(stream.failed());
    }

    #[test]
    #[ignore] // Network and sound device. Exercise the slow fallback without using the primary formats.
    fn standard_stream_reuses_the_address_for_seeks() {
        let stream = Address::default();
        stream.direct.set(vec![]).unwrap();
        stream.fallback.set(vec![]).unwrap();
        let mut e = crate::audio::Engine::new().unwrap();
        e.set_volume(0.0);
        e.filter = crate::library::Settings::default().audio_filter(true);
        let input = crate::audio::Input::YouTube("kJQP7kiw5Fk".into(), stream.clone());
        for at in [0.0, 110.0, 32.0] {
            let start = std::time::Instant::now();
            if at == 0.0 {
                e.start(input.clone(), at);
            } else {
                e.seek(at);
            }
            while e.elapsed_audio() < 0.05 {
                assert!(e.take_error().is_none() && start.elapsed().as_secs() < 35);
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            eprintln!("standard stream at {at}s after {:?}", start.elapsed());
            assert!(!stream.failed(), "no seekable fallback");
        }
    }

    #[test]
    fn visitor_from_either_place_on_the_page() {
        assert_eq!(visitor_in(r#"{"client":{"hl":"en","visitorData":"Cgt\u003d%3D"}} "VISITOR_DATA":"other""#).as_deref(), Some("Cgt=%3D"));
        assert_eq!(visitor_in(r#"ytcfg.set({"VISITOR_DATA":"CgtB"})"#).as_deref(), Some("CgtB"));
        assert_eq!(visitor_in(r#""visitorData":"" "#), None);
        assert_eq!(visitor_in("<html>"), None);
    }

    #[test]
    fn stream_formats_keep_order_and_skip_duplicates() {
        assert_eq!(stream_urls("https://media/a\nhttps://media/a\nfile:///b\nhttps://bad url\nhttps://media/c\r\n"), ["https://media/a", "https://media/c"]);
        assert!(stream_urls("ERROR: no formats").is_empty());
    }

    #[test]
    fn download_paths_accept_only_video_ids() {
        assert!(offline_path("abc_DEF-123").unwrap().ends_with("abc_DEF-123.audio"));
        assert!(offline_path("../somefile").is_none());
        assert!(offline_path("a\\b12345678").is_none());
        assert!(offline_path("").is_none());
    }

    #[test]
    fn lyric_timing_matches_the_recording() {
        let mut t = Track {
            title: "Demo Artist-Song (slowed +reverb)".into(),
            artist: "Uploader".into(),
            source: Source::YouTube("test".into()),
            duration: Some(267.0),
            art: None,
            album: None,
        };
        assert_eq!(clean_title(&t), ("Demo Artist".into(), "Song".into()));
        let hit = serde_json::json!({"duration": 220.0, "syncedLyrics": "[01:50.50]halfway\n[offset:+500]"});
        let l = lyrics_from_hit(&t, &hit, &[]).unwrap();
        assert!(l.synced);
        assert!((l.lines[0].0 - 132.25).abs() < 0.001);
        // measured on a real upload: 308 s from a 265 s song, really slowed 1.153 times
        t.title = "lana del rey - summertime sadness (𝘴𝘭𝘰𝘸𝘦𝘥 + 𝘳𝘦𝘷𝘦𝘳𝘣)".into();
        t.duration = Some(308.0);
        assert_eq!(clean_title(&t), ("lana del rey".into(), "summertime sadness".into()));
        let real = serde_json::json!({"duration": 265.0, "syncedLyrics": "[01:39.32]Oh, oh-oh, oh-oh"});
        assert!((lyrics_from_hit(&t, &real, &[]).unwrap().lines[0].0 - 99.32 * 1.153).abs() < 0.15);
        t.title = "Song (sped-up)".into();
        t.duration = Some(180.0);
        assert_eq!(lyrics_from_hit(&t, &hit, &[]).unwrap().lines[0].0, 90.0);
        t.title = "Song (Official Video)".into();
        assert!(!lyrics_from_hit(&t, &hit, &[]).unwrap().synced);
        t.duration = Some(224.0);
        assert_eq!(lyrics_from_hit(&t, &hit, &[]).unwrap().lines[0].0, 110.0);
    }

    #[test]
    fn lyrics_pick_the_right_song() {
        let hit = |artist: &str, duration: f64, synced: bool| {
            let mut h = serde_json::json!({ "artistName": artist, "trackName": "Dirty Dog", "duration": duration, "plainLyrics": "words" });
            if synced {
                h["syncedLyrics"] = "[00:01.00] words".into();
            }
            h
        };
        let versions = [hit("Band", 186.0, true), hit("Band", 181.0, true)];
        assert_eq!(best_lyrics(&versions, "Band", true, "Dirty Dog", Some(180.0)).unwrap()["duration"], 181.0);
        // a slowed upload: the recording most were timed to, not the one nearest in length
        let versions = [hit("Band", 241.0, true), hit("Band", 237.0, true), hit("Other", 300.0, true), hit("Band", 214.0, true), hit("Band", 237.5, true)];
        assert!(usual_length(&versions, "Band", "Dirty Dog").is_some_and(|l| (237.0..=237.5).contains(&l)));
        // three timings of one recording: the middle one
        let timed = |at: &str| serde_json::json!({"artistName": "Band", "trackName": "Song", "duration": 200.0, "syncedLyrics": format!("[00:{at}]a")});
        let timings = [timed("10.78"), timed("07.38"), timed("07.48")];
        assert_eq!(best_lyrics(&timings, "Band", true, "Song", Some(200.0)).unwrap()["syncedLyrics"], "[00:07.48]a");
        let hits = [hit("JMSN", 262.0, true), hit("David Kushner", 181.0, false), hit("David Kushner", 181.0, true)];
        let artist = |h: Option<&Value>| h.map(|h| (h["artistName"].as_str().unwrap().to_string(), h["syncedLyrics"].is_string()));
        assert_eq!(artist(best_lyrics(&hits, "David Kushner", false, "Dirty Dog", Some(183.0))), Some(("David Kushner".into(), true)));
        // a lyrics channel uploaded it: the length still finds it
        assert_eq!(artist(best_lyrics(&hits, "7clouds", false, "Dirty Dog", Some(183.0))), Some(("David Kushner".into(), true)));
        assert_eq!(artist(best_lyrics(&hits, "7clouds", false, "Dirty Dog", Some(400.0))), None);
        assert_eq!(artist(best_lyrics(&hits, "", false, "Dirty Dog", None)), Some(("JMSN".into(), true)));
        // a search's loose match: another song, however well its length fits
        assert_eq!(artist(best_lyrics(&hits, "7clouds", false, "Dirty Cat", Some(183.0))), None);
        // "Marvel83' - Dirty Dog", an instrumental: another artist's song of the same length is not it
        assert_eq!(artist(best_lyrics(&hits, "Marvel83'", true, "Dirty Dog", Some(183.0))), None);
    }
}

#[cfg(test)]
mod net_tests {
    // Hits the network; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn lyrics_for_an_upload_titled_only_with_the_song() {
        let t = super::Track {
            title: "DIRTY DOG".into(),
            artist: "David Kushner".into(),
            source: super::Source::YouTube("x".into()),
            duration: Some(182.0),
            art: None,
            album: None,
        };
        let l = super::lyrics(&t).unwrap();
        assert!(l.synced);
        let text: String = l.lines.iter().map(|(_, l)| l.to_lowercase()).collect();
        assert!(text.contains("dirty dog"), "{text}");
    }

    #[test]
    #[ignore]
    fn radio_search_finds_live_stations() {
        let found = super::radio_search("lofi", true).unwrap();
        eprintln!("{} live lofi stations", found.len());
        assert!(found.len() > 10);
        assert!(found.iter().any(|t| super::stream_alive(&t.source) == Some(true)));
    }

    #[test]
    #[ignore]
    fn radio_now_from_live_stations() {
        for url in ["https://stream.radioparadise.com/mp3-192", "https://ice1.somafm.com/groovesalad-128-mp3"] {
            let now = super::radio_now(url);
            eprintln!("{url}: {now:?}");
            assert!(now.is_some(), "no song title from {url}");
        }
    }

    #[test]
    #[ignore]
    fn youtube_download_and_decode() {
        let p = std::env::temp_dir().join(format!("sonavelt-{}.audio", std::process::id()));
        let result = super::download_to("FGBhQbmPwH8", &p);
        let out = super::tool("ffmpeg").args(["-v", "error", "-i"]).arg(&p).args(["-t", "1", "-f", "f32le", "-"]).output().unwrap();
        let _ = std::fs::remove_file(p);
        result.unwrap();
        assert!(out.stdout.len() > 100_000, "{}", String::from_utf8_lossy(&out.stderr));
    }

    #[test]
    fn a_live_stream_s_sound_and_pictures_are_read_from_its_list() {
        let at = |itag: u32| format!("https://manifest.googlevideo.com/api/manifest/hls_playlist/live/1/itag/{itag}/index.m3u8");
        let sound = |itag: u32| format!("#EXT-X-MEDIA:URI=\"{}\",TYPE=AUDIO,GROUP-ID=\"{itag}\",NAME=\"Default\",DEFAULT=YES\n", at(itag));
        let picture = |itag: u32, codec: &str, size: &str, fps: &str| {
            format!(
                "#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"{codec},mp4a.40.2\",RESOLUTION={size},FRAME-RATE={fps},VIDEO-RANGE=SDR,AUDIO=\"234\"\n{}\n",
                at(itag)
            )
        };
        let list = [
            "#EXTM3U\n".into(),
            sound(233),
            sound(234),
            picture(229, "avc1.4D4015", "426x240", "30"),
            picture(229, "avc1.4D4015", "426x240", "30"),
            picture(312, "avc1.64002A", "1920x1080", "59.94"),
            picture(700, "vp09.02.51", "3840x2160", "60"),
        ];
        let (sound, pictures) = super::parse_live(&list.concat());
        assert_eq!(sound, [at(234), at(233)]);
        let of: Vec<_> = pictures.iter().map(|f| (f.url.clone(), f.width, f.height, f.fps)).collect();
        assert_eq!(of, [(at(229), 426, 240, 30), (at(312), 1920, 1080, 60)]);
        assert!(super::is_live(&at(312)) && !super::is_live("https://rr1.googlevideo.com/videoplayback?live=0"));
        assert!(super::parse_live("#EXT-X-MEDIA:URI=\"https://example.com/a\",TYPE=AUDIO").0.is_empty(), "only from YouTube");
    }
}
