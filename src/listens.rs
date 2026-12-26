//! What you play, told to ListenBrainz when you connect it: a public, open listening history, off until you paste its
//! token. The token and what couldn't be sent yet are in a file of their own, never in the library or its backups.

use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const API: &str = "https://api.listenbrainz.org/1";
const TOKENS: &str = "https://listenbrainz.org/settings/";
/// Kept while there's no connection; the oldest go first.
const WAITING: usize = 2000;
/// How many go in one request.
const BATCH: usize = 50;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listen {
    /// When the song began, unix seconds
    at: u64,
    title: String,
    artist: String,
    album: Option<String>,
    length: Option<f64>,
}

impl Listen {
    /// None for a station, and for a song nobody is named for.
    fn of(t: &Track, at: u64) -> Option<Self> {
        let (artist, title) = match t.source {
            Source::Radio(_) => return None,
            Source::YouTube(_) => sources::clean_title(t),
            Source::Local(_) | Source::Server(_) => (t.artist.clone(), t.title.clone()),
        };
        let named = !artist.trim().is_empty() && !title.trim().is_empty();
        named.then(|| Self { at, title, artist, album: t.album.clone().filter(|a| !a.is_empty()), length: t.duration })
    }

    fn payload(&self, now: bool) -> Value {
        let mut info = json!({"media_player": "Sonavelt", "submission_client": "Sonavelt", "submission_client_version": updater::VERSION});
        if let Some(d) = self.length.filter(|d| *d > 0.0) {
            info["duration_ms"] = json!((d * 1000.0) as u64);
        }
        let mut song = json!({"artist_name": self.artist, "track_name": self.title, "additional_info": info});
        if let Some(album) = &self.album {
            song["release_name"] = json!(album);
        }
        // a song playing now has no time of its own
        if now { json!({"track_metadata": song}) } else { json!({"listened_at": self.at, "track_metadata": song}) }
    }
}

/// Heard enough to count, by ListenBrainz's own rule: half of it, or four minutes.
fn counts(heard: f64, length: Option<f64>) -> bool {
    heard >= length.filter(|d| *d > 0.0).map_or(240.0, |d| (d / 2.0).min(240.0))
}

/// What `listenbrainz.json` holds.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Account {
    token: String,
    user: String,
    waiting: Vec<Listen>,
}

fn path() -> std::path::PathBuf {
    library::dir().join("listenbrainz.json")
}

#[derive(Default)]
pub struct Listens {
    account: Option<Account>,
    /// The play being followed, when it began, and whether it was told to be playing and has counted
    play: u64,
    began: u64,
    told: bool,
    counted: bool,
    retry: Option<Instant>,
    /// The token field is open, with what was typed and what was wrong with it
    typing: Option<String>,
    pub note: Option<String>,
}

/// What came of sending.
pub enum Sent {
    /// So many of the oldest are there
    Done(usize),
    /// The token isn't accepted anymore
    Refused,
    Later,
}

impl Listens {
    pub fn load() -> Self {
        let account = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice::<Account>(&b).ok()).filter(|a| !a.token.is_empty());
        Self { account, ..Default::default() }
    }

    fn save(&self) {
        if let Some(a) = &self.account
            && let Ok(data) = serde_json::to_vec(a)
        {
            let _ = library::write_private(&path(), &data);
        }
    }

    /// The token field, and what was typed in it, go when Settings closes.
    pub fn close(&mut self) {
        (self.typing, self.note) = (None, None);
    }
}

fn post(token: &str, kind: &str, payload: Vec<Value>) -> Result<(), u16> {
    let body = json!({"listen_type": kind, "payload": payload});
    let ask = sources::WEB.post(&format!("{API}/submit-listens")).set("Authorization", &format!("Token {token}")).timeout(Duration::from_secs(15));
    match ask.send_json(body) {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(code, _)) => Err(code),
        Err(_) => Err(0),
    }
}

fn send(token: &str, batch: &[Listen]) -> Sent {
    let payload = |l: &[Listen]| l.iter().map(|l| l.payload(false)).collect();
    match post(token, if batch.len() == 1 { "single" } else { "import" }, payload(batch)) {
        Ok(()) => Sent::Done(batch.len()),
        Err(401) => Sent::Refused,
        // one it won't take would hold up the ones after it: sent one by one, that one is left out
        Err(400) if batch.len() > 1 => match post(token, "single", payload(&batch[..1])) {
            Ok(()) | Err(400) => Sent::Done(1),
            Err(401) => Sent::Refused,
            Err(_) => Sent::Later,
        },
        Err(400) => Sent::Done(1),
        Err(_) => Sent::Later,
    }
}

/// Whose token this is.
fn check(token: &str) -> Result<String, String> {
    let ask = sources::WEB.get(&format!("{API}/validate-token")).set("Authorization", &format!("Token {token}")).timeout(Duration::from_secs(15));
    let wrong = || "ListenBrainz doesn't know that token".to_string();
    let answer = match ask.call() {
        Ok(r) => r.into_json::<Value>().map_err(|_| "ListenBrainz's answer couldn't be read")?,
        Err(ureq::Error::Status(400 | 401, _)) => return Err(wrong()),
        Err(_) => return Err("Couldn't reach ListenBrainz".into()),
    };
    if answer["valid"] != true {
        return Err(wrong());
    }
    answer["user_name"].as_str().map(String::from).ok_or_else(wrong)
}

