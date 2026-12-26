//! Your own music server (Navidrome, or another that speaks the Subsonic API): its songs join the ones in your music
//! folder, so albums, artists and search have them too. The address and a sign-in derived from the password are in a file
//! of their own; the password itself is never kept.

use super::*;
use crate::sources::{Filed, WEB};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::RwLock;

/// As many as one scan of the music folder reads.
const MOST: usize = 50_000;
const PAGE: usize = 500;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Server {
    url: String,
    user: String,
    /// The API's sign-in: a hash of the password with this salt
    token: String,
    salt: String,
}

/// A song as the server lists it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Song {
    id: String,
    title: String,
    artist: String,
    album: String,
    by: String,
    cover: String,
    length: f64,
    disc: u32,
    number: u32,
    year: u16,
}

/// What the server had last time, and how it said it stood then.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    of: String,
    stamp: String,
    songs: Vec<Song>,
}

/// Asked for by the player and the picture loaders, on threads of their own.
static SERVER: RwLock<Option<Server>> = RwLock::new(None);

fn server() -> Option<Server> {
    SERVER.read().ok()?.clone()
}

pub fn connected() -> bool {
    SERVER.read().is_ok_and(|s| s.is_some())
}

fn path() -> std::path::PathBuf {
    library::dir().join("subsonic.json")
}

fn kept_path() -> std::path::PathBuf {
    dirs::cache_dir().unwrap_or_default().join("sonavelt").join("server-songs.json")
}

pub fn load() {
    let found = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Server>(&b).ok()).filter(|s| !s.url.is_empty());
    if let Ok(mut s) = SERVER.write() {
        *s = found;
    }
}

/// The address as people type it. Without a scheme it is https: a sign-in shouldn't travel in the open unasked.
fn address(typed: &str) -> String {
    let t = typed.trim().trim_end_matches('/');
    let t = t.strip_suffix("/rest").unwrap_or(t).trim_end_matches('/');
    if t.starts_with("http://") || t.starts_with("https://") { t.into() } else { format!("https://{t}") }
}

impl Server {
    fn new(url: &str, user: &str, password: &str) -> Self {
        let salt = library::new_playlist_id();
        Self { url: address(url), user: user.trim().into(), token: md5(format!("{password}{salt}").as_bytes()), salt }
    }

    fn request(&self, what: &str, with: &[(&str, &str)]) -> ureq::Request {
        let base = [("u", self.user.as_str()), ("t", &self.token), ("s", &self.salt), ("v", "1.16.1"), ("c", "Sonavelt"), ("f", "json")];
        let ask = WEB.get(&format!("{}/rest/{what}", self.url)).timeout(Duration::from_secs(20));
        base.iter().chain(with).fold(ask, |r, (k, v)| r.query(k, v))
    }

    fn ask(&self, what: &str, with: &[(&str, &str)]) -> Result<Value, String> {
        // an error's own text has the address with the sign-in in it
        let answer = self.request(what, with).call().map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("The server answered with error {code}"),
            _ if self.url.starts_with("https://") => "Couldn't reach the server. If it has no https, start its address with http://".into(),
            _ => "Couldn't reach the server".to_string(),
        })?;
        let mut body: Value = answer.into_json().map_err(|_| "There's no Subsonic server at that address")?;
        let body = body["subsonic-response"].take();
        match (body["status"].as_str(), body["error"]["code"].as_u64()) {
            (Some("ok"), _) => Ok(body),
            (_, Some(40)) => Err("Wrong username or password".into()),
            (Some(_), _) => Err(body["error"]["message"].as_str().unwrap_or("The server refused").into()),
            _ => Err("There's no Subsonic server at that address".into()),
        }
    }

    fn songs(&self) -> Result<Vec<Song>, String> {
        let mut all: Vec<Song> = vec![];
        while all.len() < MOST {
            let (count, from) = (PAGE.to_string(), all.len().to_string());
            let page = self.ask("search3", &[("query", ""), ("artistCount", "0"), ("albumCount", "0"), ("songCount", &count), ("songOffset", &from)])?;
            let list = page["searchResult3"]["song"].as_array().cloned().unwrap_or_default();
            all.extend(list.iter().filter_map(song));
            if list.len() < PAGE {
                break;
            }
        }
        let mut seen = HashSet::new();
        all.retain(|s| seen.insert(s.id.clone()));
        Ok(all)
    }
}

fn song(v: &Value) -> Option<Song> {
    let text = |k: &str| v[k].as_str().unwrap_or_default().trim().to_string();
    let number = |k: &str| v[k].as_u64().unwrap_or(0) as u32;
    let s = Song {
        id: text("id"),
        title: text("title"),
        artist: text("artist"),
        album: text("album"),
        by: text("displayAlbumArtist"),
        cover: text("coverArt"),
        length: v["duration"].as_f64().unwrap_or(0.0),
        disc: number("discNumber"),
        number: number("track"),
        year: number("year") as u16,
    };
    (!s.id.is_empty() && !s.title.is_empty() && v["isVideo"] != true).then_some(s)
}

