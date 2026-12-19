//! Where music comes from: local folder, YouTube (via yt-dlp), internet radio (radio-browser.info),
//! and lyrics (lrclib.net). All functions block; call them from a worker thread.

use crate::library::{Source, Track};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::process::Stdio;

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
    let out = youtube_command().ok()?.args(["--flat-playlist", "-I", "1", "--no-warnings", "--print", "playlist_title", url]).output().ok()?;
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
    // Start the session while the first search is running, before a song is selected.
    static WARM: std::sync::Once = std::sync::Once::new();
    WARM.call_once(|| {
        std::thread::spawn(visitor);
    });
    let out = youtube_command()?.args(["--flat-playlist", "-j", "--no-warnings"]).args(args).output().map_err(|e| format!("yt-dlp not found: {e}"))?;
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

const PLAYER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
static PLAYER: std::sync::LazyLock<ureq::Agent> =
    std::sync::LazyLock::new(|| ureq::AgentBuilder::new().user_agent(PLAYER_UA).timeout(std::time::Duration::from_secs(3)).build());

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
    let value = PLAYER.get("https://www.youtube.com/").call().ok().and_then(|response| {
        let mut head = Vec::new();
        response.into_reader().take(256 * 1024).read_to_end(&mut head).ok()?;
        let html = String::from_utf8_lossy(&head);
        let token = html.split_once("\"VISITOR_DATA\":\"")?.1.split_once('"')?.0;
        (!token.is_empty() && token.len() <= 4096 && token.bytes().all(|c| c.is_ascii_graphic())).then(|| token.to_owned())
    });
    *session = Some((Instant::now(), value.clone()));
    value
}

fn player_urls(data: &Value, id: &str) -> Vec<String> {
    if data["playabilityStatus"]["status"] != "OK" || data["videoDetails"]["videoId"] != id {
        return vec![];
    }
    let Some(formats) = data["streamingData"]["adaptiveFormats"].as_array() else { return vec![] };
    // Opus and AAC have seek indexes. Only pass direct HTTPS media links to ffmpeg.
    [251, 140]
        .into_iter()
        .filter_map(|itag| {
            let f = formats.iter().find(|f| f["itag"] == itag && f["audioTrack"]["audioIsDefault"] != false)?;
            let url = f["url"].as_str()?;
            let (host, _) = url.strip_prefix("https://")?.split_once('/')?;
            (host.ends_with(".googlevideo.com")
                && host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
                && !url.contains(char::is_whitespace))
            .then(|| url.to_owned())
        })
        .collect()
}

fn player(id: &str) -> Option<Vec<String>> {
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
    Some(player_urls(&response.into_json().ok()?, id))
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
    for resolve in [youtube_urls, fallback_urls, standard_urls] {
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
    audio_command(id, false)?.args(["-f", BEST_AUDIO, "-q", "-o", "-"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())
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
    let sure = t.title.contains(" - ") || artist != t.artist.trim_end_matches(" - Topic");
    let hit = best_lyrics(&hits, &artist, sure, &title, t.duration).ok_or("No lyrics found")?;
    lyrics_from_hit(t, hit)
}

fn speed_edit(title: &str) -> bool {
    let lower = title.to_lowercase().replace('-', " ");
    ["slowed", "slower", "sped up", "speed up", "nightcore"].iter().any(|s| lower.contains(s))
}

fn lyrics_from_hit(t: &Track, hit: &Value) -> Result<Lyrics, String> {
    if let Some(synced) = hit["syncedLyrics"].as_str() {
        let mut lines = parse_lrc(synced);
        // Only a speed edit stretches the entire recording. A video intro or outro doesn't.
        let mut reliable = true;
        if let (Some(actual), Some(original)) = (t.duration, hit["duration"].as_f64())
            && actual > 0.0
            && original > 0.0
            && (actual - original).abs() > 2.0
        {
            let ratio = actual / original;
            if speed_edit(&t.title) && (0.65..=1.5).contains(&ratio) {
                for (ts, _) in &mut lines {
                    *ts *= ratio;
                }
            } else {
                reliable = (actual - original).abs() < 8.0;
            }
        }
        if !lines.is_empty() {
            return Ok(Lyrics { synced: reliable, lines });
        }
    }
    let plain = hit["plainLyrics"].as_str().filter(|s| !s.trim().is_empty()).ok_or("No lyrics found")?;
    Ok(Lyrics { synced: false, lines: plain.lines().map(|l| (0.0, l.to_string())).collect() })
}

/// The search hit that is this song: by the same artist (or, when the artist is only a guess, of the
/// same length), synced if possible. A title-only search otherwise returns another artist's song with the same name.
fn best_lyrics<'a>(hits: &'a [Value], artist: &str, artist_sure: bool, title: &str, duration: Option<f64>) -> Option<&'a Value> {
    let want = crate::library::artist_key(artist);
    hits.iter()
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
    let s = s.replace(['–', '—'], " - ");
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
        };
        assert_eq!(clean_title(&t), ("Demo Artist".into(), "Song".into()));
        let hit = serde_json::json!({"duration": 220.0, "syncedLyrics": "[01:50.50]halfway\n[offset:+500]"});
        let l = lyrics_from_hit(&t, &hit).unwrap();
        assert!(l.synced);
        assert!((l.lines[0].0 - 133.5).abs() < 0.001);
        t.title = "Song (sped-up)".into();
        t.duration = Some(180.0);
        assert_eq!(lyrics_from_hit(&t, &hit).unwrap().lines[0].0, 90.0);
        t.title = "Song (Official Video)".into();
        assert!(!lyrics_from_hit(&t, &hit).unwrap().synced);
        t.duration = Some(224.0);
        assert_eq!(lyrics_from_hit(&t, &hit).unwrap().lines[0].0, 110.0);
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
        let hits = [hit("JMSN", 262.0, true), hit("David Kushner", 181.0, false), hit("David Kushner", 181.0, true)];
        let artist = |h: Option<&Value>| h.map(|h| (h["artistName"].as_str().unwrap().to_string(), h["syncedLyrics"].is_string()));
        assert_eq!(artist(best_lyrics(&hits, "David Kushner", false, "Dirty Dog", Some(183.0))), Some(("David Kushner".into(), true)));
        // a lyrics channel uploaded it: the length still finds it
        assert_eq!(artist(best_lyrics(&hits, "7clouds", false, "Dirty Dog", Some(183.0))), Some(("David Kushner".into(), true)));
        assert_eq!(artist(best_lyrics(&hits, "7clouds", false, "Dirty Dog", Some(400.0))), None);
        assert_eq!(artist(best_lyrics(&hits, "", false, "Dirty Dog", None)), Some(("JMSN".into(), true)));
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
        let p = std::env::temp_dir().join(format!("sonavelt-{}.audio", std::process::id()));
        let result = super::download_to("FGBhQbmPwH8", &p);
        let out = super::tool("ffmpeg").args(["-v", "error", "-i"]).arg(&p).args(["-t", "1", "-f", "f32le", "-"]).output().unwrap();
        let _ = std::fs::remove_file(p);
        result.unwrap();
        assert!(out.stdout.len() > 100_000, "{}", String::from_utf8_lossy(&out.stderr));
    }
}
