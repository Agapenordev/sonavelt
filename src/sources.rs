//! Where music comes from: local folder, YouTube (via yt-dlp), internet radio (radio-browser.info),
//! and lyrics (lrclib.net). All functions block; call them from a worker thread.

use crate::library::{Source, Track};
use serde_json::Value;
use std::path::Path;
use std::process::Command;

const UA: &str = "sonavelt/0.1 (https://github.com/)";
const AUDIO_EXT: &[&str] = &["mp3", "flac", "ogg", "opus", "m4a", "aac", "wav", "wma", "webm"];

/// Start one of the helper programs (ffmpeg, yt-dlp). On Windows without this a console window
/// would flash up for every song.
pub fn tool(program: &str) -> Command {
    // wherever it's installed, even after Sonavelt started; yt-dlp finds deno and ffmpeg the same way
    let mut cmd = Command::new(crate::tools::find(program).unwrap_or_else(|| program.into()));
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

pub fn scan_folder(dir: &str) -> Vec<Track> {
    let mut v: Vec<Track> = walkdir::WalkDir::new(shellexpand(dir))
        .follow_links(true)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().and_then(|x| x.to_str()).is_some_and(|x| AUDIO_EXT.contains(&x.to_lowercase().as_str())))
        .map(|e| {
            let stem = e.path().file_stem().unwrap_or_default().to_string_lossy().to_string();
            // untagged files: "Artist - Title" filenames, else the folder name as the artist
            let (mut artist, mut title) = match stem.split_once(" - ") {
                Some((a, t)) => (a.trim().to_string(), t.trim().to_string()),
                None => (parent_name(e.path()), stem),
            };
            let mut duration = None;
            if let Ok(file) = lofty::read_from_path(e.path()) {
                use lofty::prelude::*;
                duration = Some(file.properties().duration().as_secs_f64()).filter(|d| *d > 0.0);
                if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
                    let clean = |v: Option<std::borrow::Cow<str>>| v.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
                    title = clean(tag.title()).unwrap_or(title);
                    artist = clean(tag.artist()).unwrap_or(artist);
                }
            }
            Track { title, artist, source: Source::Local(e.path().to_path_buf()), duration, art: None }
        })
        .collect();
    v.sort_by(|a, b| (&a.artist, &a.title).cmp(&(&b.artist, &b.title)));
    v
}

fn parent_name(p: &Path) -> String {
    p.parent().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn shellexpand(dir: &str) -> String {
    match dir.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest).display().to_string(),
        None => dir.to_string(),
    }
}

/// Search YouTube, or list a pasted video/playlist URL.
pub fn youtube_search(query: &str, n: usize) -> Result<Vec<Track>, String> {
    let target = if query.starts_with("http") { query.to_string() } else { format!("ytsearch{n}:{query}") };
    yt_flat(&[&target])
}

/// A YouTube playlist's title, for saving it under the same name.
pub fn youtube_playlist_title(url: &str) -> Option<String> {
    let out = tool("yt-dlp").args(["--flat-playlist", "-I", "1", "--no-warnings", "--print", "playlist_title", url]).output().ok()?;
    let title = String::from_utf8_lossy(&out.stdout).lines().next()?.trim().to_string();
    (!title.is_empty() && title != "NA").then(|| crate::library::plain_text(&title))
}

/// YouTube Music's radio for a video: the songs it would play after it. The plain YouTube Mix
/// (`RD`) drifts into global hits within a few songs; this one stays closer to the seed. Mixes
/// never end, so only the first `n` are listed.
pub fn youtube_mix(id: &str, n: usize) -> Result<Vec<Track>, String> {
    yt_flat(&["-I", &format!("1:{n}"), &format!("https://www.youtube.com/watch?v={id}&list=RDAMVM{id}")])
}

fn yt_flat(args: &[&str]) -> Result<Vec<Track>, String> {
    let out = tool("yt-dlp").args(["--flat-playlist", "-j", "--no-warnings"]).args(args).output().map_err(|e| format!("yt-dlp not found: {e}"))?;
    if !out.status.success() && out.stdout.is_empty() {
        return Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("YouTube search failed").to_string());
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
            })
        })
        .collect())
}

fn yt_dir() -> std::path::PathBuf {
    dirs::cache_dir().unwrap_or_default().join("sonavelt").join("youtube")
}

/// Path of a fully downloaded video, if we have one.
pub fn youtube_cached(id: &str) -> Option<String> {
    std::fs::read_dir(yt_dir())
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.file_stem().is_some_and(|s| s == id) && p.extension().is_some_and(|x| x != "part"))
        .map(|p| p.display().to_string())
}

