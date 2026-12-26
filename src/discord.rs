//! Discord Rich Presence: "Listening to Sonavelt" with the song, artist, cover and a progress bar.
//! Talks to the Discord app over its local IPC socket; nothing leaves the computer from here.

use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The song Discord should show, or none when paused or stopped.
#[derive(Clone, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art: Option<String>,
    /// Unix milliseconds the song would have started at, and would end at.
    pub start_ms: u64,
    pub end_ms: Option<u64>,
}

/// The "Sonavelt" application on Discord's developer portal; its name is what follows "Listening to".
const APP: &str = "1576989145463529532";
/// The logo from the website: the picture for songs without a cover, and the small badge on covers.
const LOGO: &str = "https://sonavelt.org/img/logo.png";
const SITE: &str = "https://sonavelt.org/";

pub struct Discord {
    tx: Sender<Option<Song>>,
    last: Option<Song>,
}

impl Discord {
    pub fn spawn() -> Option<Self> {
        let app = APP.to_string();
        let (tx, rx) = channel();
        std::thread::spawn(move || worker(&app, rx));
        Some(Self { tx, last: None })
    }

    /// Called every frame; only real changes reach Discord (a seek moves `start_ms` by more than a couple of seconds).
    pub fn update(&mut self, song: Option<Song>) {
        let same = match (&self.last, &song) {
            (Some(a), Some(b)) => a.title == b.title && a.artist == b.artist && a.art == b.art && a.start_ms.abs_diff(b.start_ms) < 2000,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.last = song.clone();
            let _ = self.tx.send(song);
        }
    }
}

/// Whether Discord should show the song: the setting is on, no private session is running, and it is playing.
pub fn shown(enabled: bool, private: bool, playing: bool) -> bool {
    enabled && !private && playing
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

trait Pipe: Read + Write + Send {}
impl<T: Read + Write + Send> Pipe for T {}

fn worker(app: &str, rx: Receiver<Option<Song>>) {
    let mut want: Option<Song> = None;
    let mut pipe: Option<Box<dyn Pipe>> = None;
    let mut dirty = false;
    let mut tried: Option<Instant> = None;
    loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(s) => {
                want = s;
                dirty = true;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        // Discord may start after Sonavelt, or restart: try again every 15 s
        // only connect when there's something to show: with the setting off, Discord never hears from Sonavelt
        if pipe.is_none() && want.is_some() && tried.is_none_or(|t| t.elapsed() > Duration::from_secs(15)) {
            tried = Some(Instant::now());
            pipe = connect(app);
            dirty = pipe.is_some();
        }
        if dirty && let Some(p) = &mut pipe {
            dirty = false;
            if send(p, 1, &activity(want.as_ref())).and_then(|_| recv(p)).is_err() {
                pipe = None;
                dirty = true;
            }
        }
    }
}

fn activity(song: Option<&Song>) -> serde_json::Value {
    let activity = song.map(|s| {
        let mut timestamps = serde_json::json!({ "start": s.start_ms });
        if let Some(end) = s.end_ms {
            timestamps["end"] = end.into();
        }
        // the logo is the one thing that clicks: it opens the website
        let mut assets = serde_json::json!({ "large_image": s.art.as_deref().unwrap_or(LOGO) });
        if s.art.is_none() {
            assets["large_url"] = SITE.into();
        } else {
            assets["small_image"] = LOGO.into();
            assets["small_text"] = "Sonavelt".into();
            assets["small_url"] = SITE.into();
        }
        // Discord shows `large_text` as a third line too, so only an album (a radio station) earns one
        if !s.album.is_empty() {
            assets["large_text"] = fit(&s.album).into();
        }
        // type 2 is "Listening to", and status_display_type 2 puts the song, not "Sonavelt", in friends lists.
        // Discord wants every text 2 to 128 characters.
        serde_json::json!({
            "type": 2,
            "status_display_type": 2,
            "details": fit(&s.title),
            "state": fit(&if s.artist.is_empty() { "Live radio".into() } else { format!("by {}", s.artist) }),
            "timestamps": timestamps,
            "assets": assets,
        })
    });
    serde_json::json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": std::process::id(), "activity": activity },
        "nonce": now_ms().to_string(),
    })
}