impl App {
    /// Follows the song playing: told as playing once it's under way, and as listened to once it counts. `heard` is how
    /// much of this play was heard, which stands still in a private session.
    pub(crate) fn listen_tick(&mut self, t: &Track, heard: f64) {
        let l = &mut self.listens;
        let Some(account) = &mut l.account else { return };
        if l.play != self.play_gen {
            (l.play, l.told, l.counted) = (self.play_gen, false, false);
            l.began = unix_now().saturating_sub(heard as u64);
        }
        if !l.told && heard >= 3.0 {
            l.told = true;
            if let Some(now) = Listen::of(t, l.began) {
                let token = account.token.clone();
                std::thread::spawn(move || post(&token, "playing_now", vec![now.payload(true)]));
            }
        }
        if !l.counted && counts(heard, t.duration) {
            l.counted = true;
            if let Some(listen) = Listen::of(t, l.began) {
                account.waiting.push(listen);
                let over = account.waiting.len().saturating_sub(WAITING);
                account.waiting.drain(..over);
                l.retry = None;
                l.save();
            }
        }
    }

    /// Sends what's waiting, a few minutes apart while it doesn't get through.
    pub(crate) fn listens_send(&mut self) {
        let l = &mut self.listens;
        let Some(a) = l.account.as_ref().filter(|a| !a.waiting.is_empty() && !self.offline) else { return };
        if self.busy.contains("listens") || l.retry.is_some_and(|at| Instant::now() < at) {
            return;
        }
        let (token, batch) = (a.token.clone(), a.waiting[..a.waiting.len().min(BATCH)].to_vec());
        l.retry = Some(Instant::now() + Duration::from_secs(300));
        self.spawn("listens", move || {
            let sent = send(&token, &batch);
            Msg::Listens(token, sent)
        });
    }

    pub(crate) fn listens_sent(&mut self, token: &str, sent: Sent) {
        self.busy.remove("listens");
        let l = &mut self.listens;
        // the account may have been changed meanwhile
        let Some(a) = l.account.as_mut().filter(|a| a.token == token) else { return };
        match sent {
            Sent::Done(n) => {
                a.waiting.drain(..n.min(a.waiting.len()));
                (l.retry, l.note) = (None, None);
                l.save();
            }
            Sent::Refused => l.note = Some("ListenBrainz doesn't accept the token anymore".into()),
            Sent::Later => {}
        }
    }

    pub(crate) fn listens_joined(&mut self, token: String, user: Result<String, String>) {
        self.busy.remove("listens-token");
        match user {
            Ok(user) => {
                self.listens.account = Some(Account { token, user, waiting: vec![] });
                self.listens.close();
                self.listens.save();
            }
            Err(why) => self.listens.note = Some(why),
        }
    }

    pub(crate) fn listens_row(&mut self, ui: &mut Ui) {
        let checking = self.busy.contains("listens-token");
        let l = &mut self.listens;
        let desc = match (&l.note, &l.account) {
            (Some(note), _) => note.clone(),
            (None, Some(a)) => format!("Connected as {}", a.user),
            _ => "Tells it what you play. Your page there is public".into(),
        };
        let (mut join, mut leave) = (false, false);
        row(ui, "ListenBrainz", &desc, |ui| {
            if l.account.is_some() {
                leave = ui.button("Disconnect").clicked();
            } else if let Some(typed) = &mut l.typing {
                ui.horizontal(|ui| {
                    let r = ui.add(input(typed, &format!("{}  Your user token", icon::KEY), ui.available_width().min(220.0), 14.0).password(true));
                    let ready = !checking && !typed.trim().is_empty();
                    join = ui.add_enabled(ready, egui::Button::new("Connect")).clicked() || ready && r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                });
            } else if ui.button("Connect").clicked() {
                l.typing = Some(String::new());
                ui.ctx().open_url(egui::OpenUrl::new_tab(TOKENS));
            }
        });
        if leave {
            // removed first: a token left behind would connect it again at the next start
            match std::fs::remove_file(path()) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => l.note = Some(format!("Couldn't disconnect: {e}")),
                _ => *l = Listens::default(),
            }
        }
        if join {
            let token = l.typing.clone().unwrap_or_default().trim().to_string();
            self.spawn("listens-token", move || {
                let user = check(&token);
                Msg::ListensJoined(token, user)
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str, artist: &str, source: Source) -> Track {
        Track { title: title.into(), artist: artist.into(), source, duration: Some(200.0), art: None, album: None }
    }

    #[test]
    fn a_listen_names_the_artist_and_the_song() {
        let l = Listen::of(&song("Lana Del Rey - Born To Die (Official Video)", "LanaDelReyVEVO", Source::YouTube("x".into())), 7).unwrap();
        assert_eq!((l.artist.as_str(), l.title.as_str()), ("Lana Del Rey", "Born To Die"));
        let sent = l.payload(false);
        assert_eq!((&sent["listened_at"], &sent["track_metadata"]["additional_info"]["duration_ms"]), (&json!(7), &json!(200_000)));
        assert!(sent["track_metadata"].get("release_name").is_none() && l.payload(true).get("listened_at").is_none());
        assert!(Listen::of(&song("FM", "DE", Source::Radio("https://x".into())), 7).is_none());
        assert!(Listen::of(&song("Track 1", "", Source::Local("/x.mp3".into())), 7).is_none());
    }

    #[test]
    fn half_a_song_or_four_minutes_counts() {
        assert!(!counts(99.0, Some(200.0)) && counts(100.0, Some(200.0)));
        assert!(!counts(239.0, Some(3600.0)) && counts(240.0, Some(3600.0)) && !counts(200.0, None));
    }

    /// Network, no account needed. Run: cargo test live_wrong_token -- --ignored
    #[test]
    #[ignore]
    fn live_wrong_token() {
        assert_eq!(check("not-a-token").unwrap_err(), "ListenBrainz doesn't know that token");
        assert!(matches!(send("not-a-token", &[Listen { at: 1_700_000_000, title: "a".into(), artist: "b".into(), ..Default::default() }]), Sent::Refused));
    }
}