/// The visionos client skips the ~5 s "watch the ad" wait other YouTube clients get.
const FAST_CLIENT: &str = "youtube:player_client=visionos";
/// Prefer one plain HTTPS file over HLS fragments: starts faster and leaves nothing behind.
const BEST_AUDIO: &str = "bestaudio[protocol^=http]/bestaudio/best";

/// Start streaming a video's audio right away. yt-dlp downloads at full speed into memory and
/// the cache file; the player reads from memory as bytes arrive, so playback starts within a
/// couple of seconds and the finished file lands in the cache for seeking and replay.
pub fn youtube_stream(id: &str) -> Result<Box<dyn std::io::Read + Send>, String> {
    let _ = std::fs::create_dir_all(yt_dir());
    let mut child = tool("yt-dlp")
        .args(["-f", BEST_AUDIO, "--no-warnings", "--no-playlist", "--no-progress", "-q", "--extractor-args", FAST_CLIENT, "-o", "-"])
        .arg(format!("https://www.youtube.com/watch?v={id}"))
        .current_dir(yt_dir()) // an interrupted download leaves fragment files in the working directory
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("yt-dlp not found: {e}"))?;
    let mut out = child.stdout.take().unwrap();
    let _ = std::fs::create_dir_all(yt_dir());
    let done = yt_dir().join(format!("{id}.audio"));
    let part = done.with_extension("part");
    let buf = std::sync::Arc::new(StreamBuf::default());
    let writer = buf.clone();
    std::thread::spawn(move || {
        let mut file = std::fs::File::create(&part).ok();
        let mut chunk = [0u8; 64 * 1024];
        let ok = loop {
            if writer.cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                break false;
            }
            match std::io::Read::read(&mut out, &mut chunk) {
                Ok(0) => break child.wait().is_ok_and(|s| s.success()),
                Ok(n) => {
                    if let Some(f) = &mut file
                        && std::io::Write::write_all(f, &chunk[..n]).is_err()
                    {
                        file = None;
                    }
                    writer.data.lock().unwrap().0.extend_from_slice(&chunk[..n]);
                    writer.cv.notify_all();
                }
                Err(_) => break false,
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        // only a complete download becomes a cache entry
        if !(ok && file.is_some() && std::fs::rename(&part, &done).is_ok()) {
            let _ = std::fs::remove_file(&part);
        }
        writer.data.lock().unwrap().1 = true;
        writer.cv.notify_all();
    });
    Ok(Box::new(StreamReader { buf, pos: 0 }))
}

#[derive(Default)]
struct StreamBuf {
    data: std::sync::Mutex<(Vec<u8>, bool)>, // bytes so far, finished
    cv: std::sync::Condvar,
    cancelled: std::sync::atomic::AtomicBool,
}

struct StreamReader {
    buf: std::sync::Arc<StreamBuf>,
    pos: usize,
}

