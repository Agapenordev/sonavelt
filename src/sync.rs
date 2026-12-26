//! Sync documents: the library as sets with timestamps, the diff against the last synced snapshot, and the merge.

use crate::library::{Library, Profile, RECENT, Source, Track, VideoList, WATCHED, new_playlist_id};
use crate::youtube::{Channel, Clip};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Gone {
    pub id: String,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Set<E> {
    pub items: Vec<E>,
    pub gone: Vec<Gone>,
}

impl<E> Default for Set<E> {
    fn default() -> Self {
        Self { items: Vec::new(), gone: Vec::new() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackEntry {
    pub id: String,
    pub at: u64,
    pub title: String,
    pub artist: String,
    pub duration: Option<f64>,
    pub album: Option<String>,
    pub art: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlainEntry {
    pub id: String,
    pub at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListEntry {
    pub id: String,
    pub at: u64,
    pub name: String,
    pub pinned: bool,
    pub cover: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FeedbackDoc {
    pub unliked: Set<TrackEntry>,
    pub hidden: Set<PlainEntry>,
    pub artists: Set<PlainEntry>,
    pub genres: Set<PlainEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListDoc<E = TrackEntry> {
    pub order_at: u64,
    pub order: Vec<String>,
    pub set: Set<E>,
}

type Lists<E> = BTreeMap<String, ListDoc<E>>;

/// One value and when it was set; `at` is 0 until it first syncs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stamped {
    pub value: String,
    pub at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileDoc {
    pub name: Stamped,
    pub picture: Stamped,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChannelEntry {
    pub id: String,
    pub at: u64,
    pub name: String,
    pub avatar: Option<String>,
}

/// A video. Its views and age are left out: they are of the day it was seen.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipEntry {
    pub id: String,
    pub at: u64,
    pub title: String,
    pub channel: String,
    pub channel_id: String,
    pub avatar: Option<String>,
    /// Whole seconds, like `stopped`
    pub length: u64,
    /// Where you stopped watching; only the history has it, and the next two
    pub stopped: u64,
    /// When you watched it: an import knows, where `at` is when it came in. 0 when it's `at`
    #[serde(skip_serializing_if = "crate::youtube::is_zero")]
    pub seen: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub short: bool,
}

/// What you chose on YouTube's side, but for the channels
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideosDoc {
    pub later: Set<ClipEntry>,
    pub liked: Set<ClipEntry>,
    pub disliked: Set<PlainEntry>,
    pub hidden: Set<PlainEntry>,
    pub hidden_channels: Set<PlainEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Docs {
    pub favorites: Set<TrackEntry>,
    pub feedback: FeedbackDoc,
    pub index: Set<ListEntry>,
    /// `playlist:<id>` documents by playlist id
    pub lists: Lists<TrackEntry>,
    pub profile: ProfileDoc,
    /// Recently played; `at` is when a song last started
    pub recent: Set<TrackEntry>,
    pub channels: Set<ChannelEntry>,
    pub videos: VideosDoc,
    /// Videos you watched; `at` is when one was last started or went on
    pub watched: Set<ClipEntry>,
    /// Playlists of videos, and `video-playlist:<id>` documents
    pub video_index: Set<ListEntry>,
    pub video_lists: Lists<ClipEntry>,
}

#[derive(Debug, PartialEq)]
pub enum DocError {
    /// Written by a newer Sonavelt (`v` above 1): left alone
    Unsupported,
    Malformed,
}

impl Docs {
    /// One document as it goes on the wire, without tombstones older than 90 days at `now`; `None` for an unknown name.
    pub fn doc_json(&self, name: &str, now: u64) -> Option<String> {
        match name {
            "favorites" => wire(InSet { set: pruned(&self.favorites, now) }),
            "feedback" => {
                let f = &self.feedback;
                let (unliked, hidden, artists, genres) = (pruned(&f.unliked, now), pruned(&f.hidden, now), pruned(&f.artists, now), pruned(&f.genres, now));
                wire(FeedbackDoc { unliked, hidden, artists, genres })
            }
            "playlists" => wire(InSet { set: pruned(&self.index, now) }),
            "profile" => wire(self.profile.clone()),
            "recent" => wire(InSet { set: sorted(self.recent.clone()) }),
            "channels" => wire(InSet { set: pruned(&self.channels, now) }),
            "videos" => {
                let v = &self.videos;
                let (later, liked, disliked) = (pruned(&v.later, now), pruned(&v.liked, now), pruned(&v.disliked, now));
                wire(VideosDoc { later, liked, disliked, hidden: pruned(&v.hidden, now), hidden_channels: pruned(&v.hidden_channels, now) })
            }
            "watched" => wire(InSet { set: sorted(self.watched.clone()) }),
            "video-playlists" => wire(InSet { set: pruned(&self.video_index, now) }),
            _ => match name.split_once(':')? {
                ("playlist", id) => list_wire(&self.lists, id, now),
                ("video-playlist", id) => list_wire(&self.video_lists, id, now),
                _ => None,
            },
        }
    }

    /// Puts one document read from the relays in place of what `self` has for it.
    pub fn put_doc(&mut self, name: &str, json: &str) -> Result<(), DocError> {
        fn parse<T: serde::de::DeserializeOwned>(doc: serde_json::Value) -> Result<T, DocError> {
            serde_json::from_value(doc).map_err(|_| DocError::Malformed)
        }
        let doc: serde_json::Value = serde_json::from_str(json).map_err(|_| DocError::Malformed)?;
        match doc.get("v").and_then(serde_json::Value::as_u64) {
            Some(v) if v > VERSION => return Err(DocError::Unsupported),
            Some(_) => {}
            None => return Err(DocError::Malformed),
        }
        match name {
            "favorites" => self.favorites = parse::<InSet<_>>(doc)?.set,
            "feedback" => self.feedback = parse(doc)?,
            "playlists" => self.index = parse::<InSet<_>>(doc)?.set,
            "profile" => self.profile = parse(doc)?,
            "recent" => self.recent = parse::<InSet<_>>(doc)?.set,
            "channels" => self.channels = parse::<InSet<_>>(doc)?.set,
            "videos" => self.videos = parse(doc)?,
            "watched" => self.watched = parse::<InSet<_>>(doc)?.set,
            "video-playlists" => self.video_index = parse::<InSet<_>>(doc)?.set,
            _ => match name.split_once(':').filter(|(_, id)| !id.is_empty()) {
                Some(("playlist", id)) => drop(self.lists.insert(id.to_owned(), parse(doc)?)),
                Some(("video-playlist", id)) => drop(self.video_lists.insert(id.to_owned(), parse(doc)?)),
                _ => return Err(DocError::Malformed),
            },
        }
        Ok(())
    }
}

/// The format version this build writes; a doc with a higher one is left alone.
const VERSION: u64 = 1;
/// Tombstones only need to outlive the longest a device stays offline.
const KEEP_GONE: u64 = 90 * 86400;

#[derive(Serialize)]
struct Wire<T> {
    v: u64,
    #[serde(flatten)]
    doc: T,
}

#[derive(Serialize, Deserialize)]
struct InSet<S> {
    set: S,
}

fn wire<T: Serialize>(doc: T) -> Option<String> {
    serde_json::to_string(&Wire { v: VERSION, doc }).ok()
}

fn list_wire<E: Entry + Serialize>(lists: &Lists<E>, id: &str, now: u64) -> Option<String> {
    let l = lists.get(id)?;
    wire(ListDoc { order_at: l.order_at, order: l.order.clone(), set: pruned(&l.set, now) })
}

trait Entry: Clone {
    fn id(&self) -> &str;
    fn at(&self) -> u64;
    fn set_at(&mut self, at: u64);
    /// Between two adds of one id in the same second, whether this one supplies the fields: the same answer on every device.
    fn wins_tie(&self, other: &Self) -> bool;
}

impl Entry for TrackEntry {
    fn id(&self) -> &str {
        &self.id
    }
    fn at(&self) -> u64 {
        self.at
    }
    fn set_at(&mut self, at: u64) {
        self.at = at;
    }
    fn wins_tie(&self, o: &Self) -> bool {
        let seconds = match (self.duration, o.duration) {
            // adding 0.0 turns -0.0 into 0.0, which total_cmp would otherwise order apart
            (Some(a), Some(b)) => (a + 0.0).total_cmp(&(b + 0.0)),
            (a, b) => a.is_some().cmp(&b.is_some()),
        };
        (&self.title, &self.artist, &self.album, &self.art).cmp(&(&o.title, &o.artist, &o.album, &o.art)).then(seconds).is_gt()
    }
}

impl Entry for PlainEntry {
    fn id(&self) -> &str {
        &self.id
    }
    fn at(&self) -> u64 {
        self.at
    }
    fn set_at(&mut self, at: u64) {
        self.at = at;
    }
    fn wins_tie(&self, _: &Self) -> bool {
        false
    }
}

impl Entry for ListEntry {
    fn id(&self) -> &str {
        &self.id
    }
    fn at(&self) -> u64 {
        self.at
    }
    fn set_at(&mut self, at: u64) {
        self.at = at;
    }
    fn wins_tie(&self, o: &Self) -> bool {
        (&self.name, self.pinned, &self.cover) > (&o.name, o.pinned, &o.cover)
    }
}

impl Entry for ChannelEntry {
    fn id(&self) -> &str {
        &self.id
    }
    fn at(&self) -> u64 {
        self.at
    }
    fn set_at(&mut self, at: u64) {
        self.at = at;
    }
    fn wins_tie(&self, o: &Self) -> bool {
        (&self.name, &self.avatar) > (&o.name, &o.avatar)
    }
}

impl Entry for ClipEntry {
    fn id(&self) -> &str {
        &self.id
    }
    fn at(&self) -> u64 {
        self.at
    }
    fn set_at(&mut self, at: u64) {
        self.at = at;
    }
    fn wins_tie(&self, o: &Self) -> bool {
        let of = |e: &Self| (e.stopped, e.length, e.title.clone(), e.channel.clone(), e.channel_id.clone(), e.avatar.clone(), e.seen, e.short);
        of(self) > of(o)
    }
}

fn sorted<E: Entry>(mut s: Set<E>) -> Set<E> {
    s.items.sort_by(|a, b| a.id().cmp(b.id()));
    s.gone.sort_by(|a, b| a.id.cmp(&b.id));
    s
}

fn pruned<E: Entry>(s: &Set<E>, now: u64) -> Set<E> {
    let mut s = sorted(s.clone());
    s.gone.retain(|g| g.at.saturating_add(KEEP_GONE) >= now);
    s
}

/// A time after `t` for something this device saw at `t`, so its own change wins even when its clock is behind.
fn after(now: u64, t: u64) -> u64 {
    now.max(t.saturating_add(1))
}

fn is_local(key: &str) -> bool {
    key.starts_with("l:")
}

pub fn entry_of(t: &Track, id: String) -> TrackEntry {
    TrackEntry { id, at: 0, title: t.title.clone(), artist: t.artist.clone(), duration: t.duration, album: t.album.clone(), art: t.art.clone() }
}

pub fn track(e: &TrackEntry, key: &str) -> Option<Track> {
    let source = match key.strip_prefix("y:") {
        Some(id) => Source::YouTube(id.to_owned()),
        None => Source::Radio(key.strip_prefix("r:")?.to_owned()),
    };
    Some(Track { title: e.title.clone(), artist: e.artist.clone(), source, duration: e.duration, art: e.art.clone(), album: e.album.clone() })
}

/// A playlist entry's track key: its id without the ` #n` of a repeat.
fn base(id: &str) -> &str {
    match id.rsplit_once(" #") {
        Some((key, n)) if n.parse::<u32>().is_ok_and(|n| n >= 2) => key,
        _ => id,
    }
}

fn track_set(tracks: &[Track]) -> Set<TrackEntry> {
    let mut seen = HashSet::new();
    let items = tracks.iter().map(|t| (t, t.key())).filter(|(_, k)| !is_local(k) && seen.insert(k.clone())).map(|(t, k)| entry_of(t, k)).collect();
    Set { items, gone: Vec::new() }
}

fn plain_set<'a>(ids: impl IntoIterator<Item = &'a String>) -> Set<PlainEntry> {
    let mut seen = HashSet::new();
    let items = ids.into_iter().filter(|id| seen.insert(*id)).map(|id| PlainEntry { id: id.clone(), at: 0 }).collect();
    Set { items, gone: Vec::new() }
}

fn clip_set(clips: &[Clip], places: bool) -> Set<ClipEntry> {
    let mut seen = HashSet::new();
    let entry = |c: &Clip| ClipEntry {
        id: c.id.clone(),
        at: 0,
        title: c.title.clone(),
        channel: c.channel.clone(),
        channel_id: c.channel_id.clone(),
        avatar: c.avatar.clone(),
        length: c.length.round() as u64,
        stopped: if places { c.stopped.round() as u64 } else { 0 },
        seen: if places { c.seen } else { 0 },
        short: places && c.short,
    };
    Set { items: clips.iter().filter(|c| seen.insert(&c.id)).map(entry).collect(), gone: Vec::new() }
}

fn clip(e: &ClipEntry) -> Clip {
    Clip {
        id: e.id.clone(),
        title: e.title.clone(),
        channel: e.channel.clone(),
        channel_id: e.channel_id.clone(),
        avatar: e.avatar.clone(),
        length: e.length as f64,
        stopped: e.stopped as f64,
        seen: e.seen,
        short: e.short,
        ..Default::default()
    }
}

fn channel_set(channels: &[Channel]) -> Set<ChannelEntry> {
    let mut seen = HashSet::new();
    let entry = |c: &Channel| ChannelEntry { id: c.id.clone(), at: 0, name: c.name.clone(), avatar: c.avatar.clone() };
    Set { items: channels.iter().filter(|c| seen.insert(&c.id)).map(entry).collect(), gone: Vec::new() }
}

/// The library as documents, with no times decided yet. Desktop shows every synced field, so `snapshot`
/// only gives back playlist ids the library lost.
pub fn view(lib: &mut Library, snapshot: &Docs) -> Docs {
    let mut used = HashSet::new();
    let mut ids = BTreeMap::new();
    for name in lib.playlists.keys() {
        let old = lib.playlist_ids.get(name).filter(|id| !used.contains(*id)).cloned();
        // an older Sonavelt saving the library drops `playlist_ids`; the snapshot still knows them
        let known = || {
            let free = |id: &String| !used.contains(id) && !lib.playlist_ids.values().any(|i| i == id);
            snapshot.index.items.iter().find(|e| e.name == *name && free(&e.id)).map(|e| e.id.clone())
        };
        let id = old.or_else(known).unwrap_or_else(new_playlist_id);
        used.insert(id.clone());
        ids.insert(name.clone(), id);
    }
    lib.playlist_ids = ids;

    let fb = &lib.feedback;
    let feedback = FeedbackDoc {
        unliked: track_set(&fb.unliked),
        hidden: plain_set(fb.hidden.iter().filter(|k| !is_local(k))),
        artists: plain_set(&fb.hidden_artists),
        genres: plain_set(&fb.hidden_genres),
    };
    let unstamped = |value: &String| Stamped { value: value.clone(), at: 0 };
    let profile = ProfileDoc { name: unstamped(&lib.profile.name), picture: unstamped(&lib.profile.picture) };
    let videos = VideosDoc {
        later: clip_set(&lib.watch_later, false),
        liked: clip_set(&lib.liked, false),
        disliked: plain_set(&lib.disliked),
        hidden: plain_set(&fb.hidden_videos),
        hidden_channels: plain_set(&fb.hidden_channels),
    };
    let mut docs = Docs {
        favorites: track_set(&lib.favorites),
        feedback,
        profile,
        recent: track_set(&lib.recent),
        channels: channel_set(&lib.channels),
        videos,
        watched: clip_set(&lib.watched, true),
        ..Default::default()
    };
    for (name, tracks) in &lib.playlists {
        let pid = lib.playlist_ids[name].clone();
        docs.index.items.push(ListEntry {
            id: pid.clone(),
            at: 0,
            name: name.clone(),
            pinned: lib.pinned.contains(name),
            cover: lib.covers.get(name).cloned(),
        });
        let mut repeats: HashMap<String, usize> = HashMap::new();
        let mut list = ListDoc::default();
        for (t, key) in tracks.iter().map(|t| (t, t.key())).filter(|(_, k)| !is_local(k)) {
            let n = repeats.entry(key.clone()).or_default();
            *n += 1;
            let id = if *n == 1 { key } else { format!("{key} #{n}") };
            list.order.push(id.clone());
            list.set.items.push(entry_of(t, id));
        }
        docs.lists.insert(pid, list);
    }
    for l in &lib.video_lists {
        docs.video_index.items.push(ListEntry { id: l.id.clone(), name: l.name.clone(), ..Default::default() });
        let set = clip_set(&l.clips, false);
        docs.video_lists.insert(l.id.clone(), ListDoc { order_at: 0, order: set.items.iter().map(|e| e.id.clone()).collect(), set });
    }
    docs
}

fn diff_set<E: Entry>(view: &Set<E>, snap: &Set<E>, now: u64, changed: impl Fn(&E, &E) -> bool, eff: impl Fn(&E) -> u64) -> Set<E> {
    let old: HashMap<&str, &E> = snap.items.iter().map(|e| (e.id(), e)).collect();
    let was_gone: HashMap<&str, u64> = snap.gone.iter().map(|g| (g.id.as_str(), g.at)).collect();
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for e in view.items.iter().filter(|e| seen.insert(e.id())) {
        let at = match old.get(e.id()) {
            Some(s) if changed(e, s) => after(now, s.at()),
            Some(s) => s.at(),
            None => now.max(was_gone.get(e.id()).copied().unwrap_or(0)),
        };
        let mut e = e.clone();
        e.set_at(at);
        items.push(e);
    }
    let mut gone: Vec<Gone> = snap.items.iter().filter(|s| !seen.contains(s.id())).map(|s| Gone { id: s.id().to_owned(), at: after(now, eff(s)) }).collect();
    let kept = |g: &&Gone| !seen.contains(g.id.as_str()) && !old.contains_key(g.id.as_str()) && g.at.saturating_add(KEEP_GONE) >= now;
    gone.extend(snap.gone.iter().filter(kept).cloned());
    sorted(Set { items, gone })
}

fn newest_add<E: Entry>(l: &ListDoc<E>) -> u64 {
    l.set.items.iter().map(Entry::at).max().unwrap_or(0)
}

/// When a playlist was last added to: songs added after it was deleted bring it back.
fn effective<E: Entry>(e: &ListEntry, lists: &Lists<E>) -> u64 {
    e.at.max(lists.get(&e.id).map_or(0, newest_add))
}

fn stamp(view: &Stamped, snap: &Stamped, now: u64) -> Stamped {
    if view.value == snap.value { snap.clone() } else { Stamped { value: view.value.clone(), at: after(now, snap.at) } }
}

fn latest(a: &Stamped, b: &Stamped) -> Stamped {
    if (a.at, &a.value) >= (b.at, &b.value) { a.clone() } else { b.clone() }
}

/// The newest first, in time and then by id.
fn newest_first(a: (u64, &str), b: (u64, &str)) -> std::cmp::Ordering {
    b.0.cmp(&a.0).then(a.1.cmp(b.1))
}

/// The newest plays and the newest removals, as many as the history keeps.
fn capped<E: Entry>(mut s: Set<E>, most: usize) -> Set<E> {
    s.items.sort_by(|a, b| newest_first((a.at(), a.id()), (b.at(), b.id())));
    s.items.truncate(most);
    s.gone.sort_by(|a, b| newest_first((a.at, &a.id), (b.at, &b.id)));
    s.gone.truncate(most);
    sorted(s)
}

/// The history with times. It is a list, newest first, without times of its own: a song above one played later than
/// it was itself was played again, and so was one that `went_on`. A removal takes back only the plays seen here, so a
/// later one elsewhere stays.
fn diff_recent<E: Entry>(view: &Set<E>, snap: &Set<E>, now: u64, most: usize, went_on: impl Fn(&E, &E) -> bool) -> Set<E> {
    let old: HashMap<&str, &E> = snap.items.iter().map(|e| (e.id(), e)).collect();
    let was_gone: HashMap<&str, u64> = snap.gone.iter().map(|g| (g.id.as_str(), g.at)).collect();
    // from before history synced: when is unknown, so by rank, under every play since and between another device's
    let first = old.is_empty() && was_gone.is_empty();
    let mut last = 0;
    let mut items = Vec::new();
    for (i, e) in view.items.iter().enumerate().rev() {
        let at = match old.get(e.id()) {
            _ if first => most.saturating_sub(i).max(1) as u64,
            Some(s) if s.at() >= last && !went_on(e, s) => s.at(),
            s => now.saturating_sub(i as u64).max(last.max(s.map_or(0, |s| s.at())).saturating_add(1)).max(was_gone.get(e.id()).copied().unwrap_or(0)),
        };
        last = last.max(at);
        let mut e = e.clone();
        e.set_at(at);
        items.push(e);
    }
    let here: HashSet<&str> = view.items.iter().map(|e| e.id()).collect();
    let removed = snap.items.iter().map(|e| Gone { id: e.id().to_owned(), at: e.at().saturating_add(1) });
    let gone = removed.chain(snap.gone.iter().filter(|g| !old.contains_key(g.id.as_str())).cloned()).filter(|g| !here.contains(g.id.as_str())).collect();
    capped(Set { items, gone }, most)
}

fn same<E>(_: &E, _: &E) -> bool {
    false
}

/// Playlists and what's in them, with times.
fn diff_lists<E: Entry + Default>(view: (&Set<ListEntry>, &Lists<E>), snapshot: (&Set<ListEntry>, &Lists<E>), now: u64) -> (Set<ListEntry>, Lists<E>) {
    let index = diff_set(view.0, snapshot.0, now, |v, s| v.name != s.name || v.pinned != s.pinned || v.cover != s.cover, |e| effective(e, snapshot.1));
    let empty = ListDoc::default();
    let mut lists = BTreeMap::new();
    for (pid, v) in view.1 {
        // an empty playlist whose doc never arrived must not publish an empty doc over the real one
        if v.order.is_empty() && v.set.items.is_empty() && !snapshot.1.contains_key(pid) {
            continue;
        }
        let old = snapshot.1.get(pid).unwrap_or(&empty);
        let order_at = if v.order == old.order { old.order_at } else { after(now, old.order_at) };
        lists.insert(pid.clone(), ListDoc { order_at, order: v.order.clone(), set: diff_set(&v.set, &old.set, now, same, Entry::at) });
    }
    // a deleted or folded playlist keeps its songs as they were while the index remembers it
    let known: HashSet<&str> = index.items.iter().map(|e| e.id.as_str()).chain(index.gone.iter().map(|g| g.id.as_str())).collect();
    for (pid, old) in snapshot.1.iter().filter(|(pid, _)| !view.1.contains_key(*pid) && known.contains(pid.as_str())) {
        lists.insert(pid.clone(), ListDoc { order_at: old.order_at, order: old.order.clone(), set: pruned(&old.set, now) });
    }
    (index, lists)
}

/// The view with times: unchanged ids keep the snapshot's, new ones get `now`, missing ones are tombstoned at `now`.
pub fn diff(view: &Docs, snapshot: &Docs, now: u64) -> Docs {
    let (index, lists) = diff_lists((&view.index, &view.lists), (&snapshot.index, &snapshot.lists), now);
    let (video_index, video_lists) = diff_lists((&view.video_index, &view.video_lists), (&snapshot.video_index, &snapshot.video_lists), now);
    let (v, s) = (&view.feedback, &snapshot.feedback);
    Docs {
        favorites: diff_set(&view.favorites, &snapshot.favorites, now, same, Entry::at),
        feedback: FeedbackDoc {
            unliked: diff_set(&v.unliked, &s.unliked, now, same, Entry::at),
            hidden: diff_set(&v.hidden, &s.hidden, now, same, Entry::at),
            artists: diff_set(&v.artists, &s.artists, now, same, Entry::at),
            genres: diff_set(&v.genres, &s.genres, now, same, Entry::at),
        },
        index,
        lists,
        profile: ProfileDoc {
            name: stamp(&view.profile.name, &snapshot.profile.name, now),
            picture: stamp(&view.profile.picture, &snapshot.profile.picture, now),
        },
        recent: diff_recent(&view.recent, &snapshot.recent, now, RECENT, same),
        channels: diff_set(&view.channels, &snapshot.channels, now, same, Entry::at),
        videos: {
            let (v, s) = (&view.videos, &snapshot.videos);
            VideosDoc {
                later: diff_set(&v.later, &s.later, now, same, Entry::at),
                liked: diff_set(&v.liked, &s.liked, now, same, Entry::at),
                disliked: diff_set(&v.disliked, &s.disliked, now, same, Entry::at),
                hidden: diff_set(&v.hidden, &s.hidden, now, same, Entry::at),
                hidden_channels: diff_set(&v.hidden_channels, &s.hidden_channels, now, same, Entry::at),
            }
        },
        watched: diff_recent(&view.watched, &snapshot.watched, now, WATCHED, |v, s| v.stopped != s.stopped || v.seen != s.seen),
        video_index,
        video_lists,
    }
}

fn newer<E: Entry>(e: &E, than: &E) -> bool {
    e.at() > than.at() || e.at() == than.at() && e.wins_tie(than)
}

/// Per id the latest add and the latest removal; the id is present when its add (as `eff` counts it) is not older.
fn merge_set<E: Entry>(a: &Set<E>, b: &Set<E>, eff: impl Fn(&E) -> u64) -> Set<E> {
    let mut adds: BTreeMap<&str, &E> = BTreeMap::new();
    for e in a.items.iter().chain(&b.items) {
        let best = adds.entry(e.id()).or_insert(e);
        if newer(e, *best) {
            *best = e;
        }
    }
    let mut gone: BTreeMap<&str, u64> = BTreeMap::new();
    for g in a.gone.iter().chain(&b.gone) {
        let at = gone.entry(&g.id).or_default();
        *at = (*at).max(g.at);
    }
    let items = adds.values().filter(|e| gone.get(e.id()).is_none_or(|&at| eff(e) >= at)).map(|e| (*e).clone()).collect();
    let gone = gone.iter().filter(|(id, at)| adds.get(*id).is_none_or(|e| eff(e) < **at)).map(|(id, at)| Gone { id: (*id).to_owned(), at: *at }).collect();
    Set { items, gone }
}

/// The order of the side that changed it last, then what only the other side has, in its order.
fn merge_list<E: Entry>(a: &ListDoc<E>, b: &ListDoc<E>) -> ListDoc<E> {
    let set = merge_set(&a.set, &b.set, Entry::at);
    let (first, second) = if (a.order_at, &a.order) >= (b.order_at, &b.order) { (a, b) } else { (b, a) };
    let present: HashSet<&str> = set.items.iter().map(Entry::id).collect();
    let mut placed = HashSet::new();
    let mut order: Vec<String> =
        first.order.iter().chain(&second.order).filter(|id| present.contains(id.as_str()) && placed.insert(id.as_str())).cloned().collect();
    // entries no order mentions (a doc from a faulty writer) go last
    order.extend(set.items.iter().map(Entry::id).filter(|id| !placed.contains(id)).map(str::to_owned));
    ListDoc { order_at: a.order_at.max(b.order_at), order, set }
}

/// Live playlists with one name become the one with the smallest id: the others hand over their songs and end.
fn fold<E: Entry + Default>(index: &mut Set<ListEntry>, lists: &mut Lists<E>) {
    let mut winners: HashMap<&str, &str> = HashMap::new();
    let mut losers: Vec<(ListEntry, String)> = Vec::new();
    for e in &index.items {
        match winners.get(e.name.as_str()) {
            Some(w) => losers.push((e.clone(), (*w).to_owned())),
            None => {
                winners.insert(&e.name, &e.id);
            }
        }
    }
    for (loser, winner) in &losers {
        // past its newest song too, so those songs don't bring it back on the next merge
        let at = effective(loser, lists) + 1;
        if let Some(from) = lists.get(&loser.id).cloned() {
            let into = lists.entry(winner.clone()).or_default();
            *into = merge_list(into, &from);
        }
        index.gone.push(Gone { id: loser.id.clone(), at });
    }
    index.items.retain(|e| !losers.iter().any(|(l, _)| l.id == e.id));
    index.gone.sort_by(|a, b| a.id.cmp(&b.id));
}

fn merge_lists<E: Entry + Default>(a: (&Set<ListEntry>, &Lists<E>), b: (&Set<ListEntry>, &Lists<E>)) -> (Set<ListEntry>, Lists<E>) {
    let empty = ListDoc::default();
    let pids: BTreeSet<&String> = a.1.keys().chain(b.1.keys()).collect();
    let mut lists: Lists<E> = pids.into_iter().map(|pid| (pid.clone(), merge_list(a.1.get(pid).unwrap_or(&empty), b.1.get(pid).unwrap_or(&empty)))).collect();
    let mut index = merge_set(a.0, b.0, |e| effective(e, &lists));
    fold(&mut index, &mut lists);
    (index, lists)
}

/// Both sides' changes together; the same result whichever side is `a`.
pub fn merge(a: &Docs, b: &Docs) -> Docs {
    let (index, lists) = merge_lists((&a.index, &a.lists), (&b.index, &b.lists));
    let (video_index, video_lists) = merge_lists((&a.video_index, &a.video_lists), (&b.video_index, &b.video_lists));
    let (fa, fb) = (&a.feedback, &b.feedback);
    Docs {
        favorites: merge_set(&a.favorites, &b.favorites, Entry::at),
        feedback: FeedbackDoc {
            unliked: merge_set(&fa.unliked, &fb.unliked, Entry::at),
            hidden: merge_set(&fa.hidden, &fb.hidden, Entry::at),
            artists: merge_set(&fa.artists, &fb.artists, Entry::at),
            genres: merge_set(&fa.genres, &fb.genres, Entry::at),
        },
        index,
        lists,
        profile: ProfileDoc { name: latest(&a.profile.name, &b.profile.name), picture: latest(&a.profile.picture, &b.profile.picture) },
        recent: capped(merge_set(&a.recent, &b.recent, Entry::at), RECENT),
        channels: merge_set(&a.channels, &b.channels, Entry::at),
        videos: {
            let (a, b) = (&a.videos, &b.videos);
            VideosDoc {
                later: merge_set(&a.later, &b.later, Entry::at),
                liked: merge_set(&a.liked, &b.liked, Entry::at),
                disliked: merge_set(&a.disliked, &b.disliked, Entry::at),
                hidden: merge_set(&a.hidden, &b.hidden, Entry::at),
                hidden_channels: merge_set(&a.hidden_channels, &b.hidden_channels, Entry::at),
            }
        },
        watched: capped(merge_set(&a.watched, &b.watched, Entry::at), WATCHED),
        video_index,
        video_lists,
    }
}

/// `old` rewritten to the merged entries: kept ones stay in place, new ones join (newest first at the front, or
/// oldest first at the end), and what isn't synced (`local`) goes back to its index.
fn rebuild<T: Clone, E: Entry>(
    old: &[T],
    key: impl Fn(&T) -> String,
    merged: &[E],
    make: impl Fn(&E) -> Option<T>,
    front: bool,
    local: impl Fn(&str) -> bool,
) -> Vec<T> {
    let present: HashSet<&str> = merged.iter().map(|e| e.id()).collect();
    let mut seen = HashSet::new();
    let mut kept: Vec<T> = old
        .iter()
        .filter(|t| {
            let k = key(t);
            present.contains(k.as_str()) && seen.insert(k)
        })
        .cloned()
        .collect();
    let mut new: Vec<&E> = merged.iter().filter(|e| !seen.contains(e.id())).collect();
    new.sort_by(|a, b| (a.at(), a.id()).cmp(&(b.at(), b.id())));
    let mut out = if front {
        new.into_iter().rev().filter_map(&make).chain(kept).collect()
    } else {
        kept.extend(new.into_iter().filter_map(&make));
        kept
    };
    for (i, t) in old.iter().enumerate().filter(|(_, t)| local(&key(t))) {
        out.insert(i.min(out.len()), t.clone());
    }
    out
}

/// Writes the merged documents into the library, keeping its local files where they were.
pub fn apply(merged: &Docs, lib: &mut Library) {
    let whole = |e: &TrackEntry| track(e, &e.id);
    let plain = |e: &PlainEntry| Some(e.id.clone());
    // artist and genre names are all synced, even one that starts with "l:"
    let never = |_: &str| false;
    lib.favorites = rebuild(&lib.favorites, Track::key, &merged.favorites.items, whole, true, is_local);
    let (fb, m) = (&mut lib.feedback, &merged.feedback);
    fb.unliked = rebuild(&fb.unliked, Track::key, &m.unliked.items, whole, false, is_local);
    fb.hidden = rebuild(&fb.hidden, String::clone, &m.hidden.items, plain, false, is_local);
    fb.hidden_artists = rebuild(&fb.hidden_artists, String::clone, &m.artists.items, plain, false, never);
    fb.hidden_genres = rebuild(&fb.hidden_genres, String::clone, &m.genres.items, plain, false, never);

    let mut plays: Vec<&TrackEntry> = merged.recent.items.iter().collect();
    plays.sort_by(|a, b| newest_first((a.at, &a.id), (b.at, &b.id)));
    let mut recent: Vec<Track> = plays.into_iter().filter_map(whole).collect();
    for (i, t) in lib.recent.iter().enumerate().filter(|(_, t)| matches!(t.source, Source::Local(_))) {
        recent.insert(i.min(recent.len()), t.clone());
    }
    // the saved place belongs to the last song played here
    let was_first = lib.recent.first().map(Track::key);
    lib.recent = recent;
    if lib.recent.first().map(Track::key) != was_first {
        lib.resume = 0.0;
    }

    lib.profile = Profile { name: merged.profile.name.value.clone(), picture: merged.profile.picture.value.clone() };
    apply_videos(merged, lib);

    let live: HashSet<&str> = merged.index.items.iter().map(|e| e.id.as_str()).collect();
    let names: HashMap<&str, &str> = lib.playlist_ids.iter().map(|(name, id)| (id.as_str(), name.as_str())).collect();
    let (mut playlists, mut pinned, mut covers, mut ids) = (BTreeMap::new(), BTreeSet::new(), BTreeMap::new(), BTreeMap::new());
    for e in &merged.index.items {
        // a playlist from another device with the name of one of ours that ended (folded) takes its local files
        let ended = || lib.playlist_ids.get(&e.name).is_none_or(|id| !live.contains(id.as_str())).then_some(e.name.as_str());
        let old = names.get(e.id.as_str()).copied().or_else(ended).and_then(|n| lib.playlists.get(n)).map_or(&[][..], Vec::as_slice);
        let mut tracks: Vec<Track> = merged.lists.get(&e.id).map_or_else(Vec::new, |l| {
            let by_id: HashMap<&str, &TrackEntry> = l.set.items.iter().map(|t| (t.id.as_str(), t)).collect();
            l.order.iter().filter_map(|id| track(by_id.get(id.as_str())?, base(id))).collect()
        });
        for (i, t) in old.iter().enumerate().filter(|(_, t)| matches!(t.source, Source::Local(_))) {
            tracks.insert(i.min(tracks.len()), t.clone());
        }
        playlists.insert(e.name.clone(), tracks);
        if e.pinned {
            pinned.insert(e.name.clone());
        }
        if let Some(cover) = &e.cover {
            covers.insert(e.name.clone(), cover.clone());
        }
        ids.insert(e.name.clone(), e.id.clone());
    }
    (lib.playlists, lib.pinned, lib.covers, lib.playlist_ids) = (playlists, pinned, covers, ids);
}

fn apply_videos(merged: &Docs, lib: &mut Library) {
    let plain = |e: &PlainEntry| Some(e.id.clone());
    let never = |_: &str| false;
    let id = |c: &Clip| c.id.clone();
    let channel = |e: &ChannelEntry| Some(Channel { id: e.id.clone(), name: e.name.clone(), avatar: e.avatar.clone(), ..Default::default() });
    let m = &merged.videos;
    lib.channels = rebuild(&lib.channels, |c| c.id.clone(), &merged.channels.items, channel, true, never);
    lib.watch_later = rebuild(&lib.watch_later, id, &m.later.items, |e| Some(clip(e)), true, never);
    lib.liked = rebuild(&lib.liked, id, &m.liked.items, |e| Some(clip(e)), true, never);
    lib.disliked = rebuild(&lib.disliked, String::clone, &m.disliked.items, plain, true, never);
    lib.feedback.hidden_videos = rebuild(&lib.feedback.hidden_videos, String::clone, &m.hidden.items, plain, true, never);
    lib.feedback.hidden_channels = rebuild(&lib.feedback.hidden_channels, String::clone, &m.hidden_channels.items, plain, true, never);

    let mut lists = std::mem::take(&mut lib.video_lists);
    let list = |e: &ListEntry| Some(VideoList { id: e.id.clone(), ..Default::default() });
    lists = rebuild(&lists, |l| l.id.clone(), &merged.video_index.items, list, true, never);
    for l in &mut lists {
        l.name = merged.video_index.items.iter().find(|e| e.id == l.id).map(|e| e.name.clone()).unwrap_or_default();
        let mut own: HashMap<String, Clip> = l.clips.drain(..).map(|c| (c.id.clone(), c)).collect();
        if let Some(doc) = merged.video_lists.get(&l.id) {
            let by_id: HashMap<&str, &ClipEntry> = doc.set.items.iter().map(|e| (e.id.as_str(), e)).collect();
            // what this device knows of a video says more, once it knows its name
            let one = |id: &String| Some(own.remove(id).filter(|c| !c.title.is_empty()).unwrap_or(clip(by_id.get(id.as_str())?)));
            l.clips = doc.order.iter().filter_map(one).collect();
        }
    }
    lib.video_lists = lists;

    let mut own: HashMap<String, Clip> = lib.watched.drain(..).map(|c| (c.id.clone(), c)).collect();
    let mut seen: Vec<&ClipEntry> = merged.watched.items.iter().collect();
    seen.sort_by(|a, b| newest_first((a.at, &a.id), (b.at, &b.id)));
    let whole = |e: &ClipEntry| match own.remove(&e.id) {
        // what this device knows of it says more; the place only when it's another
        Some(c) => Clip {
            stopped: if c.stopped.round() as u64 == e.stopped { c.stopped } else { e.stopped as f64 },
            length: if c.length > 0.0 { c.length } else { e.length as f64 },
            seen: if e.seen > 0 { e.seen } else { c.seen },
            short: c.short || e.short,
            ..c
        },
        None => clip(e),
    };
    lib.watched = seen.into_iter().map(whole).collect();
}

/// Per list (liked songs, liked videos, channels, then each playlist): how many `local` newly removes, and how many the snapshot had.
fn losses(snapshot: &Docs, local: &Docs) -> Vec<(usize, usize)> {
    fn newly_gone<E: Entry>(had: &Set<E>, now: &Set<E>) -> usize {
        let had: HashSet<&str> = had.items.iter().map(|e| e.id()).collect();
        now.gone.iter().filter(|g| had.contains(g.id.as_str())).count()
    }
    fn of_lists<E: Entry>(had: (&Set<ListEntry>, &Lists<E>), now: (&Set<ListEntry>, &Lists<E>), out: &mut Vec<(usize, usize)>) {
        let live: HashSet<&str> = had.0.items.iter().map(|e| e.id.as_str()).collect();
        let deleted: HashSet<&str> = now.0.gone.iter().map(|g| g.id.as_str()).filter(|id| live.contains(id)).collect();
        for (pid, had) in had.1 {
            let lost = if deleted.contains(pid.as_str()) { had.set.items.len() } else { now.1.get(pid).map_or(0, |l| newly_gone(&had.set, &l.set)) };
            out.push((lost, had.set.items.len()));
        }
    }
    let mut out = vec![
        (newly_gone(&snapshot.favorites, &local.favorites), snapshot.favorites.items.len()),
        (newly_gone(&snapshot.videos.liked, &local.videos.liked), snapshot.videos.liked.items.len()),
        (newly_gone(&snapshot.channels, &local.channels), snapshot.channels.items.len()),
    ];
    of_lists((&snapshot.index, &snapshot.lists), (&local.index, &local.lists), &mut out);
    of_lists((&snapshot.video_index, &snapshot.video_lists), (&local.video_index, &local.video_lists), &mut out);
    out
}

/// What this sync would remove from every device: from what you liked, your channels and playlists, and all of a deleted playlist.
pub fn removals(snapshot: &Docs, local: &Docs) -> usize {
    losses(snapshot, local).iter().map(|l| l.0).sum()
}

/// Whether to ask before publishing: more than 20 removals, or more than half of a list of at least 10.
pub fn needs_confirm(snapshot: &Docs, local: &Docs) -> bool {
    let losses = losses(snapshot, local);
    losses.iter().map(|l| l.0).sum::<usize>() > 20 || losses.iter().any(|&(lost, had)| had >= 10 && lost * 2 > had)
}

/// Changes when anything sync carries changes, so a sync can follow an edit.
pub fn fingerprint(lib: &Library) -> u64 {
    let mut h = DefaultHasher::new();
    let tracks = |h: &mut DefaultHasher, list: &[Track]| {
        list.len().hash(h);
        for t in list {
            (t.key(), &t.title, &t.artist, t.duration.map(f64::to_bits), &t.album, &t.art).hash(h);
        }
    };
    tracks(&mut h, &lib.favorites);
    tracks(&mut h, &lib.recent);
    lib.playlists.len().hash(&mut h);
    for (name, list) in &lib.playlists {
        name.hash(&mut h);
        tracks(&mut h, list);
    }
    (&lib.pinned, &lib.covers).hash(&mut h);
    let fb = &lib.feedback;
    tracks(&mut h, &fb.unliked);
    (&fb.hidden, &fb.hidden_artists, &fb.hidden_genres, &lib.profile).hash(&mut h);
    // where a video stopped is left out: it changes all along, and goes with a pause or the next sync
    for clips in [&lib.watched, &lib.watch_later, &lib.liked] {
        clips.iter().map(|c| &c.id).collect::<Vec<_>>().hash(&mut h);
    }
    for l in &lib.video_lists {
        (&l.id, &l.name, l.clips.iter().map(|c| (&c.id, &c.title)).collect::<Vec<_>>()).hash(&mut h);
    }
    lib.channels.iter().map(|c| (&c.id, &c.name, &c.avatar)).collect::<Vec<_>>().hash(&mut h);
    (&lib.disliked, &fb.hidden_videos, &fb.hidden_channels).hash(&mut h);
    h.finish()
}

/// What Home's picks are made from, to tell whether a sync brought enough for new ones.
pub struct Taste {
    chosen: u64,
    played: HashSet<String>,
}

impl Taste {
    pub fn of(lib: &Library) -> Self {
        let mut h = DefaultHasher::new();
        let fb = &lib.feedback;
        for list in [&lib.favorites, &fb.unliked].into_iter().chain(lib.playlists.values()) {
            list.iter().map(Track::key).collect::<Vec<_>>().hash(&mut h);
        }
        (&fb.hidden, &fb.hidden_artists, &fb.hidden_genres).hash(&mut h);
        Self { chosen: h.finish(), played: lib.recent.iter().map(Track::key).collect() }
    }

    /// A like, a playlist or a block counts at once. Plays need a handful, or every song on another device would
    /// change the page under you, unless you `asked` for the sync.
    pub fn wants_new_picks(&self, now: &Self, asked: bool) -> bool {
        self.chosen != now.chosen || now.played.difference(&self.played).count() >= if asked { 1 } else { 5 }
    }
}

/// What one sync decided.
#[derive(Debug, PartialEq)]
pub enum Cycle {
    /// Merged into the library and the snapshot; these docs go to the relays.
    Done { publish: Vec<String> },
    /// This many songs would go from every device: ask first. Nothing has changed.
    Confirm(usize),
}

/// Past this, every doc goes out again, to heal relays that dropped some.
const FULL_EVERY: u64 = 7 * 86400;

/// Whether a sync at `now` sends every doc, not only the ones the relays lack.
pub fn full_due(st: &SyncState, now: u64) -> bool {
    now.saturating_sub(st.last_full) > FULL_EVERY
}

/// A song this device added since its last sync that another device removed at or after the time it was stamped (this
/// clock is behind): stamped just after that removal, so the re-add wins as it would with a clock that agrees.
fn bump<E: Entry>(local: &mut Set<E>, snap: &Set<E>, theirs: &Set<E>) {
    let old: HashSet<&str> = snap.items.iter().map(|e| e.id()).collect();
    let gone: HashMap<&str, u64> = theirs.gone.iter().map(|g| (g.id.as_str(), g.at)).collect();
    for e in local.items.iter_mut() {
        let Some(&at) = gone.get(e.id()) else { continue };
        if !old.contains(e.id()) && at >= e.at() {
            e.set_at(at.saturating_add(1));
        }
    }
}

fn bump_readds(local: &mut Docs, snap: &Docs, theirs: &Docs) {
    bump(&mut local.favorites, &snap.favorites, &theirs.favorites);
    bump(&mut local.index, &snap.index, &theirs.index);
    // history keeps its own rule (`diff_recent`): its first-sync times are ranks, not clock readings
    let (f, s, t) = (&mut local.feedback, &snap.feedback, &theirs.feedback);
    bump(&mut f.unliked, &s.unliked, &t.unliked);
    bump(&mut f.hidden, &s.hidden, &t.hidden);
    bump(&mut f.artists, &s.artists, &t.artists);
    bump(&mut f.genres, &s.genres, &t.genres);
    bump_lists(&mut local.lists, &snap.lists, &theirs.lists);
    bump(&mut local.channels, &snap.channels, &theirs.channels);
    let (v, s, t) = (&mut local.videos, &snap.videos, &theirs.videos);
    bump(&mut v.later, &s.later, &t.later);
    bump(&mut v.liked, &s.liked, &t.liked);
    bump(&mut v.disliked, &s.disliked, &t.disliked);
    bump(&mut v.hidden, &s.hidden, &t.hidden);
    bump(&mut v.hidden_channels, &s.hidden_channels, &t.hidden_channels);
    bump(&mut local.video_index, &snap.video_index, &theirs.video_index);
    bump_lists(&mut local.video_lists, &snap.video_lists, &theirs.video_lists);
}

fn bump_lists<E: Entry>(local: &mut Lists<E>, snap: &Lists<E>, theirs: &Lists<E>) {
    for (pid, l) in local {
        if let Some(there) = theirs.get(pid) {
            bump(&mut l.set, snap.get(pid).map_or(&Set::default(), |s| &s.set), &there.set);
        }
    }
}

/// The library's changes since the last sync, merged with `remote` (json by doc name, as `relay::open` gives it)
/// against the current library, so an edit made during the fetch survives. On `Done` the library and snapshot hold the
/// merge, and `publish` names the docs the relays don't have as merged. A remote doc this build can't read is left out
/// of both, so a newer Sonavelt's doc is never written over.
pub fn cycle(lib: &mut Library, st: &mut SyncState, remote: &BTreeMap<String, String>, now: u64, confirmed: bool) -> Cycle {
    if lib.load_failed {
        return Cycle::Done { publish: Vec::new() };
    }
    let mut theirs = Docs::default();
    let mut held = HashSet::new();
    let mut unsupported = false;
    for (name, json) in remote {
        if let Err(e) = theirs.put_doc(name, json) {
            unsupported |= e == DocError::Unsupported;
            held.insert(name.as_str());
        }
    }
    // An unreadable index hides its list docs. Publishing ours could overwrite a newer version.
    let lists_held = held.contains("playlists");
    if lists_held {
        theirs.lists.clear();
    }
    let video_lists_held = held.contains("video-playlists");
    if video_lists_held {
        theirs.video_lists.clear();
    }
    let ids = lib.playlist_ids.clone();
    let mut local = diff(&view(lib, &st.snapshot), &st.snapshot, now);
    bump_readds(&mut local, &st.snapshot, &theirs);
    // a device that joins takes the profile that is already there; its own only fills what that one lacks
    let (was, mine, there) = (&st.snapshot.profile, &mut local.profile, &theirs.profile);
    for (was, mine, there) in [(&was.name, &mut mine.name, &there.name), (&was.picture, &mut mine.picture, &there.picture)] {
        if was.at == 0 && !there.value.is_empty() {
            *mine = Stamped::default();
        }
    }
    if !confirmed && needs_confirm(&st.snapshot, &local) {
        lib.playlist_ids = ids;
        return Cycle::Confirm(removals(&st.snapshot, &local));
    }
    let mut merged = merge(&local, &theirs);
    apply(&merged, lib);
    if held.contains("profile") {
        // not agreed with anyone yet: still this device's change once the profile can be read
        merged.profile = st.snapshot.profile.clone();
    }
    let full = full_due(st, now);
    let profile = (merged.profile != ProfileDoc::default()).then(|| "profile".to_string());
    let recent = (merged.recent != Set::default()).then(|| "recent".to_string());
    // like the history: nothing goes out for a side of the app you don't use
    let videos = [
        (merged.channels != Set::default(), "channels"),
        (merged.videos != VideosDoc::default(), "videos"),
        (merged.watched != Set::default(), "watched"),
        (merged.video_index != Set::default(), "video-playlists"),
    ];
    let names = ["favorites", "feedback", "playlists"]
        .map(String::from)
        .into_iter()
        .chain(profile)
        .chain(recent)
        .chain(videos.into_iter().filter(|(any, _)| *any).map(|(_, name)| name.to_string()))
        .chain(merged.lists.keys().map(|pid| format!("playlist:{pid}")))
        .chain(merged.video_lists.keys().map(|pid| format!("video-playlist:{pid}")));
    // compared as this build writes both, so field order or an unknown field on the relay doesn't count as a change
    let stale = |name: &String| full || merged.doc_json(name, now) != remote.get(name).and_then(|_| theirs.doc_json(name, now));
    let hidden = |name: &str| lists_held && name.starts_with("playlist:") || video_lists_held && name.starts_with("video-playlist:");
    let publish = names.filter(|name| !held.contains(name.as_str()) && !hidden(name) && stale(name)).collect();
    st.snapshot = merged;
    st.unsupported = unsupported;
    Cycle::Done { publish }
}

/// Takes back from the last sync what an older Sonavelt left out when it saved the library: without this the gap would
/// read as your profile and videos removed, here and then on every device.
pub fn restore_dropped(lib: &mut Library, snapshot: &Docs) {
    if lib.profile_dropped {
        lib.profile = Profile { name: snapshot.profile.name.value.clone(), picture: snapshot.profile.picture.value.clone() };
    }
    // nothing there yet when this is the first start since YouTube mode came
    if lib.videos_dropped
        && (&snapshot.channels, &snapshot.videos, &snapshot.watched, &snapshot.video_index)
            != (&Set::default(), &VideosDoc::default(), &Set::default(), &Set::default())
    {
        apply_videos(snapshot, lib);
    }
}

fn unremove<E: Entry>(local: &mut Set<E>, snap: &Set<E>) {
    let had: HashSet<&str> = snap.items.iter().map(|e| e.id()).collect();
    local.gone.retain(|g| !had.contains(g.id.as_str()));
}

/// Puts back everything the library lost since the snapshot, keeping what it gained: "Keep them" when asked about removals.
pub fn keep_removed(lib: &mut Library, snapshot: &Docs, now: u64) {
    let mut local = diff(&view(lib, snapshot), snapshot, now);
    unremove(&mut local.favorites, &snapshot.favorites);
    let (f, s) = (&mut local.feedback, &snapshot.feedback);
    unremove(&mut f.unliked, &s.unliked);
    unremove(&mut f.hidden, &s.hidden);
    unremove(&mut f.artists, &s.artists);
    unremove(&mut f.genres, &s.genres);
    unremove(&mut local.index, &snapshot.index);
    unremove(&mut local.channels, &snapshot.channels);
    let (v, s) = (&mut local.videos, &snapshot.videos);
    unremove(&mut v.later, &s.later);
    unremove(&mut v.liked, &s.liked);
    unremove(&mut v.disliked, &s.disliked);
    unremove(&mut v.hidden, &s.hidden);
    unremove(&mut v.hidden_channels, &s.hidden_channels);
    fn in_lists<E: Entry>(local: &mut Lists<E>, snap: &Lists<E>) {
        for (l, old) in local.iter_mut().filter_map(|(pid, l)| Some((l, snap.get(pid)?))) {
            unremove(&mut l.set, &old.set);
        }
    }
    in_lists(&mut local.lists, &snapshot.lists);
    unremove(&mut local.video_index, &snapshot.video_index);
    in_lists(&mut local.video_lists, &snapshot.video_lists);
    apply(&merge(&local, snapshot), lib);
}

/// What this device keeps to sync: the key, the relays and the last agreed state. Never part of the library or its backups.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncState {
    pub nsec: String,
    pub relays: Vec<String>,
    pub snapshot: Docs,
    pub last_sync: u64,
    pub last_full: u64,
    pub unsupported: bool,
    /// This device among yours, by a random name, and when music was last heard on it (`elsewhere.rs`).
    pub device: String,
    pub heard: u64,
}

// the key must never reach a log through `{:?}`
impl std::fmt::Debug for SyncState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncState")
            .field("nsec", &"<redacted>")
            .field("relays", &self.relays)
            .field("snapshot", &self.snapshot)
            .field("last_sync", &self.last_sync)
            .field("last_full", &self.last_full)
            .field("unsupported", &self.unsupported)
            .finish()
    }
}

fn state_path() -> std::path::PathBuf {
    dirs::config_dir().unwrap_or_default().join("sonavelt").join("sync.json")
}

impl SyncState {
    /// `Ok(None)` when sync is off. `Err` when the state file couldn't be read: it has been moved aside, and the message says so.
    pub fn load() -> Result<Option<Self>, String> {
        Self::load_from(&state_path())
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_to(&state_path())
    }

    pub fn forget() -> std::io::Result<()> {
        Self::forget_at(&state_path())
    }

    fn load_from(p: &std::path::Path) -> Result<Option<Self>, String> {
        let data = match std::fs::read(p) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(set_aside(p)),
        };
        serde_json::from_slice(&data).map(Some).map_err(|_| set_aside(p))
    }

    fn save_to(&self, p: &std::path::Path) -> std::io::Result<()> {
        use std::io::Write;
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let data = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        // write-then-rename, on the disk first so a power cut leaves no empty file, and the key is never readable by others, not even briefly
        let tmp = p.with_extension("json.tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let done = opts.open(&tmp).and_then(|mut f| f.write_all(&data).and_then(|()| f.sync_all())).and_then(|_| std::fs::rename(&tmp, p));
        if done.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        done
    }

    /// A missing file is fine: sync is off either way.
    fn forget_at(p: &std::path::Path) -> std::io::Result<()> {
        match std::fs::remove_file(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// The link another device pastes to join: `sonavelt-sync:<nsec>?relay=<url>&relay=<url>`.
    pub fn pair_uri(&self) -> String {
        let mut s = format!("sonavelt-sync:{}", self.nsec);
        for (i, r) in self.relays.iter().enumerate() {
            s.push(if i == 0 { '?' } else { '&' });
            s.push_str("relay=");
            s.push_str(&pct_encode(r));
        }
        s
    }
}

/// Moves an unreadable state file out of the way, since it holds this device's only copy of the key, and says where it went; sync stays off until the user turns it on again.
fn set_aside(p: &std::path::Path) -> String {
    match crate::library::keep_unreadable(p) {
        Ok(name) => format!("Couldn't read the sync key. A copy was kept as {name}, and sync is off"),
        Err(e) => format!("Couldn't read the sync key, and it couldn't be moved aside: {e}"),
    }
}

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if matches!(c, ':' | '/' | '?' | '&' | '=' | '#' | '%' | ' ') {
            out.push_str(&format!("%{:02X}", c as u8));
        } else {
            out.push(c);
        }
    }
    out
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What a pasted link does with the key this device already has: nothing, a first key, or a switch to another group.
#[derive(Debug, PartialEq)]
pub enum Join {
    New,
    Same,
    Replace,
}

pub fn join_action(current: Option<&str>, nsec: &str) -> Join {
    match current {
        None => Join::New,
        Some(c) if c == nsec => Join::Same,
        Some(_) => Join::Replace,
    }
}

/// A pairing link or a bare `nsec1...` into the key and the relays to use (the defaults when none are given).
pub fn parse_pair(s: &str) -> Result<(String, Vec<String>), String> {
    let s = s.trim();
    let rest = s.strip_prefix("sonavelt-sync:").unwrap_or(s);
    let (key, query) = rest.split_once('?').unwrap_or((rest, ""));
    let nsec = key.trim();
    crate::relay::Identity::from_nsec(nsec).map_err(|_| "That isn't a Sonavelt sync link".to_string())?;
    let mut relays: Vec<String> = Vec::new();
    for part in query.split('&') {
        if let Some(v) = part.strip_prefix("relay=") {
            add_relay(&mut relays, pct_decode(v).trim());
        }
    }
    if relays.is_empty() {
        relays = crate::relay::DEFAULT_RELAYS.iter().map(|r| r.to_string()).collect();
    }
    Ok((nsec.to_string(), relays))
}

/// Relay addresses typed one per line: the `wss://` ones, each once, at most 8.
pub fn relay_lines(text: &str) -> Vec<String> {
    let mut relays = Vec::new();
    for line in text.lines() {
        add_relay(&mut relays, line.trim());
    }
    relays
}

fn add_relay(relays: &mut Vec<String>, url: &str) {
    let clean = url.len() <= 256 && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    if relays.len() < 8 && clean && url.starts_with("wss://") && url.len() > "wss://".len() && !relays.iter().any(|r| r == url) {
        relays.push(url.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn t(id: &str, at: u64) -> TrackEntry {
        TrackEntry { id: id.into(), at, title: format!("Song {}", id.trim_start_matches("y:")), artist: "Band".into(), ..Default::default() }
    }
    fn gone(id: &str, at: u64) -> Gone {
        Gone { id: id.into(), at }
    }
    fn set<E>(items: Vec<E>, gone: Vec<Gone>) -> Set<E> {
        Set { items, gone }
    }
    fn favs(s: Set<TrackEntry>) -> Docs {
        Docs { favorites: s, ..Default::default() }
    }
    fn ids(s: &Set<TrackEntry>) -> Vec<&str> {
        s.items.iter().map(|e| e.id.as_str()).collect()
    }
    fn entry(id: &str, at: u64, name: &str) -> ListEntry {
        ListEntry { id: id.into(), at, name: name.into(), ..Default::default() }
    }
    fn lists(index: Set<ListEntry>, lists: Vec<(&str, ListDoc)>) -> Docs {
        Docs { index, lists: lists.into_iter().map(|(pid, l)| (pid.to_owned(), l)).collect(), ..Default::default() }
    }
    fn list(order_at: u64, order: &[&str], items: Vec<TrackEntry>) -> ListDoc {
        ListDoc { order_at, order: order.iter().map(|s| s.to_string()).collect(), set: set(items, vec![]) }
    }
    fn yt(id: &str) -> Track {
        Track { title: format!("Song {id}"), artist: "Band".into(), source: Source::YouTube(id.into()), duration: None, art: None, album: None }
    }
    fn local(path: &str) -> Track {
        Track { title: path.into(), artist: String::new(), source: Source::Local(PathBuf::from(path)), duration: None, art: None, album: None }
    }

    #[test]
    fn set_merge_newer_wins() {
        let removed = favs(set(vec![], vec![gone("y:a", 7)]));
        let m = merge(&favs(set(vec![t("y:a", 5)], vec![])), &removed);
        assert!(m.favorites.items.is_empty());
        assert_eq!(m.favorites.gone, vec![gone("y:a", 7)]);
        let m = merge(&favs(set(vec![t("y:a", 8)], vec![])), &removed);
        assert_eq!(ids(&m.favorites), ["y:a"]);
        assert!(m.favorites.gone.is_empty());
    }

    #[test]
    fn set_merge_tie_keeps_item() {
        let m = merge(&favs(set(vec![t("y:a", 7)], vec![])), &favs(set(vec![], vec![gone("y:a", 7)])));
        assert_eq!(ids(&m.favorites), ["y:a"]);
    }

    #[test]
    fn merge_is_commutative() {
        let mut a = favs(set(vec![t("y:a", 5), t("y:b", 7), t("y:c", 3)], vec![gone("y:d", 4)]));
        a.feedback.genres = set(vec![PlainEntry { id: "phonk".into(), at: 2 }], vec![]);
        a.index = set(vec![entry("p1", 1, "Gym"), entry("p2", 4, "Run")], vec![]);
        a.lists.insert("p1".into(), list(5, &["y:a", "y:b"], vec![t("y:a", 1), t("y:b", 2)]));
        a.lists.insert("p2".into(), list(4, &["y:x"], vec![t("y:x", 4)]));
        let mut b = favs(set(vec![t("y:d", 6), TrackEntry { title: "Other".into(), ..t("y:b", 7) }], vec![gone("y:a", 9), gone("y:c", 3)]));
        b.feedback.genres = set(vec![], vec![gone("phonk", 2)]);
        b.index = set(vec![ListEntry { pinned: true, ..entry("p1", 1, "Arm") }, entry("p0", 2, "Gym")], vec![]);
        b.lists.insert("p1".into(), list(5, &["y:b", "y:c"], vec![t("y:b", 2), t("y:c", 3)]));
        b.lists.insert("p0".into(), list(2, &["y:z"], vec![t("y:z", 2)]));
        assert_eq!(merge(&a, &b), merge(&b, &a));
    }

    #[test]
    fn diff_new_and_removed() {
        let d = diff(&favs(set(vec![t("y:b", 0)], vec![])), &favs(set(vec![t("y:a", 1)], vec![])), 100);
        assert_eq!(d.favorites.items, vec![t("y:b", 100)]);
        assert_eq!(d.favorites.gone, vec![gone("y:a", 100)]);
    }

    #[test]
    fn diff_keeps_old_timestamps() {
        let d = diff(&favs(set(vec![t("y:a", 0)], vec![])), &favs(set(vec![t("y:a", 1)], vec![])), 100);
        assert_eq!(d.favorites.items, vec![t("y:a", 1)]);
        assert!(d.favorites.gone.is_empty());
    }

    #[test]
    fn repeats_are_kept() {
        let mut lib = Library::default();
        lib.playlists.insert("Mix".into(), vec![yt("x"), yt("x")]);
        let v = view(&mut lib, &Docs::default());
        let pid = &lib.playlist_ids["Mix"];
        assert_eq!(v.lists[pid].order, ["y:x", "y:x #2"]);
        let d = diff(&v, &Docs::default(), 10);
        let m = merge(&d, &d);
        assert_eq!(m.lists[pid].set.items.len(), 2);
        let mut other = Library::default();
        apply(&m, &mut other);
        assert_eq!(other.playlists["Mix"], vec![yt("x"), yt("x")]);
    }

    #[test]
    fn radio_url_ending_in_hash_stays_intact() {
        let radio = Track { source: Source::Radio("http://x/live#2".into()), ..yt("r") };
        let mut lib = Library::default();
        lib.playlists.insert("Radio".into(), vec![radio.clone(), radio.clone()]);
        let v = view(&mut lib, &Docs::default());
        assert_eq!(v.lists[&lib.playlist_ids["Radio"]].order, ["r:http://x/live#2", "r:http://x/live#2 #2"]);
        let mut other = Library::default();
        apply(&diff(&v, &Docs::default(), 10), &mut other);
        assert_eq!(other.playlists["Radio"], vec![radio.clone(), radio]);
    }

    #[test]
    fn absent_list_doc_is_not_invented() {
        let remote = lists(set(vec![entry("p", 5, "Gym")], vec![]), vec![]);
        let (mut lib, mut snapshot) = (Library::default(), Docs::default());
        sync_once(&mut lib, &mut snapshot, &remote, 10);
        assert_eq!(lib.playlists["Gym"], vec![]);
        let local = diff(&view(&mut lib, &snapshot), &snapshot, 20);
        assert_eq!(local.doc_json("playlist:p", 20), None);
        // a playlist emptied on purpose still sends its removals
        let mut lib = Library::default();
        lib.playlists.insert("Run".into(), vec![yt("a")]);
        let mut snapshot = Docs::default();
        sync_once(&mut lib, &mut snapshot, &Docs::default(), 10);
        lib.playlists.get_mut("Run").unwrap().clear();
        let local = diff(&view(&mut lib, &snapshot), &snapshot, 20);
        assert_eq!(local.lists[&lib.playlist_ids["Run"]].set.gone, vec![gone("y:a", 20)]);
    }

    #[test]
    fn duration_ties_compare_numerically() {
        let with = |d: f64| TrackEntry { duration: Some(d), ..t("y:a", 1) };
        assert!(with(10.0).wins_tie(&with(2.0)) && !with(2.0).wins_tie(&with(10.0)));
        assert!(!with(-0.0).wins_tie(&with(0.0)) && !with(0.0).wins_tie(&with(-0.0)));
        assert!(with(0.0).wins_tie(&TrackEntry { duration: None, ..t("y:a", 1) }));
    }

    #[test]
    fn order_follows_newer_side() {
        let mut a = Docs::default();
        a.lists.insert("p".into(), list(5, &["y:1", "y:2", "y:3"], vec![t("y:1", 1), t("y:2", 1), t("y:3", 1)]));
        let mut b = Docs::default();
        b.lists.insert("p".into(), list(9, &["y:3", "y:1"], vec![t("y:1", 1), t("y:3", 1)]));
        assert_eq!(merge(&a, &b).lists["p"].order, ["y:3", "y:1", "y:2"]);
    }

    #[test]
    fn same_name_lists_fold() {
        let index = set(vec![entry("b1", 5, "Gym"), entry("a1", 3, "Gym")], vec![]);
        let d = lists(index, vec![("a1", list(3, &["y:a"], vec![t("y:a", 3)])), ("b1", list(5, &["y:b"], vec![t("y:b", 4)]))]);
        let m = merge(&d, &Docs::default());
        assert_eq!(m.index.items, vec![entry("a1", 3, "Gym")]);
        assert_eq!(m.index.gone, vec![gone("b1", 6)]);
        assert_eq!(ids(&m.lists["a1"].set), ["y:a", "y:b"]);
        assert_eq!(m.lists["a1"].order, ["y:b", "y:a"]);
    }

    #[test]
    fn video_playlists_sync_with_their_order_names_and_removals() {
        let v = |id: &str, title: &str| Clip { id: id.into(), title: title.into(), ..Default::default() };
        let (mut a, mut sa) = (Library::default(), Docs::default());
        a.video_list("Trips").clips = vec![v("2", "Two"), v("1", ""), v("3", "Three")];
        sync_once(&mut a, &mut sa, &Docs::default(), 10);
        let (mut b, mut sb) = (Library::default(), Docs::default());
        // the same playlist made there under its own id becomes one with it
        b.video_list("Trips").clips = vec![v("1", "One")];
        sync_once(&mut b, &mut sb, &sa.clone(), 20);
        sync_once(&mut a, &mut sa, &sb.clone(), 30);
        assert_eq!(a.video_lists, b.video_lists);
        assert_eq!(a.video_lists.len(), 1);
        assert!(a.video_lists[0].clips.iter().any(|c| c.title == "One"), "a name another device knows fills the gap");
        b.video_lists[0].name = "Travel".into();
        b.video_lists[0].clips.retain(|c| c.id != "2");
        b.video_lists[0].clips.reverse();
        sync_once(&mut b, &mut sb, &sa.clone(), 40);
        sync_once(&mut a, &mut sa, &sb.clone(), 50);
        assert_eq!((a.video_lists[0].name.as_str(), &a.video_lists), ("Travel", &b.video_lists));
        assert!(sb.doc_json("video-playlists", 50).is_some() && sb.doc_json(&format!("video-playlist:{}", a.video_lists[0].id), 50).is_some());
        a.video_lists.clear();
        sync_once(&mut a, &mut sa, &sb.clone(), 60);
        sync_once(&mut b, &mut sb, &sa.clone(), 70);
        assert!(b.video_lists.is_empty());
    }

    #[test]
    fn songs_after_delete_bring_list_back() {
        let mut a = lists(set(vec![entry("p", 5, "Gym")], vec![]), vec![("p", list(12, &["y:a"], vec![t("y:a", 12)]))]);
        let b = lists(set(vec![], vec![gone("p", 10)]), vec![]);
        let m = merge(&a, &b);
        assert_eq!(m.index.items, vec![entry("p", 5, "Gym")]);
        assert!(m.index.gone.is_empty());
        // without the newer song the delete wins
        a.lists.insert("p".into(), list(5, &["y:a"], vec![t("y:a", 5)]));
        assert!(merge(&a, &b).index.items.is_empty());
    }

    #[test]
    fn local_files_never_sent_and_stay_put() {
        let mut lib = Library::default();
        lib.playlists.insert("P".into(), vec![local("/a"), yt("b")]);
        lib.favorites = vec![local("/f"), yt("f")];
        lib.feedback.hidden = vec!["l:/h".into(), "y:h".into()];
        lib.feedback.hidden_artists.push("l:artist".into());
        lib.feedback.hidden_genres.push("l:genre".into());
        let v = view(&mut lib, &Docs::default());
        let pid = lib.playlist_ids["P"].clone();
        assert_eq!(v.lists[&pid].order, ["y:b"]);
        assert_eq!(ids(&v.lists[&pid].set), ["y:b"]);
        assert_eq!(ids(&v.favorites), ["y:f"]);
        assert_eq!(v.feedback.hidden.items.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["y:h"]);
        let mut merged = diff(&v, &Docs::default(), 5);
        let l = merged.lists.get_mut(&pid).unwrap();
        l.order.push("y:c".into());
        l.set.items.push(t("y:c", 6));
        apply(&merged, &mut lib);
        assert_eq!(lib.playlists["P"], vec![local("/a"), yt("b"), yt("c")]);
        assert_eq!(lib.favorites, vec![local("/f"), yt("f")]);
        assert_eq!(lib.feedback.hidden, ["l:/h", "y:h"]);
        assert_eq!(lib.feedback.hidden_artists, ["l:artist"]);
        assert_eq!(lib.feedback.hidden_genres, ["l:genre"]);
    }

    #[test]
    fn view_assigns_and_drops_playlist_ids() {
        let mut lib = Library::default();
        lib.playlists.insert("Kept".into(), vec![]);
        lib.playlists.insert("New".into(), vec![]);
        lib.playlist_ids.insert("Kept".into(), "00000000000000aa".into());
        lib.playlist_ids.insert("Deleted".into(), "00000000000000bb".into());
        lib.pinned.insert("Kept".into());
        let v = view(&mut lib, &Docs::default());
        assert_eq!(lib.playlist_ids.len(), 2);
        assert_eq!(lib.playlist_ids["Kept"], "00000000000000aa");
        assert_eq!(lib.playlist_ids["New"].len(), 16);
        assert!(v.index.items.iter().any(|e| e.id == "00000000000000aa" && e.pinned && e.name == "Kept"));
        // an id lost by an older version saving the library comes back from the snapshot
        let snapshot = Docs { index: set(vec![entry("00000000000000cc", 1, "New")], vec![]), ..Default::default() };
        lib.playlist_ids.remove("New");
        view(&mut lib, &snapshot);
        assert_eq!(lib.playlist_ids["New"], "00000000000000cc");
    }

    #[test]
    fn diff_bumps_index_and_order_changes() {
        let index = set(vec![entry("p", 1, "Gym"), entry("q", 1, "Run")], vec![]);
        let snap = lists(index, vec![("p", list(1, &["y:a", "y:b"], vec![t("y:a", 1), t("y:b", 1)]))]);
        let index = set(vec![ListEntry { pinned: true, ..entry("p", 0, "Gym") }, entry("q", 0, "Run")], vec![]);
        let v = lists(index, vec![("p", list(0, &["y:b", "y:a"], vec![t("y:b", 0), t("y:a", 0)]))]);
        let d = diff(&v, &snap, 100);
        assert_eq!(d.index.items.iter().map(|e| (e.id.as_str(), e.at)).collect::<Vec<_>>(), [("p", 100), ("q", 1)]);
        assert_eq!(d.lists["p"].order_at, 100);
        assert_eq!(ids(&d.lists["p"].set), ["y:a", "y:b"]);
        assert!(d.lists["p"].set.items.iter().all(|e| e.at == 1));
    }

    #[test]
    fn mass_removal_needs_confirm() {
        let snap = favs(set((0..21).map(|i| t(&format!("y:{i}"), 1)).collect(), vec![]));
        let local = favs(set(vec![], (0..21).map(|i| gone(&format!("y:{i}"), 9)).collect()));
        assert_eq!(removals(&snap, &local), 21);
        assert!(needs_confirm(&snap, &local));
        let snap = lists(set(vec![entry("p", 1, "Gym")], vec![]), vec![("p", list(1, &[], (0..12).map(|i| t(&format!("y:{i}"), 1)).collect()))]);
        let losing = |n: usize| {
            let mut local = snap.clone();
            let l = local.lists.get_mut("p").unwrap();
            l.set = set((n..12).map(|i| t(&format!("y:{i}"), 1)).collect(), (0..n).map(|i| gone(&format!("y:{i}"), 9)).collect());
            local
        };
        assert_eq!(removals(&snap, &losing(5)), 5);
        assert!(!needs_confirm(&snap, &losing(5)));
        assert!(needs_confirm(&snap, &losing(7)));
        // deleting the playlist removes all twelve
        let mut deleted = snap.clone();
        deleted.index = set(vec![], vec![gone("p", 9)]);
        assert_eq!(removals(&snap, &deleted), 12);
        assert!(needs_confirm(&snap, &deleted));
    }

    #[test]
    fn higher_version_is_unsupported() {
        let mut d = Docs::default();
        assert_eq!(d.put_doc("favorites", r#"{"v":2,"set":{"items":[],"gone":[]},"more":1}"#), Err(DocError::Unsupported));
        assert_eq!(d.put_doc("favorites", r#"{"v":1,"set":"#), Err(DocError::Malformed));
        assert_eq!(d.put_doc("albums", r#"{"v":1,"set":{"items":[],"gone":[]}}"#), Err(DocError::Malformed));
        assert_eq!(d.put_doc("favorites", r#"{"v":1,"set":{"items":[{"id":"y:a","at":3}],"gone":[]}}"#), Ok(()));
        assert_eq!(ids(&d.favorites), ["y:a"]);
    }

    #[test]
    fn doc_json_matches_contract() {
        let fav = TrackEntry { id: "y:abc".into(), at: 1766300000, title: "Song".into(), artist: "Band".into(), duration: Some(201.5), album: None, art: None };
        let d = favs(set(vec![fav], vec![gone("y:def", 1766300100)]));
        assert_eq!(
            d.doc_json("favorites", 1766300200).unwrap(),
            r#"{"v":1,"set":{"items":[{"id":"y:abc","at":1766300000,"title":"Song","artist":"Band","duration":201.5,"album":null,"art":null}],"gone":[{"id":"y:def","at":1766300100}]}}"#
        );
        let mut d = Docs::default();
        d.feedback.genres = set(vec![PlainEntry { id: "phonk".into(), at: 1 }], vec![]);
        d.index = set(vec![entry("0123456789abcdef", 2, "Gym")], vec![]);
        d.lists.insert("0123456789abcdef".into(), list(3, &["y:a"], vec![t("y:a", 3)]));
        assert_eq!(
            d.doc_json("feedback", 10).unwrap(),
            r#"{"v":1,"unliked":{"items":[],"gone":[]},"hidden":{"items":[],"gone":[]},"artists":{"items":[],"gone":[]},"genres":{"items":[{"id":"phonk","at":1}],"gone":[]}}"#
        );
        assert_eq!(
            d.doc_json("playlists", 10).unwrap(),
            r#"{"v":1,"set":{"items":[{"id":"0123456789abcdef","at":2,"name":"Gym","pinned":false,"cover":null}],"gone":[]}}"#
        );
        assert!(d.doc_json("playlist:0123456789abcdef", 10).unwrap().starts_with(r#"{"v":1,"order_at":3,"order":["y:a"],"set":{"items":[{"id":"y:a""#));
        assert_eq!(d.doc_json("playlist:ffffffffffffffff", 10), None);
        let mut back = Docs::default();
        for name in ["favorites", "feedback", "playlists", "playlist:0123456789abcdef"] {
            back.put_doc(name, &d.doc_json(name, 10).unwrap()).unwrap();
        }
        assert_eq!(back, d);
    }

    #[test]
    fn old_tombstones_are_dropped() {
        let d = favs(set(vec![], vec![gone("y:old", 1000), gone("y:new", 1000 + 89 * 86400)]));
        let json = d.doc_json("favorites", 1000 + 91 * 86400).unwrap();
        assert!(!json.contains("y:old") && json.contains("y:new"));
    }

    #[test]
    fn fingerprint_sees_changes() {
        let mut lib = Library::default();
        let before = fingerprint(&lib);
        lib.playlists.insert("Gym".into(), vec![yt("a")]);
        let with_list = fingerprint(&lib);
        assert_ne!(before, with_list);
        lib.feedback.hidden_genres.push("phonk".into());
        let with_genre = fingerprint(&lib);
        assert_ne!(with_list, with_genre);
        lib.plays.insert("y:a".into(), 3);
        assert_eq!(fingerprint(&lib), with_genre);
    }

    #[test]
    fn apply_follows_renames_and_deletes() {
        let mut lib = Library::default();
        lib.playlists.insert("Old".into(), vec![local("/a"), yt("b")]);
        lib.playlists.insert("Gone".into(), vec![yt("c")]);
        lib.playlist_ids.insert("Old".into(), "p".into());
        lib.playlist_ids.insert("Gone".into(), "q".into());
        let index = set(vec![ListEntry { pinned: true, cover: Some("http://c".into()), ..entry("p", 9, "New") }], vec![gone("q", 9)]);
        let m = lists(index, vec![("p", list(1, &["y:b"], vec![t("y:b", 1)]))]);
        apply(&m, &mut lib);
        assert_eq!(lib.playlists.keys().collect::<Vec<_>>(), ["New"]);
        assert_eq!(lib.playlists["New"], vec![local("/a"), yt("b")]);
        assert!(lib.pinned.contains("New"));
        assert_eq!(lib.covers["New"], "http://c");
        assert_eq!(lib.playlist_ids, BTreeMap::from([("New".to_owned(), "p".to_owned())]));
    }

    /// One sync as `cycle` will run it: returns what goes back to the relays.
    fn sync_once(lib: &mut Library, snapshot: &mut Docs, remote: &Docs, now: u64) -> Docs {
        let local = diff(&view(lib, snapshot), snapshot, now);
        let merged = merge(&local, remote);
        apply(&merged, lib);
        *snapshot = merged.clone();
        merged
    }

    #[test]
    fn two_devices_converge() {
        let (mut a, mut b) = (Library::default(), Library::default());
        a.favorites = vec![yt("a"), yt("b")];
        a.playlists.insert("Gym".into(), vec![yt("x"), local("/p")]);
        b.favorites = vec![yt("c")];
        b.playlists.insert("Gym".into(), vec![yt("y")]);
        b.playlists.insert("Run".into(), vec![yt("z")]);
        // A's "Gym" folds into B's, so A's local file has to move with it
        a.playlist_ids.insert("Gym".into(), "bbbbbbbbbbbbbbbb".into());
        b.playlist_ids.insert("Gym".into(), "aaaaaaaaaaaaaaaa".into());
        let (mut sa, mut sb) = (Docs::default(), Docs::default());
        let relay = sync_once(&mut a, &mut sa, &Docs::default(), 10);
        let relay = sync_once(&mut b, &mut sb, &relay, 20);
        let relay = sync_once(&mut a, &mut sa, &relay, 30);
        let keys = |l: &[Track]| l.iter().map(Track::key).collect::<Vec<_>>();
        let liked = |l: &Library| keys(&l.favorites).into_iter().collect::<BTreeSet<_>>();
        assert_eq!(liked(&a), liked(&b));
        assert_eq!(liked(&a).len(), 3);
        assert_eq!(a.playlist_ids, b.playlist_ids);
        assert_eq!(a.playlist_ids["Gym"], "aaaaaaaaaaaaaaaa");
        assert_eq!(keys(&b.playlists["Gym"]), ["y:y", "y:x"]);
        assert_eq!(keys(&a.playlists["Gym"]), ["y:y", "l:/p", "y:x"]);
        assert_eq!(keys(&a.playlists["Run"]), ["y:z"]);
        // a removal on one device reaches the other, and a quiet round changes nothing
        a.favorites.retain(|t| t.key() != "y:a");
        let relay = sync_once(&mut a, &mut sa, &relay, 40);
        let relay = sync_once(&mut b, &mut sb, &relay, 50);
        assert!(!b.favorites.iter().any(|t| t.key() == "y:a"));
        assert_eq!(sync_once(&mut a, &mut sa, &relay, 60), relay);
        assert_eq!(sync_once(&mut b, &mut sb, &relay, 70), relay);
    }

    #[test]
    fn joining_takes_the_profile_already_there() {
        let (mut a, mut b) = (Library::default(), Library::default());
        let (mut sa, mut sb) = (SyncState::default(), SyncState::default());
        let through = |lib: &mut Library, st: &mut SyncState, relay: &BTreeMap<String, String>, now| {
            let Cycle::Done { publish } = cycle(lib, st, relay, now, false) else { panic!("asked to confirm") };
            let mut relay = relay.clone();
            relay.extend(publish.into_iter().map(|n| (n.clone(), st.snapshot.doc_json(&n, now).unwrap())));
            relay
        };
        a.profile = Profile { name: "Sam".into(), picture: String::new() };
        b.profile = Profile { name: "Phone".into(), picture: "cGlj".into() };
        let relay = through(&mut a, &mut sa, &BTreeMap::new(), 10);
        let relay = through(&mut b, &mut sb, &relay, 20);
        let relay = through(&mut a, &mut sa, &relay, 30);
        let both = Profile { name: "Sam".into(), picture: "cGlj".into() };
        assert_eq!((&a.profile, &b.profile), (&both, &both));
        // after that the newest edit wins, also a removal
        b.profile = Profile { name: "Sam B".into(), picture: String::new() };
        let relay = through(&mut b, &mut sb, &relay, 40);
        let relay = through(&mut a, &mut sa, &relay, 50);
        assert_eq!(a.profile, b.profile);
        assert_eq!(a.profile.name, "Sam B");
        assert_eq!(through(&mut b, &mut sb, &relay, 60), relay);
    }

    #[test]
    fn videos_and_channels_travel_with_where_you_stopped() {
        let clip = |id: &str, stopped| Clip { id: id.into(), title: id.into(), length: 600.4, stopped, views: "5 views".into(), ..Default::default() };
        let channel = |id: &str| Channel { id: id.into(), name: id.into(), ..Default::default() };
        let (mut a, mut b) = (Library::default(), Library::default());
        let (mut sa, mut sb) = (SyncState::default(), SyncState::default());
        let through = |lib: &mut Library, st: &mut SyncState, relay: &BTreeMap<String, String>, now| {
            let Cycle::Done { publish } = cycle(lib, st, relay, now, false) else { panic!("asked to confirm") };
            let mut relay = relay.clone();
            relay.extend(publish.into_iter().map(|n| (n.clone(), st.snapshot.doc_json(&n, now).unwrap())));
            relay
        };
        assert!(!through(&mut a, &mut sa, &BTreeMap::new(), 5).contains_key("videos"), "nothing of YouTube, nothing to send");
        a.channels = vec![channel("c1"), channel("c2")];
        a.watched = vec![clip("v1", 100.3), clip("v2", 0.0)];
        (a.watch_later, a.liked, a.disliked) = (vec![clip("v3", 0.0)], vec![clip("v1", 0.0)], vec!["bad".into()]);
        a.feedback.hidden_channels = vec!["c9".into()];
        b.channels = vec![channel("c2"), channel("c3")];
        let relay = through(&mut a, &mut sa, &BTreeMap::new(), 10);
        let relay = through(&mut b, &mut sb, &relay, 20);
        let relay = through(&mut a, &mut sa, &relay, 30);
        let ids = |l: &[Channel]| l.iter().map(|c| c.id.clone()).collect::<BTreeSet<_>>();
        assert_eq!((ids(&a.channels), ids(&a.channels).len()), (ids(&b.channels), 3));
        assert_eq!((b.watched[0].stopped, b.watched[0].length, &b.watched[1].id), (100.0, 600.0, &"v2".to_string()));
        assert_eq!((&a.watched[0].views, a.watched[0].stopped), (&"5 views".to_string(), 100.3), "what this device knows stays");
        assert_eq!(
            (b.watch_later[0].id.as_str(), b.liked[0].id.as_str(), &b.disliked, &b.feedback.hidden_channels),
            ("v3", "v1", &a.disliked, &a.feedback.hidden_channels)
        );
        // going on with it on the other device moves the place, and the video to the top
        b.watched[1].stopped = 50.0;
        b.watched[0].stopped = 300.0;
        b.channels.retain(|c| c.id != "c1");
        let relay = through(&mut b, &mut sb, &relay, 40);
        let relay = through(&mut a, &mut sa, &relay, 50);
        assert_eq!(a.watched.iter().map(|c| c.stopped).collect::<Vec<_>>(), [300.0, 50.0]);
        assert_eq!(ids(&a.channels), ids(&b.channels));
        // an import on one device knows when a video was watched, and that it's a Short
        (b.watched[1].seen, b.watched[1].short) = (7, true);
        let relay = through(&mut b, &mut sb, &relay, 54);
        let relay = through(&mut a, &mut sa, &relay, 56);
        assert!(a.watched.iter().any(|c| c.seen == 7 && c.short && !c.views.is_empty()));
        assert_eq!(through(&mut b, &mut sb, &relay, 58), relay);
        a.watched.clear();
        let relay = through(&mut a, &mut sa, &relay, 60);
        let relay = through(&mut b, &mut sb, &relay, 70);
        assert!(b.watched.is_empty());
        assert_eq!(through(&mut a, &mut sa, &relay, 80), relay, "a quiet round changes nothing");

        // a Sonavelt from before YouTube mode saved the library: what it left out isn't a removal
        let mut old = Library { videos_dropped: true, ..Default::default() };
        restore_dropped(&mut old, &sa.snapshot);
        assert_eq!((ids(&old.channels), old.watch_later.len()), (ids(&a.channels), 1));
    }

    #[test]
    fn a_sync_brings_new_picks_when_it_brings_taste() {
        let song = |id: &str| Track { source: Source::YouTube(id.into()), title: id.into(), artist: String::new(), duration: None, art: None, album: None };
        let mut lib = Library { recent: vec![song("a")], ..Default::default() };
        let before = Taste::of(&lib);
        assert!(!before.wants_new_picks(&Taste::of(&lib), true));
        lib.recent.insert(0, song("b"));
        assert!(!before.wants_new_picks(&Taste::of(&lib), false));
        assert!(before.wants_new_picks(&Taste::of(&lib), true));
        lib.recent.extend(["c", "d", "e", "f"].map(song));
        assert!(before.wants_new_picks(&Taste::of(&lib), false));
        let before = Taste::of(&lib);
        lib.favorites.push(song("a"));
        assert!(before.wants_new_picks(&Taste::of(&lib), false));
    }

    #[test]
    fn an_older_version_cannot_wipe_the_profile() {
        let dir = std::env::temp_dir().join(format!("sonavelt-dropped-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("library.json");
        let reopen = |json: &serde_json::Value, st: &SyncState| {
            std::fs::write(&file, json.to_string()).unwrap();
            let mut lib = Library::load_from(&file);
            restore_dropped(&mut lib, &st.snapshot);
            lib
        };
        let sam = Profile { name: "Sam".into(), picture: "cGlj".into() };
        let mut lib = Library { profile: sam.clone(), ..Default::default() };
        let mut st = SyncState { last_full: 10, ..Default::default() };
        cycle(&mut lib, &mut st, &BTreeMap::new(), 10, false);
        let relay = BTreeMap::from([("profile".to_string(), st.snapshot.doc_json("profile", 10).unwrap())]);

        // 0.7.0 saves the library without the field
        let mut old = serde_json::to_value(&lib).unwrap();
        old.as_object_mut().unwrap().remove("profile");
        let mut lib = reopen(&old, &st);
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &relay, 20, false) else { panic!("asked to confirm") };
        assert_eq!(lib.profile, sam);
        assert!(!publish.contains(&"profile".to_string()));

        // one you emptied yourself is in the file, and still goes everywhere
        lib.profile = Profile::default();
        let mut lib = reopen(&serde_json::to_value(&lib).unwrap(), &st);
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &relay, 30, false) else { panic!("asked to confirm") };
        assert_eq!((&lib.profile, publish.contains(&"profile".to_string())), (&Profile::default(), true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn history_follows_the_newest_play() {
        let song = |id: &str| Track { source: Source::YouTube(id.into()), title: id.into(), artist: String::new(), duration: None, art: None, album: None };
        let file = Track { source: Source::Local("/f".into()), ..song("f") };
        let ids = |l: &Library| l.recent.iter().map(Track::key).collect::<Vec<_>>().join(" ");
        let (mut a, mut b) = (Library::default(), Library::default());
        let (mut sa, mut sb) = (SyncState { last_full: 10, ..Default::default() }, SyncState { last_full: 10, ..Default::default() });
        let through = |lib: &mut Library, st: &mut SyncState, relay: &BTreeMap<String, String>, now: u64| {
            let Cycle::Done { publish } = cycle(lib, st, relay, now, false) else { panic!("asked to confirm") };
            let mut relay = relay.clone();
            relay.extend(publish.iter().map(|n| (n.clone(), st.snapshot.doc_json(n, now).unwrap())));
            relay
        };
        // histories from before they synced interleave; a file stays where it was
        a.recent = vec![song("a1"), file.clone(), song("a2")];
        b.recent = vec![song("b1"), song("b2")];
        let relay = through(&mut a, &mut sa, &BTreeMap::new(), 1000);
        let relay = through(&mut b, &mut sb, &relay, 1010);
        let relay = through(&mut a, &mut sa, &relay, 1020);
        assert_eq!((ids(&a), ids(&b)), ("y:a1 l:/f y:b1 y:a2 y:b2".into(), "y:a1 y:b1 y:a2 y:b2".into()));
        // two plays between syncs keep their order, one of them a replay
        b.recent = [song("b2"), song("new")].into_iter().chain(b.recent.into_iter().filter(|t| t.title != "b2")).collect();
        let relay = through(&mut b, &mut sb, &relay, 2000);
        let relay = through(&mut a, &mut sa, &relay, 2010);
        assert_eq!(ids(&b), "y:b2 y:new y:a1 y:b1 y:a2");
        assert_eq!(ids(&a), "y:b2 l:/f y:new y:a1 y:b1 y:a2");
        // removed on one device, played again on the other since: the play stays, the other removal goes everywhere
        a.recent.retain(|t| t.title != "new" && t.title != "a1");
        b.recent.retain(|t| t.title != "new");
        b.recent.insert(0, song("new"));
        let relay = through(&mut b, &mut sb, &relay, 3000);
        let relay = through(&mut a, &mut sa, &relay, 3010);
        let relay = through(&mut b, &mut sb, &relay, 3020);
        assert_eq!(ids(&b), "y:new y:b2 y:b1 y:a2");
        assert_eq!(through(&mut a, &mut sa, &relay, 3030), relay, "settled");
        // the oldest fall off everywhere, without a trace that grows
        b.recent = (0..60).map(|i| song(&format!("n{i:02}"))).chain(b.recent).take(RECENT).collect();
        let relay = through(&mut b, &mut sb, &relay, 4000);
        let relay = through(&mut a, &mut sa, &relay, 4010);
        assert_eq!((a.recent.len(), &a.recent[0].title), (RECENT + 1, &"n00".to_string()));
        assert_eq!(through(&mut b, &mut sb, &relay, 4020), relay);
        assert!(sa.snapshot.recent.gone.len() <= RECENT);
    }

    #[test]
    fn a_newer_profile_is_left_alone() {
        let mut lib = Library::default();
        lib.profile.name = "Sam".into();
        let mut st = SyncState { last_full: 10, ..Default::default() };
        let mut relay = BTreeMap::from([("profile".to_string(), r#"{"v":2}"#.to_string())]);
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &relay, 10, false) else { panic!("asked to confirm") };
        assert!(st.unsupported && !publish.contains(&"profile".to_string()));
        assert_eq!((lib.profile.name.as_str(), &st.snapshot.profile), ("Sam", &ProfileDoc::default()));
        // once it can be read, the one already there wins as on any join
        relay.insert("profile".into(), r#"{"v":1,"name":{"value":"Alex","at":5}}"#.into());
        cycle(&mut lib, &mut st, &relay, 20, false);
        assert_eq!(lib.profile.name, "Alex");
    }

    #[test]
    fn fixture_merge_cases() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!("sync_fixture.json")).unwrap();
        let now = fixture["now"].as_u64().unwrap();
        let docs = |v: &serde_json::Value| {
            let mut d = Docs::default();
            for (name, doc) in v.as_object().unwrap() {
                d.put_doc(name, &doc.to_string()).unwrap();
            }
            d
        };
        for case in fixture["merge"].as_array().unwrap() {
            let (local, remote) = (docs(&case["local"]), docs(&case["remote"]));
            let merged = merge(&local, &remote);
            assert_eq!(merged, merge(&remote, &local), "{}", case["name"]);
            for (name, want) in case["expected"].as_object().unwrap() {
                let got: serde_json::Value = serde_json::from_str(&merged.doc_json(name, now).unwrap()).unwrap();
                assert_eq!(&got, want, "{} {name}", case["name"]);
            }
        }
    }

    #[test]
    fn fixture_cycle_cases() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!("sync_fixture.json")).unwrap();
        let now = fixture["now"].as_u64().unwrap();
        for case in fixture["cycle"].as_array().unwrap() {
            let mut snapshot = Docs::default();
            for (name, doc) in case["snapshot"].as_object().unwrap() {
                snapshot.put_doc(name, &doc.to_string()).unwrap();
            }
            let remote = case["remote"].as_object().unwrap().iter().map(|(name, doc)| (name.clone(), doc.to_string())).collect();
            // the library as the snapshot left it
            let mut lib = Library::default();
            apply(&snapshot, &mut lib);
            let mut st = SyncState { snapshot: snapshot.clone(), last_full: now, ..Default::default() };
            let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, now, false) else { panic!("asked to confirm") };
            let want: Vec<&str> = case["publish"].as_array().unwrap().iter().map(|n| n.as_str().unwrap()).collect();
            assert_eq!(publish, want, "{}", case["name"]);
            assert!(st.unsupported);
            assert_eq!(st.snapshot.lists, snapshot.lists);
        }
    }

    /// A folder for one test, removed when it ends.
    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(name: &str) -> TempDir {
        let d = std::env::temp_dir().join(format!("sonavelt-sync-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
    fn state() -> SyncState {
        SyncState {
            nsec: crate::relay::Identity::generate().nsec(),
            relays: vec!["wss://a.example/x?y=1".into(), "wss://b.example".into()],
            ..Default::default()
        }
    }

    #[test]
    fn pair_uri_roundtrip() {
        let s = state();
        let uri = s.pair_uri();
        assert!(uri.starts_with("sonavelt-sync:nsec1"));
        assert!(!uri[14..].contains("wss://"));
        assert_eq!(parse_pair(&format!("  {uri}\n")), Ok((s.nsec, s.relays)));
    }

    #[test]
    fn bare_nsec_gets_default_relays() {
        let n = crate::relay::Identity::generate().nsec();
        let (k, r) = parse_pair(&format!(" {n} ")).unwrap();
        assert_eq!(k, n);
        assert_eq!(r, crate::relay::DEFAULT_RELAYS.to_vec());
    }

    #[test]
    fn pair_keeps_only_wss_relays() {
        let n = crate::relay::Identity::generate().nsec();
        let (_, r) = parse_pair(&format!("sonavelt-sync:{n}?relay=ws%3A%2F%2Fa&relay=https%3A%2F%2Fb&relay=wss%3A%2F%2Fok.example")).unwrap();
        assert_eq!(r, vec!["wss://ok.example".to_string()]);
        let (_, r) = parse_pair(&format!("sonavelt-sync:{n}?relay=ws%3A%2F%2Fa")).unwrap();
        assert_eq!(r, crate::relay::DEFAULT_RELAYS.to_vec());
    }

    #[test]
    fn pasted_relays_are_capped_and_cleaned() {
        let n = crate::relay::Identity::generate().nsec();
        let mut q = String::new();
        for i in 0..12 {
            q.push_str(&format!("&relay=wss%3A%2F%2Fr{i}.example"));
        }
        q.push_str(&format!("&relay=wss%3A%2F%2F{}", "a".repeat(300)));
        let (_, r) = parse_pair(&format!("{n}?{q}")).unwrap();
        assert_eq!(r.len(), 8);
        let (_, r) = parse_pair(&format!("{n}?relay=wss%3A%2F%2Fa%20b&relay=wss%3A%2F%2Fa%0Ab&relay=wss%3A%2F%2F{}", "a".repeat(300))).unwrap();
        assert_eq!(r, crate::relay::DEFAULT_RELAYS.to_vec());
        assert_eq!(pct_decode("%+1%41"), "%+1A");
    }

    #[test]
    fn typed_relays_keep_wss_lines_once() {
        let text = "  wss://a.example \nhttps://b.example\n\nwss://a.example\nws://c.example\nwss://\nwss://d e\nwss://f.example";
        assert_eq!(relay_lines(text), ["wss://a.example", "wss://f.example"]);
        let many: String = (0..12).map(|i| format!("wss://r{i}.example\n")).collect();
        assert_eq!(relay_lines(&many).len(), 8);
        assert!(relay_lines("relay.damus.io\n").is_empty());
    }

    #[test]
    fn bad_pair_text_errors() {
        for bad in ["hello", "", "sonavelt-sync:", "sonavelt-sync:nsec1abc?relay=wss%3A%2F%2Fa", "%", "é?relay=%zz"] {
            assert!(parse_pair(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn state_saves_loads_and_forgets() {
        let dir = temp_dir("state");
        let p = dir.0.join("sync.json");
        assert_eq!(SyncState::load_from(&p), Ok(None));
        let mut s = state();
        s.last_sync = 7;
        s.save_to(&p).unwrap();
        assert_eq!(SyncState::load_from(&p), Ok(Some(s)));
        SyncState::forget_at(&p).unwrap();
        assert!(!p.exists());
        // already gone is not an error
        SyncState::forget_at(&p).unwrap();
        // a path that is a folder can't be removed as a file
        let folder = temp_dir("state-dir");
        let dir = folder.0.join("sync.json");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(SyncState::forget_at(&dir).is_err());
    }

    #[test]
    fn unreadable_state_is_kept_aside_not_overwritten() {
        let dir = temp_dir("state-bad");
        let p = dir.0.join("sync.json");
        std::fs::write(&p, "not json").unwrap();
        assert!(SyncState::load_from(&p).is_err());
        assert!(!p.exists());
        assert_eq!(std::fs::read_to_string(dir.0.join("sync.unreadable.json")).unwrap(), "not json");
        // a new key saved after that leaves the old copy where it is
        state().save_to(&p).unwrap();
        assert!(matches!(SyncState::load_from(&p), Ok(Some(_))));
        assert_eq!(std::fs::read_to_string(dir.0.join("sync.unreadable.json")).unwrap(), "not json");
    }

    #[test]
    fn join_asks_only_when_it_replaces_a_key() {
        assert_eq!(join_action(None, "a"), Join::New);
        assert_eq!(join_action(Some("a"), "a"), Join::Same);
        assert_eq!(join_action(Some("a"), "b"), Join::Replace);
    }

    #[test]
    fn debug_hides_the_key() {
        let s = state();
        assert!(!format!("{s:?}").contains(&s.nsec));
    }

    #[cfg(unix)]
    #[test]
    fn save_reports_errors() {
        let d = temp_dir("err");
        std::fs::write(d.0.join("file"), "x").unwrap();
        assert!(state().save_to(&d.0.join("file").join("sync.json")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn state_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("mode");
        let p = dir.0.join("sync.json");
        state().save_to(&p).unwrap();
        state().save_to(&p).unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn library_json_has_no_key() {
        let dir = temp_dir("lib");
        let s = state();
        s.save_to(&dir.0.join("sync.json")).unwrap();
        use nostr::nips::nip19::FromBech32;
        let hex = nostr::key::SecretKey::from_bech32(&s.nsec).unwrap().to_secret_hex();
        let lib = Library::default();
        let backup = dir.0.join("backup.json");
        lib.backup_to(&backup).unwrap();
        for text in [serde_json::to_string(&lib).unwrap(), std::fs::read_to_string(&backup).unwrap()] {
            assert!(!text.contains("nsec") && !text.contains(&s.nsec) && !text.contains(&hex));
        }
    }

    const NOW: u64 = 1_766_300_000;

    /// What the relays would hold after publishing every doc in `docs`.
    fn relays(docs: &Docs) -> BTreeMap<String, String> {
        let names = ["favorites", "feedback", "playlists"].map(String::from).into_iter().chain(docs.lists.keys().map(|p| format!("playlist:{p}")));
        names.filter_map(|n| Some((n.clone(), docs.doc_json(&n, NOW)?))).collect()
    }
    /// A library synced once with nothing on the relays, and the relays as that sync left them.
    fn synced(lib: &mut Library) -> (SyncState, BTreeMap<String, String>) {
        let mut st = SyncState { last_full: NOW, ..Default::default() };
        assert!(matches!(cycle(lib, &mut st, &BTreeMap::new(), NOW, false), Cycle::Done { .. }));
        let remote = relays(&st.snapshot);
        (st, remote)
    }
    fn keys(list: &[Track]) -> Vec<String> {
        list.iter().map(Track::key).collect()
    }

    #[test]
    fn cycle_keeps_change_made_during_fetch() {
        let mut lib = Library { favorites: vec![yt("a")], ..Default::default() };
        let (mut st, remote) = synced(&mut lib);
        // the fetch was under way when this song was liked
        lib.favorites.insert(0, yt("b"));
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, NOW + 10, false) else { panic!("asked to confirm") };
        assert_eq!(keys(&lib.favorites), ["y:b", "y:a"]);
        assert_eq!(publish, ["favorites"]);
    }

    #[test]
    fn cycle_asks_before_mass_removal() {
        let mut lib = Library { favorites: (0..30).map(|i| yt(&format!("s{i}"))).collect(), ..Default::default() };
        let (mut st, remote) = synced(&mut lib);
        lib.favorites.clear();
        let before = st.clone();
        assert!(matches!(cycle(&mut lib, &mut st, &remote, NOW + 10, false), Cycle::Confirm(30)));
        assert!(lib.favorites.is_empty());
        assert_eq!(st, before);
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, NOW + 10, true) else { panic!("asked again") };
        assert!(lib.favorites.is_empty());
        assert_eq!(publish, ["favorites"]);
    }

    #[test]
    fn re_add_beats_a_removal_from_a_clock_that_is_ahead() {
        let mut lib = Library { favorites: vec![yt("x")], ..Default::default() };
        let mut theirs = Docs::default();
        theirs.favorites.gone.push(gone("y:x", NOW + 1000));
        let remote = BTreeMap::from([("favorites".to_string(), theirs.doc_json("favorites", NOW).unwrap())]);
        let mut st = SyncState { last_full: NOW, ..Default::default() };
        assert!(matches!(cycle(&mut lib, &mut st, &remote, NOW, false), Cycle::Done { .. }));
        assert_eq!(keys(&lib.favorites), ["y:x"]);
        assert!(st.snapshot.favorites.items[0].at > NOW + 1000);
    }

    #[test]
    fn saved_place_resets_when_another_device_played_last() {
        let mut docs = Docs::default();
        docs.recent.items = vec![t("y:b", 5)];
        let mut lib = Library { resume: 120.0, recent: vec![yt("a")], ..Default::default() };
        apply(&docs, &mut lib);
        assert_eq!(keys(&lib.recent), ["y:b"]);
        assert_eq!(lib.resume, 0.0);
        let mut lib = Library { resume: 120.0, recent: vec![yt("b")], ..Default::default() };
        apply(&docs, &mut lib);
        assert_eq!(lib.resume, 120.0);
    }

    #[test]
    fn confirm_counts_only_songs() {
        let mut lib = Library { favorites: (0..3).map(|i| yt(&format!("s{i}"))).collect(), ..Default::default() };
        lib.playlists.insert("Gym".into(), (0..4).map(|i| yt(&format!("g{i}"))).collect());
        lib.playlists.insert("Run".into(), (0..12).map(|i| yt(&format!("r{i}"))).collect());
        let fb = &mut lib.feedback;
        fb.hidden_artists = (0..40).map(|i| format!("artist {i}")).collect();
        fb.hidden_genres = (0..40).map(|i| format!("genre {i}")).collect();
        fb.hidden = (0..40).map(|i| format!("y:h{i}")).collect();
        fb.unliked = (0..40).map(|i| yt(&format!("u{i}"))).collect();
        let (mut st, remote) = synced(&mut lib);
        // 160 feedback removals: no songs leave a list, so no question
        lib.feedback = Default::default();
        let Cycle::Done { .. } = cycle(&mut lib, &mut st, &remote, NOW + 10, false) else { panic!("asked about feedback") };
        // 1 liked song, 1 song of Gym, all 12 of the deleted Run: 14 songs, and Run lost more than half
        lib.favorites.pop();
        lib.playlists.get_mut("Gym").unwrap().pop();
        lib.playlists.remove("Run");
        lib.feedback.hidden_genres.push("phonk".into());
        assert!(matches!(cycle(&mut lib, &mut st, &remote, NOW + 20, false), Cycle::Confirm(14)));
    }

    #[test]
    fn keep_removed_brings_songs_back() {
        let mut lib = Library { favorites: (0..30).map(|i| yt(&format!("s{i}"))).collect(), ..Default::default() };
        lib.playlists.insert("Gym".into(), vec![yt("g")]);
        let (mut st, remote) = synced(&mut lib);
        lib.favorites.truncate(2);
        lib.favorites.push(yt("new"));
        lib.playlists.clear();
        keep_removed(&mut lib, &st.snapshot, NOW + 10);
        assert_eq!(lib.favorites.len(), 31);
        assert_eq!(keys(&lib.playlists["Gym"]), ["y:g"]);
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, NOW + 10, false) else { panic!("asked to confirm") };
        assert_eq!(publish, ["favorites"]);
        assert!(st.snapshot.favorites.gone.is_empty() && st.snapshot.index.gone.is_empty());
    }

    #[test]
    fn cycle_never_runs_on_failed_load() {
        let mut lib = Library { favorites: vec![yt("a")], load_failed: true, ..Default::default() };
        let mut st = SyncState { last_full: NOW, ..Default::default() };
        let remote = relays(&favs(set(vec![t("y:b", NOW)], vec![])));
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, NOW, false) else { panic!("asked to confirm") };
        assert!(publish.is_empty());
        assert_eq!(keys(&lib.favorites), ["y:a"]);
        assert!(lib.playlist_ids.is_empty());
        assert_eq!(st, SyncState { last_full: NOW, ..Default::default() });
    }

    #[test]
    fn restore_resets_snapshot() {
        let mut lib = Library { favorites: vec![yt("a"), yt("b"), yt("c")], ..Default::default() };
        let (_, remote) = synced(&mut lib);
        // a backup from before "b" and "c" were liked, with the snapshot reset as Restore backup does
        let mut lib = Library { favorites: vec![yt("a")], ..Default::default() };
        let mut st = SyncState { last_full: NOW, ..Default::default() };
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, NOW + 10, false) else { panic!("asked to confirm") };
        let mut got = keys(&lib.favorites);
        got.sort();
        assert_eq!(got, ["y:a", "y:b", "y:c"]);
        assert!(st.snapshot.favorites.gone.is_empty());
        assert!(!publish.contains(&"feedback".to_string()));
    }

    #[test]
    fn cycle_publishes_when_remote_differs_even_if_snapshot_matches() {
        let mut lib = Library { favorites: vec![yt("a")], ..Default::default() };
        let (mut st, mut remote) = synced(&mut lib);
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, NOW + 10, false) else { panic!("asked to confirm") };
        assert!(publish.is_empty(), "nothing changed, nothing goes out");
        // a relay lost the doc, another holds an older one
        remote.remove("favorites");
        remote.insert("feedback".into(), Docs::default().doc_json("feedback", NOW).unwrap().replace("\"unliked\"", "\"x\""));
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, NOW + 20, false) else { panic!("asked to confirm") };
        assert_eq!(publish, ["favorites"]);
        let same = relays(&st.snapshot);
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &same, NOW + 8 * 86400, false) else { panic!("asked to confirm") };
        assert_eq!(publish, ["favorites", "feedback", "playlists"], "every doc once a week");
    }

    #[test]
    fn cycle_skips_unsupported_doc() {
        let mut lib = Library { favorites: vec![yt("a")], ..Default::default() };
        let (mut st, mut remote) = synced(&mut lib);
        let newer = relays(&favs(set(vec![t("y:b", NOW)], vec![])))["favorites"].replace("\"v\":1", "\"v\":2");
        remote.insert("favorites".into(), newer);
        remote.insert("feedback".into(), "{not json".into());
        lib.favorites.push(yt("c"));
        lib.feedback.hidden_genres.push("phonk".into());
        let Cycle::Done { publish } = cycle(&mut lib, &mut st, &remote, NOW + 10, false) else { panic!("asked to confirm") };
        assert!(st.unsupported);
        assert!(publish.is_empty(), "never written over a newer or unreadable doc: {publish:?}");
        assert_eq!(keys(&lib.favorites), ["y:a", "y:c"]);
    }
}
