//! Going on with what another of your devices was playing: its queue and its place in the song, in a document of their
//! own beside the library's (`sync.rs`). The device heard last holds it.

use super::*;
use crate::sync::{TrackEntry, entry_of, track};
use serde::{Deserialize, Serialize};

pub const DOC: &str = "playing";
/// How much of a queue goes along: a few songs back, and a good while ahead.
const BEFORE: usize = 20;
const QUEUE: usize = 120;
/// After a day it is only history, which Home has already.
const FRESH: u64 = 86_400;
/// How often Home looks for it while it's in front of you with nothing playing.
const LOOK: Duration = Duration::from_secs(20);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playing {
    v: u64,
    /// The device, by a random name of its own, and what it's called
    pub device: String,
    pub name: String,
    /// When it was last heard there, unix seconds
    pub at: u64,
    /// Not paused when this was written
    pub going: bool,
    pub position: f64,
    pub index: usize,
    pub queue: Vec<TrackEntry>,
}

impl Playing {
    /// Nothing for a file: the other device doesn't have it.
    pub fn of(queue: &[Track], qpos: usize, position: f64) -> Option<Self> {
        let from = qpos.saturating_sub(BEFORE);
        let shared = |t: &&Track| !t.source.own();
        queue.get(qpos).filter(shared)?;
        let index = queue[from..qpos].iter().filter(shared).count();
        let queue = queue[from..].iter().filter(shared).take(QUEUE).map(|t| entry_of(t, t.key())).collect();
        Some(Self { v: 1, position, index, queue, ..Default::default() })
    }

    pub fn read(json: &str) -> Option<Self> {
        let p: Self = serde_json::from_str(json).ok()?;
        (p.v == 1 && p.index < p.queue.len() && p.position.is_finite() && p.tracks().len() == p.queue.len()).then_some(p)
    }

    pub fn tracks(&self) -> Vec<Track> {
        self.queue.iter().filter_map(|e| track(e, &e.id)).collect()
    }

    /// Where it is by now: a song still playing went on since. One that would be over was left there.
    pub fn place(&self, now: u64) -> f64 {
        let on = self.position + if self.going { now.saturating_sub(self.at) as f64 } else { 0.0 };
        match self.queue.get(self.index).and_then(|e| e.duration) {
            Some(length) if on < length - 5.0 => on,
            _ => self.position,
        }
    }

    /// Whether to offer it here: from another device, and later than anything played on this one.
    fn offered(&self, device: &str, heard: u64, now: u64) -> bool {
        self.device != device && self.at > heard && now.saturating_sub(self.at) < FRESH
    }
}

/// What this device is called where the others name it.
fn device_name() -> String {
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else if cfg!(target_os = "macos") {
        let said = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output();
        said.ok().and_then(|o| String::from_utf8(o.stdout).ok())
    } else {
        std::fs::read_to_string("/proc/sys/kernel/hostname").ok()
    };
    name.map(|n| n.trim().split('.').next().unwrap_or_default().to_string()).filter(|n| is_name(n)).unwrap_or_else(|| "your computer".into())
}

/// Some devices are called "-".
fn is_name(name: &str) -> bool {
    name.chars().any(char::is_alphanumeric)
}

/// What goes on with playing from one device to the next.
#[derive(Default)]
pub struct Elsewhere {
    /// The newest one on the relays
    there: Option<Playing>,
    /// How far what this device was heard playing is on the relays, and on its way there
    pub sent: u64,
    pub sending: u64,
    was_going: bool,
    /// The window had the focus, and when a sync last started
    here: bool,
    pub asked: Option<Instant>,
    looked: Option<Instant>,
}