impl std::io::Read for StreamReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let mut data = self.buf.data.lock().unwrap();
        while self.pos >= data.0.len() && !data.1 {
            data = self.buf.cv.wait(data).unwrap();
        }
        let n = (data.0.len() - self.pos).min(out.len());
        out[..n].copy_from_slice(&data.0[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

impl Drop for StreamReader {
    fn drop(&mut self) {
        // skipped before the download finished: stop it rather than fetch a song nobody hears
        self.buf.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Direct audio addresses of videos, looked up ahead of a click: ffmpeg starts from one in about
/// half a second, where `youtube_stream` spends two on the lookup first. One yt-dlp run handles
/// them all, so its start-up (slow on Windows) is paid once. Addresses expire after a few hours.
pub fn youtube_urls(ids: &[String]) -> Vec<(String, String)> {
    let Ok(out) = tool("yt-dlp")
        .args(["-f", BEST_AUDIO, "--no-warnings", "--no-playlist", "--ignore-errors", "--extractor-args", FAST_CLIENT, "--print", "%(id)s %(url)s"])
        .args(ids.iter().map(|id| format!("https://www.youtube.com/watch?v={id}")))
        .output()
    else {
        return vec![];
    };
    parse_urls(&String::from_utf8_lossy(&out.stdout))
}

/// yt-dlp's "<id> <url>" lines; anything else (a failed video prints nothing or "NA") is skipped.
fn parse_urls(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|l| l.trim().split_once(' '))
        .filter(|(_, url)| url.starts_with("https://"))
        .map(|(id, url)| (id.to_string(), url.to_string()))
        .collect()
}

/// Download a video's audio into the cache (used to prefetch the next song) and return the path.
pub fn youtube_audio(id: &str) -> Result<String, String> {
    let dir = yt_dir();
    if let Some(p) = youtube_cached(id) {
        return Ok(p);
    }
    let _ = std::fs::create_dir_all(&dir);
    let template = dir.join("%(id)s.%(ext)s").display().to_string();
    let mut err = String::from("couldn't download video");
    // YouTube hands out the odd 403 at random; a second attempt usually gets through
    for attempt in 0..3 {
        let mut cmd = tool("yt-dlp");
        cmd.current_dir(&dir);
        cmd.args(["-f", BEST_AUDIO, "--no-warnings", "--no-playlist", "--no-progress", "--retries", "5", "-o", &template, "--print", "after_move:filepath"]);
        if attempt == 0 {
            cmd.args(["--extractor-args", FAST_CLIENT]); // fast path first, YouTube's default clients after
        }
        let out = cmd.arg(format!("https://www.youtube.com/watch?v={id}")).output().map_err(|e| format!("yt-dlp not found: {e}"))?;
        if let Some(path) = String::from_utf8_lossy(&out.stdout).lines().last().filter(|l| Path::new(l).exists()) {
            return Ok(path.to_string());
        }
        if let Some(line) = String::from_utf8_lossy(&out.stderr).lines().last() {
            err = line.trim_start_matches("ERROR: ").to_string();
        }
    }
    Err(err)
}

/// The song a station is playing right now, from the stream's ICY metadata. Reads only up to
/// the first metadata block (a few KB), so it's cheap to call every so often.
pub fn radio_now(url: &str) -> Option<String> {
    use std::io::Read;
    let resp = ureq::get(url)
        .set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) sonavelt/0.1")
        .set("Icy-MetaData", "1")
        .timeout(std::time::Duration::from_secs(10))
        .call()
        .ok()?;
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
        ("Radio Paradise", "eclectic rock & more", "https://stream.radioparadise.com/mp3-192", "https://radioparadise.com/apple-touch-icon.png"),
        ("FIP", "Radio France · jazz/world/everything", "https://icecast.radiofrance.fr/fip-midfi.mp3", "https://www.fip.fr/dist/favicons/logo-120.png"),
        ("FIP Groove", "Radio France · funk & soul", "https://icecast.radiofrance.fr/fipgroove-midfi.mp3", "https://www.fip.fr/dist/favicons/logo-120.png"),
        ("KEXP 90.3", "Seattle · indie", "https://kexp-mp3-128.streamguys1.com/kexp128.mp3", "https://www.kexp.org/apple-touch-icon.png"),
        ("NTS 1", "London · underground", "https://stream-relay-geo.ntslive.net/stream", "https://www.nts.live/apple-touch-icon.png"),
        ("Nightride FM", "synthwave", "https://stream.nightride.fm/nightride.mp3", "https://nightride.fm/thumbnail.png"),
        ("Chillsynth", "chill synthwave", "https://stream.nightride.fm/chillsynth.mp3", "https://nightride.fm/thumbnail.png"),
        ("Jazz24", "straight-ahead jazz", "https://live.wostreaming.net/direct/ppm-jazz24mp3-ibc1", "https://www.jazz24.org/apple-touch-icon.png"),
        (
            "BBC Radio 1",
            "UK · pop & dance",
            "http://as-hls-ww-live.akamaized.net/pool_904/live/ww/bbc_radio_one/bbc_radio_one.isml/bbc_radio_one-audio%3d96000.norewind.m3u8",
            "https://cdn-radiotime-logos.tunein.com/s24939q.png",
        ),
    ]
    .into_iter()
    .map(|(name, desc, url, art)| Track { title: name.into(), artist: desc.into(), source: Source::Radio(url.into()), duration: None, art: Some(art.into()) })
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
        ureq::get(&format!("{base}/topvote/80")).query("hidebroken", "true")
    } else {
        ureq::get(&format!("{base}/search"))
            .query(if by_tag { "tag" } else { "name" }, query)
            .query("order", "votes")
            .query("reverse", "true")
            .query("hidebroken", "true")
            .query("limit", "80")
    };
    let list: Vec<Value> = req.set("User-Agent", UA).call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())?;
    // a name search is a station you asked for; lists and genres should hold music only
    let stations: Vec<Track> = list.iter().filter(|s| !query.is_empty() && !by_tag || music_station(s)).filter_map(station).collect();
    // radio-browser still lists some streams that have moved or died; check them all at once
    let alive: Vec<bool> = std::thread::scope(|s| {
        let jobs: Vec<_> = stations.iter().map(|t| s.spawn(move || stream_alive(&t.source))).collect();
        jobs.into_iter().map(|j| j.join().unwrap_or(None) != Some(false)).collect()
    });
    let stations: Vec<Track> = stations.into_iter().zip(alive).filter_map(|(t, ok)| ok.then_some(t)).collect();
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
    let url = s["url_resolved"].as_str().filter(|u| !u.is_empty())?;
    let tags: Vec<&str> = s["tags"].as_str().unwrap_or("").split(',').filter(|t| !t.is_empty()).take(3).collect();
    let country = s["countrycode"].as_str().unwrap_or("");
    // logo candidates, best first: the listed logo, then the station's website to find one on
    let art: Vec<&str> = [s["favicon"].as_str(), s["homepage"].as_str()].into_iter().flatten().filter(|u| u.starts_with("http")).collect();
    Some(Track {
        title: s["name"].as_str()?.trim().to_string(),
        artist: [country.to_string(), tags.join(", ")].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · "),
        source: Source::Radio(url.to_string()),
        duration: None,
        art: (!art.is_empty()).then(|| art.join(" ")),
    })
}

