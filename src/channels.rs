//! The channels you subscribed to: their new videos, kept between visits.
//! All functions that ask YouTube block; call them from a worker thread.

use crate::youtube::{self, Channel, Clip};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Seconds before a channel is asked again.
const FRESH: u64 = 15 * 60;
/// Videos on the Subscriptions page.
const SHOWN: usize = 300;

/// What a channel put out lately, and when it was asked.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Uploads {
    asked: u64,
    clips: Vec<Clip>,
    /// Its videos up to this time are no news to you
    seen: u64,
}

/// The new videos of every channel, by its id.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct News(HashMap<String, Uploads>);

fn file() -> PathBuf {
    dirs::cache_dir().unwrap_or_default().join("sonavelt").join("new-videos.json")
}

impl News {
    pub fn load() -> Self {
        std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = file();
        let _ = path.parent().map(std::fs::create_dir_all);
        if let Ok(json) = serde_json::to_vec(self) {
            let _ = std::fs::write(path, json);
        }
    }

    /// The channels to ask again at `now`.
    pub fn due(&self, channels: &[Channel], now: u64) -> Vec<Channel> {
        channels.iter().filter(|c| self.0.get(&c.id).is_none_or(|u| now.saturating_sub(u.asked) >= FRESH)).cloned().collect()
    }

    /// Whether every one of them was asked at some time.
    pub fn complete(&self, channels: &[Channel]) -> bool {
        channels.iter().all(|c| self.0.contains_key(&c.id))
    }

    pub fn add(&mut self, found: Vec<(String, Vec<Clip>)>, now: u64) {
        for (id, clips) in found {
            let first = !self.0.contains_key(&id);
            let u = self.0.entry(id).or_default();
            (u.asked, u.clips) = (now, clips);
            if first {
                u.seen = now;
            }
        }
    }

    /// The newest videos of these channels.
    pub fn list(&self, channels: &[Channel]) -> Vec<Clip> {
        let own =
            |c: &Channel| self.0.get(&c.id).into_iter().flat_map(|u| &u.clips).map(|v| Clip { avatar: c.avatar.clone(), ..v.clone() }).collect::<Vec<_>>();
        let mut all: Vec<Clip> = channels.iter().flat_map(own).collect();
        all.sort_by_key(|c| std::cmp::Reverse(c.published));
        all.truncate(SHOWN);
        all
    }

    /// Whether a channel has a video you haven't come across on its page.
    pub fn unseen(&self, id: &str) -> bool {
        self.0.get(id).is_some_and(|u| u.clips.iter().any(|c| c.published > u.seen))
    }

    /// Its page was opened. True when that changed something.
    pub fn saw(&mut self, id: &str, now: u64) -> bool {
        let unseen = self.unseen(id);
        if let Some(u) = self.0.get_mut(id).filter(|_| unseen) {
            u.seen = now;
        }
        unseen
    }

    fn known(&self) -> impl Iterator<Item = &Clip> {
        self.0.values().flat_map(|u| &u.clips)
    }

    /// Whose own page to read when their feeds failed: a few at a time, those waiting longest first.
    fn instead(&self, mut failed: Vec<String>) -> Vec<String> {
        failed.sort_by_key(|id| self.0.get(id).map_or(0, |u| u.asked));
        failed.truncate(12);
        failed
    }