impl From<Song> for Filed {
    fn from(s: Song) -> Self {
        let some = |t: String| Some(t).filter(|t| !t.is_empty());
        let album = some(s.album);
        let track = Track {
            title: s.title,
            artist: s.artist,
            source: Source::Server(s.id),
            duration: Some(s.length).filter(|d| *d > 0.0),
            art: some(s.cover),
            album: album.clone(),
        };
        Filed { track, album, by: some(s.by), folder: None, place: (s.disc, s.number), year: Some(s.year).filter(|y| *y > 0) }
    }
}

fn kept() -> Kept {
    std::fs::read(kept_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn whose(s: &Server) -> String {
    format!("{} {}", s.user, s.url)
}

/// Its songs as they were last time.
pub fn songs() -> Vec<Filed> {
    let Some(s) = server() else { return vec![] };
    let kept = kept();
    if kept.of == whose(&s) { kept.songs.into_iter().map(Filed::from).collect() } else { vec![] }
}

/// Reads its songs again, when it says there's something new. True when they changed.
pub fn refresh() -> Result<bool, String> {
    let Some(s) = server() else { return Ok(false) };
    let status = s.ask("getScanStatus", &[]).map(|b| b["scanStatus"].clone());
    // not every server tells when it last looked: without that its songs are read each time
    let stamp = status.ok().filter(|v| v["lastScan"].is_string()).map(|v| format!("{} {}", v["count"], v["lastScan"])).unwrap_or_default();
    let old = kept();
    let same = old.of == whose(&s);
    if same && !stamp.is_empty() && old.stamp == stamp {
        return Ok(false);
    }
    let songs = s.songs()?;
    let changed = !same || songs != old.songs;
    // disconnected or changed meanwhile
    if server().as_ref() != Some(&s) {
        return Ok(false);
    }
    if let Ok(data) = serde_json::to_vec(&Kept { of: whose(&s), stamp, songs }) {
        let _ = std::fs::create_dir_all(kept_path().parent().unwrap_or(std::path::Path::new(".")));
        let _ = std::fs::write(kept_path(), data);
    }
    Ok(changed)
}

/// Where a song plays from, and where its cover is.
pub fn stream(id: &str) -> Option<String> {
    Some(server()?.request("stream", &[("id", id), ("format", "raw")]).url().to_string())
}

pub fn cover(id: &str, size: u32) -> Option<String> {
    Some(server()?.request("getCoverArt", &[("id", id), ("size", &size.to_string())]).url().to_string())
}

/// Counts a play on the server, as its own apps do.
pub fn played(id: &str) {
    if let Some(s) = server() {
        let id = id.to_string();
        std::thread::spawn(move || s.ask("scrobble", &[("id", &id)]));
    }
}

fn connect(url: &str, user: &str, password: &str) -> Result<(), String> {
    let s = Server::new(url, user, password);
    s.ask("ping", &[])?;
    let data = serde_json::to_vec(&s).map_err(|e| e.to_string())?;
    library::write_private(&path(), &data).map_err(|e| format!("Couldn't save the server: {e}"))?;
    if let Ok(mut now) = SERVER.write() {
        *now = Some(s);
    }
    Ok(())
}

/// The row in Settings: its fields while they're open, and how it went.
#[derive(Default)]
pub struct Form {
    open: bool,
    url: String,
    user: String,
    password: String,
    note: Option<String>,
}

impl App {
    /// Looks for new songs on the server.
    pub(crate) fn server_refresh(&mut self) {
        if server().is_some() && self.lib.settings.music() && !self.busy.contains("server") {
            self.spawn("server", || Msg::Server(refresh()));
        }
    }

    pub(crate) fn server_read(&mut self, changed: Result<bool, String>) {
        self.busy.remove("server");
        match changed {
            Ok(changed) => {
                self.server.note = None;
                if changed {
                    self.scan();
                }
            }
            Err(why) => self.server.note = Some(why),
        }
    }

    pub(crate) fn server_joined(&mut self, joined: Result<(), String>) {
        self.busy.remove("server-join");
        match joined {
            Ok(()) => {
                self.server = Form::default();
                self.server_refresh();
            }
            Err(why) => self.server.note = Some(why),
        }
    }

    pub(crate) fn server_row(&mut self, ui: &mut Ui) {
        let (joining, reading) = (self.busy.contains("server-join"), self.busy.contains("server"));
        let f = &mut self.server;
        let now = server();
        let desc = match (&f.note, &now) {
            (Some(note), _) => note.clone(),
            (None, Some(_)) if reading => "Reading its songs".into(),
            (None, Some(s)) => format!("{} on {}", s.user, s.url.split("://").last().unwrap_or_default()),
            _ => "Navidrome, or another that works with Subsonic apps".into(),
        };
        let (mut join, mut leave) = (false, false);
        row(ui, "Music server", &desc, |ui| {
            if now.is_some() {
                leave = ui.button("Disconnect").clicked();
            } else if !f.open {
                f.open = ui.button("Connect").clicked();
            } else {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    let w = ui.available_width().min(260.0);
                    ui.add(input(&mut f.url, "music.example.com", w, 14.0));
                    ui.add(input(&mut f.user, "Username", w, 14.0));
                    let r = ui.add(input(&mut f.password, "Password", w, 14.0).password(true));
                    let ready = !joining && !f.url.trim().is_empty() && !f.user.trim().is_empty();
                    join = ui.add_enabled(ready, egui::Button::new("Connect")).clicked() || ready && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
            }
        });
        if leave {
            // removed first: a sign-in left behind would connect it again at the next start
            match std::fs::remove_file(path()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => f.note = Some(format!("Couldn't disconnect: {e}")),
                _ => {
                    if let Ok(mut s) = SERVER.write() {
                        *s = None;
                    }
                    let _ = std::fs::remove_file(kept_path());
                    self.scan();
                }
            }
        } else if join {
            f.note = None;
            let (url, user, password) = (f.url.clone(), f.user.clone(), f.password.clone());
            self.spawn("server-join", move || Msg::ServerJoined(connect(&url, &user, &password)));
        }
    }
}

/// MD5, which the API's sign-in is made of. It protects nothing else here.
fn md5(data: &[u8]) -> String {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut h: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend((data.len() as u64 * 8).to_le_bytes());
    for block in msg.as_chunks::<64>().0 {
        let word = |i: usize| u32::from_le_bytes(block[i * 4..i * 4 + 4].try_into().expect("four bytes"));
        let [mut a, mut b, mut c, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => (b & c | !b & d, i),
                1 => (d & b | !d & c, (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), 7 * i % 16),
            };
            let k = (((i + 1) as f64).sin().abs() * 4_294_967_296.0) as u32;
            let turned = a.wrapping_add(f).wrapping_add(k).wrapping_add(word(g)).rotate_left(TURNS[i / 16][i % 4]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(turned));
        }
        for (h, x) in h.iter_mut().zip([a, b, c, d]) {
            *h = h.wrapping_add(x);
        }
    }
    h.iter().flat_map(|w| w.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_as_the_standard_has_it() {
        assert_eq!(md5(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5(b"message digest"), "f96b697d7cb7938d525a2f31aaf161d0");
        // the API's own example: password "sesame", salt "c19b2d"
        assert_eq!(md5(b"sesamec19b2d"), "26719a1196d2a940705a59634eb18eab");
        for (n, sum) in [(55, "ef1772b6dff9a122358552954ad0df65"), (56, "3b0c8ac703f828b04c6c197006d17218"), (64, "014842d480b571495a4a0363793f7367")] {
            assert_eq!(md5(&vec![b'a'; n]), sum, "{n}");
        }
    }

    #[test]
    fn addresses_as_people_type_them() {
        assert_eq!(address(" music.example.com/ "), "https://music.example.com");
        assert_eq!(address("http://192.168.1.5:4533"), "http://192.168.1.5:4533");
        assert_eq!(address("https://x.org/navidrome/rest/"), "https://x.org/navidrome");
    }

    #[test]
    fn a_servers_song_is_filed_like_one_of_your_files() {
        let v = serde_json::json!({"id": "a/1", "title": "Love", "album": "Blue", "artist": "Ann", "displayAlbumArtist": "Various", "track": 3, "discNumber": 2,
            "year": 2010, "coverArt": "mf-1", "duration": 189});
        let f = Filed::from(song(&v).unwrap());
        assert_eq!((f.track.source.clone(), f.track.duration, f.place, f.year), (Source::Server("a/1".into()), Some(189.0), (2, 3), Some(2010)));
        assert_eq!((f.album.as_deref(), f.by.as_deref(), f.track.art.as_deref()), (Some("Blue"), Some("Various"), Some("mf-1")));
        assert!(song(&serde_json::json!({"id": "", "title": "x"})).is_none());
        let s = Server::new("x.org", "ann & bob", "p");
        assert!(s.request("stream", &[("id", "a&u=x")]).url().contains("%26u%3Dx"));
    }

    /// Navidrome's public demo server. Run: cargo test live_demo_server -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_demo_server() {
        let s = Server::new("demo.navidrome.org", "demo", "demo");
        let songs = s.songs().unwrap();
        println!("{} songs, first {:?}", songs.len(), songs.first());
        assert!(songs.len() > 50 && songs.iter().filter(|s| !s.album.is_empty()).count() > 50);
        let mut head = vec![];
        use std::io::Read;
        s.request("stream", &[("id", &songs[0].id), ("format", "raw")]).call().unwrap().into_reader().take(4096).read_to_end(&mut head).unwrap();
        assert_eq!(head.len(), 4096);
        assert_eq!(Server::new("demo.navidrome.org", "demo", "wrong").ask("ping", &[]).unwrap_err(), "Wrong username or password");
    }
}