impl App {
    /// Notes that this device is the one heard, and has a pause go out soon. Nothing of a private session.
    pub(crate) fn heard_here(&mut self) {
        let going = self.playing();
        let paused = std::mem::replace(&mut self.elsewhere.was_going, going) && !going;
        // coming to this window from another device is when its song is wanted
        let here = self.ctx.input(|i| i.viewport().focused == Some(true));
        let came = !std::mem::replace(&mut self.elsewhere.here, here) && here;
        let back = came && self.elsewhere.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(60));
        let looks = here && !going && self.tube.side == tube::Side::Music && self.view == View::Home;
        if looks && !self.busy.contains("elsewhere") && (came || self.elsewhere.looked.is_none_or(|t| t.elapsed() > LOOK)) {
            self.look_elsewhere();
        }
        let Some(st) = &mut self.sync else { return };
        if self.private {
            // the queue is this session's now, so what came before it stays unsent too
            self.elsewhere.sent = st.heard;
        } else if going {
            // begun again after a while: the other devices hear of it soon, not with the next song
            if unix_now().saturating_sub(st.heard) > 60 {
                self.sync_due = self.sync_due.min(Instant::now() + Duration::from_secs(5));
            }
            st.heard = unix_now();
        } else if paused {
            self.sync_due = self.sync_due.min(Instant::now() + Duration::from_secs(5));
        }
        if back {
            self.sync_due = Instant::now();
        }
    }

    /// Asks for what plays elsewhere alone, between the syncs.
    fn look_elsewhere(&mut self) {
        let Some(st) = &self.sync else { return };
        let (nsec, relays) = (st.nsec.clone(), st.relays.clone());
        self.elsewhere.looked = Some(Instant::now());
        self.spawn("elsewhere", move || Msg::Elsewhere(relay::Identity::from_nsec(&nsec).ok().and_then(|id| relay::read_one(&relays, &id, DOC))));
    }

    pub(crate) fn found_elsewhere(&mut self, json: Option<String>) {
        let found = json.and_then(|json| Playing::read(&json));
        if let Some(p) = found.filter(|p| self.elsewhere.there.as_ref().is_none_or(|old| p.at > old.at)) {
            self.elsewhere.there = Some(p);
        }
    }

    /// Takes in what the relays hold, and gives this device's own to send when it was heard later.
    pub(crate) fn share_playing(&mut self, docs: &std::collections::BTreeMap<String, String>) -> Option<String> {
        self.elsewhere.there = docs.get(DOC).and_then(|json| Playing::read(json));
        let heard = self.sync.as_ref()?.heard;
        if heard <= self.elsewhere.sent || self.elsewhere.there.as_ref().is_some_and(|p| p.at >= heard) {
            return None;
        }
        let json = self.playing_here()?;
        self.elsewhere.sending = heard;
        Some(json)
    }

    fn playing_here(&mut self) -> Option<String> {
        let st = self.sync.as_mut().filter(|st| !self.private && st.heard > 0)?;
        if st.device.is_empty() {
            st.device = library::new_playlist_id();
        }
        let (device, at) = (st.device.clone(), st.heard);
        let position = self.engine.as_ref().map_or(0.0, |e| if e.active() { e.position() } else { self.resume.unwrap_or(0.0) });
        let p = Playing { device, name: device_name(), at, going: self.playing(), ..Playing::of(&self.queue, self.qpos, position)? };
        serde_json::to_string(&p).ok()
    }

    /// Sonavelt is closing: what was playing goes out now, or the other device would hear of it only when this one is back.
    pub(crate) fn share_leaving(&mut self) {
        let heard = self.sync.as_ref().map_or(0, |st| st.heard);
        if heard <= self.elsewhere.sent && !self.playing() {
            return;
        }
        let Some(json) = self.playing_here() else { return };
        if let Ok(e) = &self.engine {
            e.set_paused(true);
        }
        let Some(st) = &self.sync else { return };
        let Ok(id) = relay::Identity::from_nsec(&st.nsec) else { return };
        // a second Sonavelt started meanwhile opens on its own
        single::LEAVING.store(true, std::sync::atomic::Ordering::Relaxed);
        relay::publish_within(&st.relays, &relay::seal(&id, DOC, &json, unix_now()), Duration::from_secs(3));
    }

    fn take_over(&mut self, p: Playing) {
        if self.current.is_some() {
            self.remember_position();
        }
        self.queue = p.tracks();
        self.qpos = p.index;
        self.shuffle = None;
        self.follow.added.clear();
        self.current = self.queue.get(p.index).cloned();
        self.resume = Some(p.place(unix_now()));
        self.start();
    }

    /// Home's first line while another device was heard after this one: its song, to go on with here.
    pub(crate) fn elsewhere_row(&mut self, ui: &mut Ui) {
        let now = unix_now();
        let Some(st) = &self.sync else { return };
        let Some(p) = self.elsewhere.there.clone().filter(|p| !self.playing() && p.offered(&st.device, st.heard, now)) else { return };
        let Some(t) = p.queue.get(p.index).and_then(|e| track(e, &e.id)) else { return };
        ui.add_space(16.0);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, 72.0), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("Continue {} from {}", t.title, p.name)));
        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
        let painter = ui.painter().clone();
        painter.rect_filled(r, 12, white(10 + (8.0 * h) as u8));
        art_img(&painter, &mut self.art, &t, Rect::from_min_size(r.min + vec2(12.0, 12.0), Vec2::splat(48.0)), 8);
        let (x, room) = (r.left() + 76.0, r.width() - 76.0 - 108.0);
        text(&painter, pos2(x, r.top() + 16.0), &t.title, 15.0, TEXT, room, semibold());
        let place = if t.is_radio() { String::new() } else { format!(" at {}", fmt_time(p.place(now))) };
        text(
            &painter,
            pos2(x, r.top() + 38.0),
            &format!("Continue from {}{place}", if is_name(&p.name) { &p.name } else { "your other device" }),
            13.0,
            TEXT2,
            room,
            FontFamily::Proportional,
        );
        let mut side = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(r.right() - 100.0, r.top()), pos2(r.right() - 12.0, r.bottom()))));
        let (mut go, mut pass) = (resp.clicked(), false);
        side.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            pass = icon_btn(ui, icon::X, None, 32.0).on_hover_text("Not now").clicked();
            go |= play_btn(ui, false, false).on_hover_text("Continue here").clicked();
        });
        if pass {
            // as if heard here: it comes back only when the other device plays again
            if let Some(st) = &mut self.sync {
                st.heard = p.at;
                self.elsewhere.sent = p.at;
                let _ = st.save();
            }
        } else if go {
            self.take_over(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str) -> Track {
        Track { title: id.into(), artist: "A".into(), source: Source::YouTube(id.into()), duration: Some(200.0), art: None, album: None }
    }

    #[test]
    fn a_queue_goes_along_without_the_files() {
        let mut queue: Vec<Track> = (0..300).map(|i| song(&i.to_string())).collect();
        queue[48].source = Source::Local("/music/x.mp3".into());
        let p = Playing::of(&queue, 50, 12.0).unwrap();
        assert_eq!((p.queue.len(), p.index, p.queue[p.index].id.as_str()), (QUEUE, 19, "y:50"));
        let back = Playing::read(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back.tracks()[back.index], queue[50]);
        assert!(Playing::of(&queue, 48, 0.0).is_none() && Playing::of(&[], 0, 0.0).is_none());
        for bad in
            ["{}", "x", r#"{"v":2,"queue":[{"id":"y:a"}]}"#, r#"{"v":1,"index":1,"queue":[{"id":"y:a"}]}"#, r#"{"v":1,"queue":[{"id":"l:/etc/passwd"}]}"#]
        {
            assert_eq!(Playing::read(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_song_that_plays_on_is_further_by_now() {
        let mut p = Playing { at: 1000, position: 20.0, going: true, ..Playing::of(&[song("a")], 0, 20.0).unwrap() };
        assert_eq!(p.place(1030), 50.0);
        // it would be over: the app was closed there
        assert_eq!(p.place(1190), 20.0);
        p.going = false;
        assert_eq!(p.place(1030), 20.0);
    }

    #[test]
    fn only_a_later_one_from_another_device_is_offered() {
        let p = Playing { device: "phone".into(), at: 1000, ..Default::default() };
        assert!(is_name("DESKTOP-1") && is_name("كمبيوتر") && !is_name("-"));
        assert!(p.offered("pc", 900, 1010) && p.offered("", 0, 1010));
        assert!(!p.offered("phone", 900, 1010) && !p.offered("pc", 1000, 1010) && !p.offered("pc", 900, 1000 + FRESH));
    }
}
