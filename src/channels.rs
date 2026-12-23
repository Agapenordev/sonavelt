//! The channels you subscribed to: their new videos, kept between visits, and reading a list of them from another app's
//! file. All functions that ask YouTube block; call them from a worker thread.

use crate::tools;
use crate::youtube::{self, Channel, Clip};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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
        let mut lengths: HashMap<String, f64> = self.known().filter(|c| c.length > 0.0).map(|c| (c.id.clone(), c.length)).collect();
        let times: HashMap<&str, u64> = self.known().map(|c| (c.id.as_str(), c.published)).collect();
        for (id, mut clips) in side_by_side(self.instead(failed), 3, |id| Some((id.clone(), youtube::latest(&id, crate::unix_now()).ok()?))) {
            for c in &mut clips {
                lengths.insert(c.id.clone(), c.length);
                c.published = times.get(c.id.as_str()).copied().unwrap_or(c.published);
            }
            found.push((id, clips));
        }
        let mut new: Vec<&Clip> = found.iter().flat_map(|(_, v)| v).filter(|c| !lengths.contains_key(&c.id)).collect();
        new.sort_by_key(|c| std::cmp::Reverse(c.published));
        let ids: Vec<String> = new.iter().take(SHOWN).map(|c| c.id.clone()).collect();
        for some in ids.chunks(50) {
            lengths.extend(youtube::lengths(some).unwrap_or_default());
        }
        for c in found.iter_mut().flat_map(|(_, v)| v) {
            c.length = lengths.get(&c.id).copied().unwrap_or(0.0);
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

/// The channels in a file from Google Takeout (the zip, or subscriptions.csv out of it), NewPipe, FreeTube or a feed reader.
pub fn import(path: &Path) -> Result<Vec<Channel>, String> {
    let few = |b: Vec<u8>| Some(read(&String::from_utf8_lossy(&b))).filter(|c| !c.is_empty());
    let head = std::fs::metadata(path).map_err(|_| "Couldn't open the file")?;
    let found = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        // Takeout names the file in your language, and puts others beside it
        tools::unzip_find(path, |name| name.ends_with(".csv") || name.ends_with(".json"), few)?
    } else if head.len() > 32 << 20 {
        None
    } else {
        few(std::fs::read(path).map_err(|_| "Couldn't open the file")?)
    };
    found.ok_or_else(|| "No YouTube channels in this file".into())
}

/// The channel id in an address like youtube.com/channel/UC… or a feed's.
fn id_in(s: &str) -> Option<&str> {
    let id = ["channel/", "channel_id="].iter().find_map(|k| s.split_once(k)).map_or(s, |(_, id)| id).get(..24)?;
    youtube::is_channel(id).then_some(id)
}

fn read(text: &str) -> Vec<Channel> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let mut out = vec![];
    if text.starts_with(['{', '[']) {
        // FreeTube writes one object a line
        for v in serde_json::Deserializer::from_str(text).into_iter::<Value>().map_while(Result::ok) {
            from_json(&v, &mut out);
        }
    } else if text.starts_with('<') {
        for outline in text.split("<outline").skip(1) {
            let tag = outline.split('>').next().unwrap_or_default();
            let attr = |name: &str| tag.split_once(&format!(" {name}=\"")).and_then(|(_, v)| v.split('"').next());
            if let Some(id) = attr("xmlUrl").and_then(id_in) {
                out.push((id.to_owned(), youtube::entities(attr("title").or(attr("text")).unwrap_or_default())));
            }
        }
    } else {
        // id, address, name. Takeout's other tables have ids too, but not with their address beside them
        for line in text.lines() {
            let mut parts = line.splitn(3, ',');
            let (Some(id), Some(url), Some(name)) = (parts.next(), parts.next(), parts.next()) else { continue };
            if let Some(id) = id_in(url).filter(|u| *u == id.trim()) {
                let name = name.trim();
                let quoted = name.strip_prefix('"').and_then(|n| n.strip_suffix('"'));
                out.push((id.to_owned(), quoted.map_or(name.to_owned(), |n| n.replace("\"\"", "\""))));
            }
        }
    }
    let mut seen = HashSet::new();
    let channel = |(id, name): (String, String)| Channel { id, name: crate::library::plain_text(&name), ..Default::default() };
    out.into_iter().filter(|(id, _)| seen.insert(id.clone())).map(channel).collect()
}

fn from_json(v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Array(a) => a.iter().for_each(|v| from_json(v, out)),
        Value::Object(o) => {
            let id = ["url", "id", "channelId"].iter().find_map(|k| id_in(o.get(*k)?.as_str()?));
            let name = ["name", "title"].iter().find_map(|k| o.get(*k)?.as_str());
            match (id, name) {
                (Some(id), Some(name)) => out.push((id.to_owned(), name.to_owned())),
                _ => o.values().for_each(|v| from_json(v, out)),
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "UCaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "UCbbbbbbbbbbbbbbbbbbbbbb";

    fn names(text: &str) -> Vec<(String, String)> {
        read(text).into_iter().map(|c| (c.id, c.name)).collect()
    }

    #[test]
    fn channels_are_read_from_every_kind_of_file() {
        let both = vec![(A.to_owned(), "One, \"two\"".to_owned()), (B.to_owned(), "Three & four".to_owned())];
        let csv = format!(
            "Channel Id,Channel Url,Channel Title\n{A},http://www.youtube.com/channel/{A},\"One, \"\"two\"\"\"\n{B},http://www.youtube.com/channel/{B},Three & four\n\n"
        );
        assert_eq!(names(&csv), both);
        let newpipe = format!(
            r#"{{"app_version":"0.27","subscriptions":[{{"service_id":0,"url":"https://www.youtube.com/channel/{A}","name":"One, \"two\""}},
            {{"service_id":1,"url":"https://soundcloud.com/x","name":"No"}},{{"service_id":0,"url":"https://www.youtube.com/channel/{B}","name":"Three & four"}}]}}"#
        );
        assert_eq!(names(&newpipe), both);
        let freetube = format!(
            "{{\"_id\":\"allChannels\",\"subscriptions\":[{{\"id\":\"{A}\",\"name\":\"One, \\\"two\\\"\"}}]}}\n{{\"subscriptions\":[{{\"id\":\"{B}\",\"name\":\"Three & four\"}},{{\"id\":\"{A}\",\"name\":\"again\"}}]}}"
        );
        assert_eq!(names(&freetube), both);
        let opml = format!(
            r#"<opml><outline text="x"><outline text="One, &quot;two&quot;" type="rss" xmlUrl="https://www.youtube.com/feeds/videos.xml?channel_id={A}"/>
            <outline title="Three &amp; four" xmlUrl="https://www.youtube.com/feeds/videos.xml?channel_id={B}"/></outline></opml>"#
        );
        assert_eq!(names(&opml), both);
    }

    #[test]
    fn other_tables_of_an_export_are_no_channels() {
        assert!(read(&format!("Comment ID,Channel ID,Text\nx,{A},hello\n{A},2024-01-01,hello")).is_empty());
        assert!(read("").is_empty() && read("{\"a\":1}").is_empty());
    }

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