/// Does this stream answer? `Some(false)` only when it surely won't (an HTTP error, no such
/// host, refused); slow or odd servers are given the benefit of the doubt.
fn stream_alive(source: &Source) -> Option<bool> {
    let Source::Radio(url) = source else { return Some(true) };
    match ureq::get(url).set("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) sonavelt/0.1").timeout(std::time::Duration::from_secs(5)).call() {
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
    let list: Vec<Value> = ureq::get("https://de1.api.radio-browser.info/json/stations/search")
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

pub struct Lyrics {
    pub synced: bool,
    pub lines: Vec<(f64, String)>,
}

pub fn lyrics(t: &Track) -> Result<Lyrics, String> {
    // the search drops "(Instrumental)" with the other brackets, and would find the sung version's words
    if t.title.to_lowercase().contains("instrumental") {
        return Err("No lyrics: instrumental".into());
    }
    let (artist, title) = clean_title(t);
    let search = |query: &[(&str, &str)]| -> Result<Vec<Value>, String> {
        let mut req = ureq::get("https://lrclib.net/api/search").set("User-Agent", UA);
        for (k, v) in query {
            req = req.query(k, v);
        }
        req.call().map_err(|e| e.to_string())?.into_json().map_err(|e| e.to_string())
    };
    let mut hits = if artist.is_empty() { vec![] } else { search(&[("track_name", &title), ("artist_name", &artist)])? };
    if hits.is_empty() && !artist.is_empty() {
        hits = search(&[("q", &format!("{artist} {title}"))])?;
    }
    // the channel isn't always the artist (lyrics channels, re-uploads)
    if hits.is_empty() {
        hits = search(&[("q", &title)])?;
    }
    // "Artist - Song" names the artist for sure; a bare song title only has the channel, which may be a lyrics channel
    let sure = t.title.contains(" - ");
    let hit = best_lyrics(&hits, &artist, sure, t.duration).ok_or("No lyrics found")?;
    if let Some(synced) = hit["syncedLyrics"].as_str() {
        return Ok(Lyrics { synced: true, lines: parse_lrc(synced) });
    }
    let plain = hit["plainLyrics"].as_str().unwrap_or_default();
    Ok(Lyrics { synced: false, lines: plain.lines().map(|l| (0.0, l.to_string())).collect() })
}

/// The search hit that is this song: by the same artist (or, when the artist is only a guess, of the
/// same length), synced if possible. A title-only search otherwise returns another artist's song with the same name.
fn best_lyrics<'a>(hits: &'a [Value], artist: &str, artist_sure: bool, duration: Option<f64>) -> Option<&'a Value> {
    let want = crate::library::artist_key(artist);
    hits.iter()
        .enumerate()
        .filter(|(_, h)| h["syncedLyrics"].is_string() || h["plainLyrics"].is_string())
        .map(|(i, h)| {
            let theirs = crate::library::artist_key(h["artistName"].as_str().unwrap_or_default());
            let same_artist = want.is_empty() || (!theirs.is_empty() && (theirs.contains(&want) || want.contains(&theirs)));
            // music videos often run a few seconds longer than the song
            let same_length = matches!((duration, h["duration"].as_f64()), (Some(a), Some(b)) if (a - b).abs() < 8.0);
            ((same_artist, same_length, h["syncedLyrics"].is_string(), std::cmp::Reverse(i)), h)
        })
        .filter(|((same_artist, same_length, ..), _)| *same_artist || (!artist_sure && *same_length))
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, h)| h)
}