fn fit(s: &str) -> String {
    let s: String = s.chars().take(128).collect();
    if s.chars().count() < 2 { format!("{s:<2}") } else { s }
}

fn connect(app: &str) -> Option<Box<dyn Pipe>> {
    for i in 0..10 {
        if let Some(mut p) = open(i)
            && send(&mut p, 0, &serde_json::json!({ "v": 1, "client_id": app })).and_then(|_| recv(&mut p)).is_ok()
        {
            return Some(p);
        }
    }
    None
}

#[cfg(unix)]
fn open(i: u32) -> Option<Box<dyn Pipe>> {
    let run = std::path::PathBuf::from(std::env::var("XDG_RUNTIME_DIR").or_else(|_| std::env::var("TMPDIR")).unwrap_or_else(|_| "/tmp".into()));
    // any client: Discord, Vesktop, arRPC... Flatpak and Snap ones put the socket in their own folder
    let sub = |dir: std::path::PathBuf, tail: &str| -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path().join(tail)).collect()
    };
    [vec![run.clone(), run.join("snap.discord")], sub(run.join("app"), ""), sub(run.join(".flatpak"), "xdg-run")]
        .concat()
        .into_iter()
        .find_map(|dir| std::os::unix::net::UnixStream::connect(dir.join(format!("discord-ipc-{i}"))).ok())
        .map(|s| {
            // a client that stops answering must not hold the worker in a read forever; a timeout drops the pipe and retries
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
            Box::new(s) as Box<dyn Pipe>
        })
}

#[cfg(windows)]
fn open(i: u32) -> Option<Box<dyn Pipe>> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok()?;
    Some(Box::new(f))
}

/// A frame is a little-endian opcode and length, then JSON.
fn send(p: &mut Box<dyn Pipe>, op: u32, body: &serde_json::Value) -> std::io::Result<()> {
    let json = body.to_string();
    let mut frame = Vec::with_capacity(8 + json.len());
    frame.extend(op.to_le_bytes());
    frame.extend((json.len() as u32).to_le_bytes());
    frame.extend(json.as_bytes());
    p.write_all(&frame)
}

fn recv(p: &mut Box<dyn Pipe>) -> std::io::Result<()> {
    let mut head = [0u8; 8];
    p.read_exact(&mut head)?;
    let op = u32::from_le_bytes(head[..4].try_into().unwrap());
    let len = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
    // anything can listen on that socket name: a reply claiming gigabytes is not Discord
    if len > 1 << 20 {
        return Err(std::io::Error::other("oversized reply"));
    }
    let mut body = vec![0u8; len];
    p.read_exact(&mut body)?;
    // opcode 2 is Discord closing the connection (a wrong application ID, for one)
    if op == 2 { Err(std::io::Error::other(String::from_utf8_lossy(&body).into_owned())) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_shows_the_song_or_clears() {
        let s = Song { title: "Runaway".into(), artist: "AURORA".into(), album: String::new(), art: None, start_ms: 1000, end_ms: Some(250_000) };
        let a = activity(Some(&s));
        assert_eq!(a["args"]["activity"]["type"], 2);
        assert_eq!(a["args"]["activity"]["details"], "Runaway");
        assert_eq!(a["args"]["activity"]["state"], "by AURORA");
        assert_eq!(a["args"]["activity"]["assets"]["large_image"], LOGO);
        assert_eq!(a["args"]["activity"]["timestamps"]["end"], 250_000);
        assert!(activity(None)["args"]["activity"].is_null());
        assert_eq!(fit("x"), "x ");
    }

    #[test]
    fn presence_needs_the_setting_no_private_session_and_playback() {
        assert!(shown(true, false, true));
        assert!(!shown(false, false, true));
        assert!(!shown(true, true, true));
        assert!(!shown(true, false, false));
    }
}