    /// Ask these channels for their new videos, a few at a time. One that doesn't answer is left out.
    pub fn ask(&self, channels: Vec<Channel>) -> Vec<(String, Vec<Clip>)> {
        let (mut found, mut failed) = (vec![], vec![]);
        for (id, clips) in side_by_side(channels, 6, |c| Some((c.id.clone(), youtube::newest(&c.id)))) {
            match clips {
                Ok(clips) => found.push((id, clips)),
                Err(_) => failed.push(id),
            }
        }
        // the feeds don't say how long a video is
        let mut lengths: HashMap<String, (f64, bool)> = self.known().filter(|c| c.length > 0.0).map(|c| (c.id.clone(), (c.length, false))).collect();
        let times: HashMap<&str, u64> = self.known().map(|c| (c.id.as_str(), c.published)).collect();
        for (id, mut clips) in side_by_side(self.instead(failed), 3, |id| Some((id.clone(), youtube::latest(&id, crate::unix_now()).ok()?))) {
            for c in &mut clips {
                lengths.insert(c.id.clone(), (c.length, c.live));
                c.published = times.get(c.id.as_str()).copied().unwrap_or(c.published);
            }
            found.push((id, clips));
        }
        let mut new: Vec<&Clip> = found.iter().flat_map(|(_, v)| v).filter(|c| !lengths.contains_key(&c.id)).collect();
        new.sort_by_key(|c| std::cmp::Reverse(c.published));
        let ids: Vec<String> = new.iter().take(SHOWN).map(|c| c.id.clone()).collect();
        for some in ids.chunks(50) {
            lengths.extend(youtube::named(some).unwrap_or_default().into_iter().map(|c| (c.id, (c.length, c.live))));
        }
        for c in found.iter_mut().flat_map(|(_, v)| v) {
            (c.length, c.live) = lengths.get(&c.id).copied().unwrap_or_default();
        }
        found
    }
}

/// The name and picture of channels that came without: an imported list holds only names.
pub fn details(channels: Vec<Channel>) -> Vec<Channel> {
    side_by_side(channels, 3, |c| youtube::channel(&c.id).ok().map(|p| p.channel))
}

/// `f` of each, on a few threads. The order is lost.
fn side_by_side<T: Send, R: Send>(all: Vec<T>, threads: usize, f: impl Fn(T) -> Option<R> + Sync) -> Vec<R> {
    let (left, out) = (Mutex::new(all), Mutex::new(vec![]));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let Some(next) = left.lock().unwrap().pop() else { return };
                    if let Some(r) = f(next) {
                        out.lock().unwrap().push(r);
                    }
                }
            });
        }
    });
    out.into_inner().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn new_videos_come_newest_first_and_mark_their_channel() {
        let c = |id: &str| Channel { id: id.into(), ..Default::default() };
        let v = |id: &str, published| Clip { id: id.into(), published, ..Default::default() };
        let (all, mut n) = ([c(A), c(B)], News::default());
        assert_eq!(n.due(&all, 1000).len(), 2);
        n.add(vec![(A.into(), vec![v("1", 10), v("2", 5)]), (B.into(), vec![v("3", 7)])], 1000);
        assert_eq!(n.list(&all).iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["1", "3", "2"]);
        assert!(n.due(&all, 1000 + FRESH - 1).is_empty() && n.complete(&all) && !n.unseen(A), "what was there when you came is no news");
        n.add(vec![(A.into(), vec![v("4", 2000)])], 2100);
        assert!(n.unseen(A) && !n.unseen(B) && n.saw(A, 2200) && !n.unseen(A));
        assert_eq!(n.list(&all[1..]).len(), 1, "a channel you left takes its videos along");
    }

    #[test]
    fn a_few_pages_stand_in_for_feeds_that_are_down() {
        let mut n = News::default();
        n.add(vec![("old".into(), vec![])], 5);
        n.add(vec![("late".into(), vec![])], 9);
        assert_eq!(n.instead(vec!["late".into(), "old".into(), "new".into()]), ["new", "old", "late"]);
        assert_eq!(n.instead((0..40).map(|i| i.to_string()).collect()).len(), 12);
    }

    // Network: cargo test -- --ignored channels_live --nocapture
    #[test]
    #[ignore]
    fn channels_live() {
        let c = Channel { id: "UCMOqf8ab-42UUQIdVoKwjlQ".into(), ..Default::default() };
        let found = News::default().ask(vec![c.clone()]);
        assert!(found[0].1.len() == 15 && found[0].1.iter().all(|c| c.length > 0.0), "{found:?}");
        assert_eq!(details(vec![c])[0].name, "Practical Engineering");
    }
}