/// "Artist - Song (Official Video) [4K]" -> ("Artist", "Song")
pub fn clean_title(t: &Track) -> (String, String) {
    let mut s = String::new();
    let mut depth = 0;
    for c in t.title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ if depth == 0 => s.push(c),
            _ => {}
        }
    }
    let s = s.replace("Official Video", "").replace("Lyrics", "");
    match s.split_once(" - ") {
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
    let list = ureq::get(&url).set("User-Agent", UA).query("categories", r#"["music_offtopic"]"#).timeout(std::time::Duration::from_secs(5)).call();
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

fn parse_lrc(s: &str) -> Vec<(f64, String)> {
    let mut lines: Vec<(f64, String)> = vec![];
    for l in s.lines() {
        // "[00:12.00][00:45.00]chorus": one line, sung at every timestamp in front of it
        let (mut stamps, mut rest) = (vec![], l.trim());
        while let Some((stamp, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(t) = stamp.split_once(':').and_then(|(m, sec)| Some(m.parse::<f64>().ok()? * 60.0 + sec.parse::<f64>().ok()?)) else { break };
            stamps.push(t);
            rest = after;
        }
        lines.extend(stamps.into_iter().map(|t| (t, rest.trim().to_string())));
    }
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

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

        let found = scan_folder(dir.to_str().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        let get = |t: &str| found.iter().find(|x| x.title == t).unwrap_or_else(|| panic!("{t} missing from {found:?}"));
        assert_eq!(get("Real Title").artist, "Real Artist");
        assert_eq!(get("Some Song").artist, "Some Band");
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
        };
        assert_eq!(clean_title(&t), ("Daft Punk".into(), "One More Time".into()));
        let t = Track { title: "Runaway".into(), artist: "AURORA - Topic".into(), ..t };
        assert_eq!(clean_title(&t), ("AURORA".into(), "Runaway".into()));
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
    fn looked_up_addresses() {
        let out = "abc https://rr1.googlevideo.com/videoplayback?x=1\nbad NA\n\nxyz https://rr2.googlevideo.com/v\n";
        assert_eq!(
            parse_urls(out),
            [
                ("abc".to_string(), "https://rr1.googlevideo.com/videoplayback?x=1".to_string()),
                ("xyz".to_string(), "https://rr2.googlevideo.com/v".to_string())
            ]
        );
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
        let hits = [hit("JMSN", 262.0, true), hit("David Kushner", 181.0, false), hit("David Kushner", 181.0, true)];
        let artist = |h: Option<&Value>| h.map(|h| (h["artistName"].as_str().unwrap().to_string(), h["syncedLyrics"].is_string()));
        assert_eq!(artist(best_lyrics(&hits, "David Kushner", false, Some(183.0))), Some(("David Kushner".into(), true)));
        // a lyrics channel uploaded it: the length still finds it
        assert_eq!(artist(best_lyrics(&hits, "7clouds", false, Some(183.0))), Some(("David Kushner".into(), true)));
        assert_eq!(artist(best_lyrics(&hits, "7clouds", false, Some(400.0))), None);
        assert_eq!(artist(best_lyrics(&hits, "", false, None)), Some(("JMSN".into(), true)));
        // "Marvel83' - Dirty Dog", an instrumental: another artist's song of the same length is not it
        assert_eq!(artist(best_lyrics(&hits, "Marvel83'", true, Some(183.0))), None);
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
        };
        let l = super::lyrics(&t).unwrap();
        assert!(l.synced);
        let text: String = l.lines.iter().map(|(_, l)| l.to_lowercase()).collect();
        assert!(text.contains("dirty dog"), "{text}");
    }

    #[test]
    #[ignore]
    fn radio_search_drops_dead_streams() {
        let found = super::radio_search("lofi", true).unwrap();
        eprintln!("{} live lofi stations", found.len());
        assert!(found.len() > 10);
        let dead = ["stream.0nlineradio.com/lo-fi", "0nlineradio.radioho.st/0r-lo-fi", "stream.epic-lounge.com/workday-lounge"];
        for t in &found {
            let super::Source::Radio(url) = &t.source else { continue };
            assert!(!dead.iter().any(|d| url.contains(d)), "dead stream listed: {url}");
        }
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
        let p = super::youtube_audio("FGBhQbmPwH8").unwrap();
        let out = std::process::Command::new("ffmpeg").args(["-v", "error", "-i", &p, "-t", "1", "-f", "f32le", "-"]).output().unwrap();
        assert!(out.stdout.len() > 100_000, "{}", String::from_utf8_lossy(&out.stderr));
    }
}
