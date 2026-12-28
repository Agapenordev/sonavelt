//! YouTube the way its website shows it, signed out: searching for videos, and what a video's page says.
//! All functions block; call them from a worker thread.

use crate::sources;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::ops::Range;

/// A video in a list.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Clip {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub channel_id: String,
    pub avatar: Option<String>,
    /// As YouTube words them: "6.3M views", "7 years ago"
    pub views: String,
    pub age: String,
    pub length: f64,
    /// When it came out, in seconds since 1970; 0 when only `age` says
    #[serde(skip_serializing_if = "is_zero")]
    pub published: u64,
    /// Where you stopped watching, in seconds
    #[serde(skip_serializing_if = "is_nothing")]
    pub stopped: f64,
    /// When you watched it last, in seconds since 1970; 0 when that isn't known
    #[serde(skip_serializing_if = "is_zero")]
    pub seen: u64,
    /// YouTube says it's a Short
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub short: bool,
    /// It's live as it was listed. Not saved: by the next start it may be over
    #[serde(skip)]
    pub live: bool,
}

pub fn is_zero(n: &u64) -> bool {
    *n == 0
}
fn is_nothing(n: &f64) -> bool {
    *n == 0.0
}

impl Clip {
    /// How old it is at `now`, in words.
    pub fn aged(&self, now: u64) -> String {
        if self.published == 0 { self.age.clone() } else { ago(now.saturating_sub(self.published)) }
    }

    /// A Short, by its mark, its length or what its title says: not every list marks them.
    pub fn is_short(&self) -> bool {
        self.short || self.length > 0.0 && self.length <= 60.0 || self.title.to_lowercase().contains("#short")
    }
}

/// Seconds as YouTube says them: "3 hours ago".
fn ago(secs: u64) -> String {
    let (n, unit) = match secs {
        0..60 => return "just now".into(),
        60..3600 => (secs / 60, "minute"),
        3600..86400 => (secs / 3600, "hour"),
        86400..604_800 => (secs / 86400, "day"),
        604_800..2_592_000 => (secs / 604_800, "week"),
        2_592_000..31_536_000 => (secs / 2_592_000, "month"),
        _ => (secs / 31_536_000, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// About how many seconds "3 hours ago" is.
fn since(age: &str) -> Option<u64> {
    let mut words = age.split_whitespace().skip_while(|w| w.parse::<u64>().is_err());
    let n: u64 = words.next()?.parse().ok()?;
    let units = [("second", 1), ("minute", 60), ("hour", 3600), ("day", 86400), ("week", 604_800), ("month", 2_592_000), ("year", 31_536_000)];
    let unit = words.next()?;
    units.iter().find(|(name, _)| unit.trim_end_matches('s') == *name).map(|(_, secs)| n * secs)
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    /// As YouTube words them: "@name", "4.86M subscribers"
    #[serde(skip)]
    pub handle: String,
    #[serde(skip)]
    pub subscribers: String,
}

/// Videos found, and what to ask for the ones after them.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub clips: Vec<Clip>,
    pub more: Option<String>,
    /// Channels a search found
    pub channels: Vec<Channel>,
    /// The orders a channel's videos come in, and what to ask for each
    pub orders: Vec<(String, String)>,
}

/// The parts of a channel's page. Its Shorts are left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Home,
    Videos,
    Playlists,
    Posts,
}

/// A channel's page: who it is, and what its Home shows.
#[derive(Clone, Debug, Default)]
pub struct ChannelPage {
    pub channel: Channel,
    pub verified: bool,
    pub banner: Option<String>,
    pub about: String,
    /// "257 videos"
    pub count: String,
    /// The first of its links, and "and 3 more links"
    pub link: Option<(String, String)>,
    pub links: String,
    /// What to ask for all it says about itself
    pub more: Option<String>,
    /// The parts it has besides Home, and what to ask for each
    pub tabs: Vec<(Tab, String)>,
    pub shelves: Vec<Shelf>,
}

/// A line on a channel's Home, or everything on one of its other parts.
#[derive(Clone, Debug, Default)]
pub struct Shelf {
    pub title: String,
    pub clips: Vec<Clip>,
    pub sets: Vec<Set>,
    pub posts: Vec<Post>,
    pub more: Option<String>,
}

/// A playlist as a channel shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Set {
    pub id: String,
    pub name: String,
    /// "11 videos"
    pub count: String,
    pub cover: Option<String>,
}

/// Something a channel wrote.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Post {
    pub id: String,
    pub text: String,
    pub links: Vec<(Range<usize>, Link)>,
    pub age: String,
    pub likes: String,
    /// Its pictures, and how wide each is for its height
    pub pictures: Vec<(String, f32)>,
    pub clip: Option<Clip>,
    /// What a poll lets you choose from
    pub choices: Vec<String>,
}

/// All a channel says about itself.
#[derive(Clone, Debug, Default)]
pub struct About {
    pub text: String,
    /// What each link is called, how it reads and where it leads
    pub links: Vec<(String, String, String)>,
    pub address: String,
    /// "Joined Feb 12, 2015"
    pub joined: String,
    pub views: String,
    pub country: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comment {
    pub id: String,
    pub author: String,
    pub channel_id: String,
    pub avatar: Option<String>,
    pub text: String,
    /// Links in the text, by the characters they cover
    pub links: Vec<(Range<usize>, Link)>,
    pub age: String,
    pub likes: String,
    /// "3 replies", and what to ask for them
    pub replies: Option<(String, String)>,
    pub pinned: bool,
    /// By the video's own channel
    pub creator: bool,
    /// The channel gave it a heart
    pub heart: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Comments {
    /// "946"; empty when YouTube doesn't say
    pub count: String,
    pub list: Vec<Comment>,
    pub more: Option<String>,
    /// Top and Newest, and what to ask for each
    pub orders: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub start: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// Seconds into this video
    Time(f64),
    Video(String),
    Channel(String),
    Web(String),
}

/// What a video's page says about it.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub title: String,
    pub views: String,
    pub date: String,
    pub likes: String,
    pub channel: String,
    pub channel_id: String,
    pub avatar: Option<String>,
    pub subscribers: String,
    pub description: String,
    /// Links in the description, by the characters they cover
    pub links: Vec<(Range<usize>, Link)>,
    pub related: Vec<Clip>,
    pub chapters: Vec<Chapter>,
    /// What to ask for the comments; none when they're turned off
    pub comments: Option<String>,
}

/// Search for channels only.
const CHANNELS_ONLY: &str = "EgIQAg==";
/// A channel's playlists.
const PLAYLISTS_TAB: &str = "EglwbGF5bGlzdHPyBgQKAkIA";
/// Search for videos only, from the last month.
const NEW_VIDEOS: &str = "EgQIBBAB";
/// A channel's videos, newest first.
const VIDEOS_TAB: &str = "EgZ2aWRlb3PyBgQKAjoA";
/// A search among a channel's videos.
const SEARCH_TAB: &str = "EgZzZWFyY2jyBgQKAloA";

/// A search on YouTube Music for albums, EPs and singles.
const MUSIC_ALBUMS: &str = "EgWKAQIYAWoQEAMQBBAJEAoQBRAREBAQFQ==";

/// A search on YouTube Music for songs: no videos, covers or uploads by others.
const MUSIC_SONGS: &str = "EgWKAQIIAWoQEAMQBBAJEAoQBRAREBAQFQ==";

/// What the home page can show instead of videos picked for you.
pub const TOPICS: [&str; 12] = ["Gaming", "News", "Documentary", "Science", "Technology", "Comedy", "Sports", "Cooking", "Nature", "Travel", "Cars", "Podcast"];

fn ask(endpoint: &str, body: Value) -> Result<Value, String> {
    ask_site("www", "WEB", "2.20261201.00.00", endpoint, body)
}

fn ask_site(site: &str, client: &str, version: &str, endpoint: &str, mut body: Value) -> Result<Value, String> {
    body["context"] = json!({ "client": { "clientName": client, "clientVersion": version, "hl": "en" } });
    sources::PLAYER
        .post(&format!("https://{site}.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false"))
        .timeout(std::time::Duration::from_secs(12))
        .send_json(body)
        .map_err(|e| {
            if matches!(e, ureq::Error::Status(403 | 429, _)) {
                sources::refused();
            }
            "Couldn't reach YouTube"
        })?
        .into_json()
        .map_err(|_| "YouTube's answer couldn't be read".into())
}

/// What a video can have, and its place in YouTube's filter.
pub const FEATURES: [(&str, u8); 7] = [("Live", 8), ("4K", 14), ("HD", 4), ("HDR", 25), ("Subtitles", 5), ("Creative Commons", 6), ("360°", 15)];
pub const DATES: [&str; 5] = ["Any time", "Today", "This week", "This month", "This year"];
pub const LENGTHS: [&str; 5] = ["Any length", "Under 3 min", "3 to 20 min", "Over 20 min", "Over an hour"];

/// Which videos a search is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Filter {
    /// The place in `DATES` and in `LENGTHS`
    pub date: usize,
    pub length: usize,
    /// The most viewed first, not the closest
    pub popular: bool,
    /// A bit for each of `FEATURES`
    pub features: u8,
    /// Without what you watched
    pub unwatched: bool,
}

impl Filter {
    /// As YouTube takes it: a small protobuf in base64.
    fn params(&self) -> String {
        use base64::Engine as _;
        let mut own = vec![];
        if self.date > 0 {
            own.extend([0x08, self.date as u8 + 1]);
        }
        own.extend([0x10, 1]);
        if self.length > 0 {
            own.extend([0x18, [4, 5, 2, 2][self.length - 1]]);
        }
        for (_, (_, field)) in FEATURES.into_iter().enumerate().filter(|(i, _)| self.features >> i & 1 == 1) {
            let key = (field as u16) << 3;
            // a number over 127 takes two bytes
            if key < 128 { own.extend([key as u8, 1]) } else { own.extend([(key & 127) as u8 | 128, (key >> 7) as u8, 1]) }
        }
        let mut all = if self.popular { vec![0x08, 3] } else { vec![] };
        all.extend([0x12, own.len() as u8]);
        all.extend(own);
        base64::engine::general_purpose::STANDARD.encode(all)
    }

    /// The part YouTube doesn't do itself.
    fn fits(&self, c: &Clip) -> bool {
        self.length != 4 || c.length >= 3600.0
    }
}

pub fn search(query: &str, filter: Filter) -> Result<Found, String> {
    let videos = || ask("search", json!({ "query": query, "params": filter.params() })).map(|a| fitting(found(&a), filter));
    if filter != Filter::default() {
        return videos().map(|f| Found { channels: vec![], ..f });
    }
    let q = query.to_owned();
    let ask_channels = std::thread::spawn(move || {
        // a search for everything says whether a channel is meant; then there are more like it
        let of = |body| ask("search", body).map(|a| found(&a).channels).unwrap_or_default();
        let meant = of(json!({ "query": q }));
        let more = if meant.is_empty() { vec![] } else { of(json!({ "query": q, "params": CHANNELS_ONLY })) };
        // the ones after it only when somebody watches them
        let known = |c: &Channel| c.subscribers.contains(['K', 'M', 'B']);
        let mut seen = std::collections::HashSet::new();
        meant.into_iter().chain(more.into_iter().filter(known)).filter(|c| seen.insert(c.id.clone())).take(12).collect()
    });
    let videos = videos();
    let channels = ask_channels.join().unwrap_or_default();
    videos.map(|f| Found { channels, ..f })
}

/// The results after the ones that came with `more`.
pub fn search_more(more: &str, filter: Filter) -> Result<Found, String> {
    ask("search", json!({ "continuation": more })).map(|a| fitting(found(&a), filter))
}

/// Only what the filter lets through, from a few pages further on when that's next to nothing.
fn fitting(mut f: Found, filter: Filter) -> Found {
    let all = f.clips.len();
    f.clips.retain(|c| filter.fits(c));
    let mut pages = 0;
    while f.clips.len() < all.min(6) && pages < 4 {
        let Some(next) = f.more.as_ref().and_then(|m| ask("search", json!({ "continuation": m })).ok()).map(|a| found(&a)) else { break };
        f.clips.extend(next.clips.into_iter().filter(|c| filter.fits(c)));
        f.more = next.more;
        pages += 1;
    }
    f.clips = unique(f.clips.into_iter());
    f
}

/// What's new and popular on a topic.
pub fn topic(name: &str) -> Result<Found, String> {
    ask("search", json!({ "query": name, "params": NEW_VIDEOS })).map(|a| found(&a))
}

/// Videos for the home page: `own` (new ones from your channels) among those related to the `seeds`, or a little of
/// several topics when there are none. YouTube makes no home page for someone signed out. `close` says how much of a
/// channel you watch, up to 1.
pub fn feed(seeds: &[String], own: Vec<Clip>, close: &HashMap<String, f64>) -> Result<Found, String> {
    let ask: Vec<_> = if seeds.is_empty() {
        TOPICS.iter().take(5).map(|t| std::thread::spawn(|| topic(t).map(|f| f.clips))).collect()
    } else {
        seeds.iter().cloned().map(|id| std::thread::spawn(move || page(&id).map(|p| p.related))).collect()
    };
    let mut lists: Vec<_> = ask.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(String::new()))).collect();
    if let Some(Err(e)) = lists.first().filter(|_| own.is_empty() && lists.iter().all(Result::is_err)) {
        return Err(e.clone());
    }
    // it goes on from more of what you watched: see `App::find_videos`
    let related = lists.drain(..).flatten().collect();
    Ok(Found { clips: blend(own, related, close), more: Some("feed".into()), ..Default::default() })
}

/// How far down the videos beside one of yours are still about the same: after that YouTube fills up with what's popular.
const NEAR: usize = 12;

/// One list of several: first what YouTube puts high beside your videos, beside more than one of them, or by channels you
/// watch, with one of your channels' new videos in every two. Every video once, no channel twice in nine, and no Shorts.
fn blend(own: Vec<Clip>, mut related: Vec<Vec<Clip>>, close: &HashMap<String, f64>) -> Vec<Clip> {
    for l in &mut related {
        let mut i = 0;
        l.retain(|c| {
            i += 1;
            !c.is_short() && (i <= NEAR || close.contains_key(&c.channel_id))
        });
    }
    let mut score: HashMap<String, f64> = HashMap::new();
    for (i, c) in related.iter().flat_map(|l| l.iter().enumerate()) {
        *score.entry(c.id.clone()).or_insert_with(|| 0.15 * close.get(&c.channel_id).unwrap_or(&0.0)) += 1.0 / (4.0 + i as f64);
    }
    let own = unique(own.into_iter());
    let mut picks = unique(related.into_iter().flatten().filter(|c| !own.iter().any(|o| o.id == c.id)));
    picks.sort_by(|a, b| score[&b.id].total_cmp(&score[&a.id]));
    let (mut own, mut out) = (own, Vec::<Clip>::new());
    loop {
        let apart = |c: &Clip| c.channel_id.is_empty() || out.iter().rev().take(8).all(|o| o.channel_id != c.channel_id);
        let order = if out.len().is_multiple_of(2) { [&mut own, &mut picks] } else { [&mut picks, &mut own] };
        let Some(c) = order.into_iter().find_map(|l| l.iter().position(apart).map(|i| l.remove(i))) else { break };
        out.push(c);
    }
    // all that's left is by the same few: only to fill the page
    let short = 24usize.saturating_sub(out.len());
    out.extend(picks.into_iter().chain(own).take(short));
    out
}

/// How many disliked a video, by the estimate of Return YouTube Dislike: YouTube itself no longer says.
pub fn dislikes(id: &str) -> Option<String> {
    let url = format!("https://returnyoutubedislikeapi.com/votes?videoId={id}");
    let answer: Value = sources::WEB.get(&url).timeout(std::time::Duration::from_secs(10)).call().ok()?.into_json().ok()?;
    answer["dislikes"].as_u64().map(short)
}

pub fn page(id: &str) -> Result<Page, String> {
    parse_page(&ask("next", json!({ "videoId": id }))?, id).ok_or_else(|| "This video isn't available".into())
}

pub fn channel(id: &str) -> Result<ChannelPage, String> {
    parse_channel(&ask("browse", json!({ "browseId": id }))?, id).ok_or_else(|| "This channel isn't available".into())
}

/// A channel's videos, newest first.
pub fn videos_of(id: &str) -> Result<Found, String> {
    let answer = ask("browse", json!({ "browseId": id, "params": VIDEOS_TAB }))?;
    let (of, _) = whose(&answer, id).ok_or("This channel isn't available")?;
    let tab = under(&answer, "richGridRenderer").into_iter().next().unwrap_or(&Value::Null);
    let order = |c: &&Value| Some((words(&json!({ "simpleText": c["text"] })), under(c, "token").first()?.as_str()?.to_owned()));
    Ok(Found { orders: under(&tab["header"], "chipViewModel").iter().filter_map(order).collect(), ..uploads(tab, &of) })
}

/// A channel's videos about `words`.
pub fn search_in(id: &str, words: &str) -> Result<Found, String> {
    let answer = ask("browse", json!({ "browseId": id, "params": SEARCH_TAB, "query": words }))?;
    let mut found = found(&answer["contents"]);
    found.clips.retain(|c| !c.is_short());
    Ok(found)
}

/// One of the other parts of a channel's page, or more of it: `of` is what the page or the part said to ask for.
pub fn part_of(channel: &Channel, of: &str, further: bool) -> Result<Shelf, String> {
    let answer = ask("browse", if further { json!({ "continuation": of }) } else { json!({ "browseId": channel.id, "params": of }) })?;
    // the head of the page has more to ask for too
    let list = if answer["contents"].is_object() { &answer["contents"] } else { &answer };
    Ok(Shelf { more: next(list), ..shelf(list, channel) })
}

pub fn about(more: &str) -> Result<About, String> {
    parse_about(&ask("browse", json!({ "continuation": more }))?).ok_or_else(|| "YouTube's answer couldn't be read".into())
}

/// A channel's videos in another order, or the ones after those already there.
pub fn channel_more(token: &str, of: &Channel) -> Result<Found, String> {
    ask("browse", json!({ "continuation": token })).map(|a| uploads(&a, of))
}

pub fn comments(token: &str, id: &str) -> Result<Comments, String> {
    ask("next", json!({ "continuation": token })).map(|a| parse_comments(&a, id))
}

/// A channel's newest long videos with the times they came out, from the feed YouTube keeps for readers. Without lengths.
pub fn newest(channel_id: &str) -> Result<Vec<Clip>, String> {
    let list = channel_id.strip_prefix("UC").ok_or("Not a channel")?;
    let url = format!("https://www.youtube.com/feeds/videos.xml?playlist_id=UULF{list}");
    match sources::PLAYER.get(&url).timeout(std::time::Duration::from_secs(12)).call() {
        Ok(r) => Ok(parse_feed(&r.into_string().map_err(|_| "YouTube's answer couldn't be read")?)),
        // no long videos at all
        Err(ureq::Error::Status(404, _)) => Ok(vec![]),
        Err(_) => Err("Couldn't reach YouTube".into()),
    }
}

/// `newest` from the channel's own page, for when the feeds are down. When they came out is only about right.
pub fn latest(channel_id: &str, now: u64) -> Result<Vec<Clip>, String> {
    let dated = |c: Clip| Clip { published: since(&c.age).map_or(0, |s| now.saturating_sub(s)), ..c };
    Ok(videos_of(channel_id)?.clips.into_iter().take(15).map(dated).collect())
}

/// What up to 50 videos are called, whose they are and how long: YouTube makes a playlist of any videos you name, and a
/// playlist says that of each. Those that are gone are left out. `None` when YouTube didn't answer.
pub fn named(ids: &[String]) -> Option<Vec<Clip>> {
    let url = format!("https://www.youtube.com/watch_videos?video_ids={}", ids.join(","));
    let answer = ureq::AgentBuilder::new().redirects(0).build().get(&url).timeout(std::time::Duration::from_secs(12)).call().ok()?;
    let to = answer.header("location").filter(|to| to.contains("/watch?v="))?;
    let Some(list) = to.split(['?', '&']).find_map(|p| p.strip_prefix("list=")) else {
        // one id that never was a video spoils the whole list
        let (a, b) = ids.split_at(ids.len() / 2);
        return if a.is_empty() { Some(vec![]) } else { Some([named(a)?, named(b)?].concat()) };
    };
    let answer = ask("browse", json!({ "browseId": format!("VL{list}") })).ok()?;
    Some(listed(&answer))
}

fn listed(answer: &Value) -> Vec<Clip> {
    unique(under(answer, "lockupViewModel").into_iter().filter_map(from_lockup))
}

/// A public playlist's name and all its videos, a hundred at a time.
pub fn playlist(id: &str) -> Result<(String, Vec<Clip>), String> {
    let gone = || "This playlist is private or gone".to_owned();
    let mut answer = ask("browse", json!({ "browseId": format!("VL{id}") })).map_err(|_| gone())?;
    let name = answer["metadata"]["playlistMetadataRenderer"]["title"].as_str().map(crate::library::plain_text).ok_or_else(gone)?;
    let mut clips = listed(&answer);
    while let Some(more) = next(&answer).filter(|_| clips.len() < 5000) {
        answer = ask("browse", json!({ "continuation": more }))?;
        let before = clips.len();
        clips = unique(clips.into_iter().chain(listed(&answer)));
        if clips.len() == before {
            break;
        }
    }
    Ok((name, clips))
}

/// A release YouTube Music knows, and the playlist its songs are in.
#[derive(Debug, PartialEq)]
pub struct Release {
    pub title: String,
    pub artist: String,
    /// "Album", "EP" or "Single"
    pub kind: String,
    pub year: String,
    pub list: String,
}

/// The releases YouTube Music finds for these words, best first.
pub fn releases(words: &str) -> Result<Vec<Release>, String> {
    let answer = ask_site("music", "WEB_REMIX", "1.20261201.01.00", "search", json!({ "query": words, "params": MUSIC_ALBUMS }))?;
    Ok(under(&answer, "musicResponsiveListItemRenderer").into_iter().filter_map(release).collect())
}

fn column(row: &Value, i: usize) -> String {
    words(&row["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"])
}

/// A song on YouTube Music.
#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub length: f64,
}

/// The songs YouTube Music finds for these words, twenty at a time, and what to ask for the next ones with.
pub fn songs(words: &str, more: Option<&str>) -> Result<(Vec<Song>, Option<String>), String> {
    let ask = more.map_or_else(|| json!({ "query": words, "params": MUSIC_SONGS }), |m| json!({ "continuation": m }));
    let answer = ask_site("music", "WEB_REMIX", "1.20261201.01.00", "search", ask)?;
    let more = under(&answer, "nextContinuationData").iter().find_map(|c| c["continuation"].as_str()).map(str::to_owned);
    Ok((under(&answer, "musicResponsiveListItemRenderer").into_iter().filter_map(song).collect(), more))
}

/// How long songs are, by id, a hundred in one question. One that's gone spoils the answer for all it's asked with, so
/// those are asked again in halves, for a while.
pub fn lengths(ids: &[String]) -> Vec<(String, f64)> {
    let mut found = vec![];
    let mut left = vec![ids];
    for _ in 0..24 {
        let Some(part) = left.pop() else { break };
        match ask_site("music", "WEB_REMIX", "1.20261201.01.00", "music/get_queue", json!({ "videoIds": part })) {
            Ok(answer) => found.extend(queue_lengths(&answer)),
            Err(_) if sources::refused_lately() => break,
            Err(_) if part.len() > 1 => {
                let (a, b) = part.split_at(part.len() / 2);
                left.extend([b, a]);
            }
            Err(_) => {}
        }
    }
    found
}

fn queue_lengths(answer: &Value) -> Vec<(String, f64)> {
    let songs = under(answer, "playlistPanelVideoRenderer");
    songs.iter().filter_map(|s| Some((s["videoId"].as_str()?.to_owned(), seconds(s["lengthText"]["runs"][0]["text"].as_str()?)?))).collect()
}

fn song(row: &Value) -> Option<Song> {
    let id = row["playlistItemData"]["videoId"].as_str()?.to_owned();
    let about = column(row, 1);
    let mut parts: Vec<&str> = about.split(" • ").collect();
    let length = seconds(parts.pop()?)?;
    let artist = parts.first()?.to_string();
    let album = parts.get(1).map(|a| a.to_string());
    Some(Song { id, title: column(row, 0), artist, album, length })
}

fn release(row: &Value) -> Option<Release> {
    let about = column(row, 1);
    let mut parts: Vec<&str> = about.split(" • ").collect();
    let year = parts.pop_if(|y| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit())).unwrap_or_default().to_owned();
    let [kind, artist] = parts[..] else { return None };
    let list = under(row, "playlistId").into_iter().filter_map(Value::as_str).find(|l| l.starts_with("OLAK5uy_"))?;
    Some(Release { title: column(row, 0), artist: artist.into(), kind: kind.into(), year, list: list.into() })
}

/// The address of the channel a pasted link or "@name" is of.
pub fn channel_link(link: &str) -> Option<String> {
    let link = link.trim();
    let path = if link.starts_with('@') { link } else { link.split_once("youtube.com/").filter(|_| link.starts_with("http"))?.1 };
    let mut parts = path.split(['/', '?', '#']).filter(|p| !p.is_empty());
    let (kind, name) = (parts.next()?, parts.next());
    let own = match (kind, name) {
        ("channel" | "c" | "user", Some(name)) => format!("{kind}/{name}"),
        _ if kind.len() > 1 && kind.starts_with('@') => kind.to_owned(),
        _ => return None,
    };
    (!own.contains(char::is_whitespace)).then(|| format!("https://www.youtube.com/{own}"))
}

/// All public playlists of a channel by its address, with their videos.
pub fn playlists_of(channel: &str) -> Result<Vec<(String, Vec<Clip>)>, String> {
    let found = ask("navigation/resolve_url", json!({ "url": channel })).map_err(|_| "This channel isn't available")?;
    let id = under(&found, "browseId").into_iter().filter_map(Value::as_str).find(|id| is_channel(id)).ok_or("This channel isn't available")?.to_owned();
    let mut answer = ask("browse", json!({ "browseId": id, "params": PLAYLISTS_TAB }))?;
    let mut ids: Vec<String> = vec![];
    loop {
        // the head of the page has more to ask for too, but of the channel's description
        let list = if answer["contents"].is_object() { &answer["contents"] } else { &answer };
        let before = ids.len();
        for l in under(list, "lockupViewModel") {
            let id = l["contentId"].as_str().filter(|id| l["contentType"] == "LOCKUP_CONTENT_TYPE_PLAYLIST" && id.starts_with("PL"));
            ids.extend(id.filter(|id| !ids.iter().any(|i| i == id)).map(str::to_owned));
        }
        let Some(more) = next(list).filter(|_| ids.len() > before && ids.len() < 200) else { break };
        answer = ask("browse", json!({ "continuation": more }))?;
    }
    if ids.is_empty() {
        return Err("This channel has no public playlists".into());
    }
    let mut lists = vec![];
    for some in ids.chunks(4) {
        let asked: Vec<_> = some.iter().cloned().map(|id| std::thread::spawn(move || playlist(&id))).collect();
        lists.extend(asked.into_iter().filter_map(|t| t.join().ok()?.ok()).filter(|(_, clips)| !clips.is_empty()));
    }
    if lists.is_empty() { Err("Couldn't reach YouTube".into()) } else { Ok(lists) }
}

/// The playlist a pasted link leads to, unless it leads to a video in one.
pub fn playlist_id(link: &str) -> Option<String> {
    let link = link.trim();
    let id = link.split_once("youtube.com/playlist?")?.1.split(['&', '#']).find_map(|p| p.strip_prefix("list="))?;
    (link.starts_with("http") && id.len() > 10 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))).then(|| id.to_owned())
}

/// The video a pasted YouTube link leads to.
pub fn video_id(link: &str) -> Option<String> {
    let rest = link.trim().strip_prefix("https://").or_else(|| link.trim().strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let id = match host.trim_start_matches("www.").trim_start_matches("m.") {
        "youtu.be" => path,
        "youtube.com" | "music.youtube.com" => ["shorts/", "embed/", "live/"]
            .iter()
            .find_map(|kind| path.strip_prefix(kind))
            .or_else(|| path.strip_prefix("watch?")?.split('&').find_map(|p| p.strip_prefix("v=")))?,
        _ => return None,
    };
    let id = id.split(['?', '&', '#', '/']).next()?;
    is_id(id).then(|| id.to_owned())
}

pub fn is_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Every value under `key`, however deep: YouTube moves its lists around more often than it renames what's in them.
fn all<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(o) => {
            for (k, v) in o {
                if k == key {
                    out.push(v);
                }
                all(v, key, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|v| all(v, key, out)),
        _ => {}
    }
}

fn under<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut out = vec![];
    all(v, key, &mut out);
    out
}

/// Text in any of the three ways YouTube writes it.
fn words(v: &Value) -> String {
    let runs = || v["runs"].as_array().map(|r| r.iter().filter_map(|r| r["text"].as_str()).collect::<String>());
    let s = v["simpleText"].as_str().or(v["content"].as_str()).map(str::to_owned).or_else(runs).unwrap_or_default();
    crate::library::plain_text(&s).trim().to_owned()
}

/// "1:02:03" in seconds. Anything else, like "LIVE", isn't a length.
fn seconds(s: &str) -> Option<f64> {
    s.split(':').try_fold(0.0, |sum, part| Some(sum * 60.0 + part.trim().parse::<u32>().ok()? as f64)).filter(|s| *s > 0.0)
}

fn picture(sources: &Value) -> Option<String> {
    let largest = sources.as_array()?.iter().max_by_key(|s| s["width"].as_u64().unwrap_or(0))?["url"].as_str()?;
    if largest.starts_with("//") {
        return Some(format!("https:{largest}"));
    }
    largest.starts_with("https://").then(|| largest.to_owned())
}

fn channel_id(v: &Value) -> String {
    under(v, "browseId").into_iter().filter_map(Value::as_str).find(|id| id.starts_with("UC")).unwrap_or_default().to_owned()
}

fn found(answer: &Value) -> Found {
    let clips = unique(under(answer, "videoRenderer").into_iter().filter_map(from_search));
    Found { clips, more: next(answer), channels: under(answer, "channelRenderer").into_iter().filter_map(from_channel).collect(), orders: vec![] }
}

/// What to ask for the rest of a list.
fn next(v: &Value) -> Option<String> {
    under(v, "continuationItemRenderer").iter().find_map(|c| c["continuationEndpoint"]["continuationCommand"]["token"].as_str()).map(str::to_owned)
}

pub fn is_channel(id: &str) -> bool {
    id.len() == 24 && id.starts_with("UC") && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn from_channel(v: &Value) -> Option<Channel> {
    let (a, b) = (words(&v["subscriberCountText"]), words(&v["videoCountText"]));
    // YouTube puts the handle where the subscribers belong, and those where the videos do
    let (handle, subscribers) = if a.starts_with('@') { (a, b) } else { (String::new(), a) };
    Some(Channel {
        id: v["channelId"].as_str().filter(|id| is_channel(id))?.to_owned(),
        name: words(&v["title"]),
        avatar: picture(&v["thumbnail"]["thumbnails"]),
        handle,
        subscribers,
    })
}

/// A list on a channel's own page, which doesn't say whose the videos are.
fn uploads(answer: &Value, of: &Channel) -> Found {
    let own = |c: Clip| Clip { channel: of.name.clone(), channel_id: of.id.clone(), avatar: of.avatar.clone(), ..c };
    Found { clips: unique(under(answer, "lockupViewModel").into_iter().filter_map(from_lockup).map(own)), more: next(answer), ..Default::default() }
}

/// Whose page an answer is, and how many videos they have.
fn whose(answer: &Value, id: &str) -> Option<(Channel, String)> {
    let meta = &answer["metadata"]["channelMetadataRenderer"];
    let header = &answer["header"]["pageHeaderRenderer"];
    let mut channel = Channel {
        id: id.to_owned(),
        name: words(&json!({ "simpleText": meta["title"].as_str()? })),
        avatar: picture(&meta["avatar"]["thumbnails"]),
        ..Default::default()
    };
    let mut count = String::new();
    for text in under(header, "metadataParts").into_iter().filter_map(Value::as_array).flatten().map(|p| words(&p["text"])) {
        if text.starts_with('@') {
            channel.handle = text;
        } else if text.contains(" subscriber") {
            channel.subscribers = text;
        } else if text.contains(" video") {
            count = text;
        }
    }
    Some((channel, count))
}

fn parse_channel(answer: &Value, id: &str) -> Option<ChannelPage> {
    let (channel, count) = whose(answer, id)?;
    let header = &answer["header"]["pageHeaderRenderer"]["content"]["pageHeaderViewModel"];
    let first = &header["attribution"]["attributionViewModel"];
    let tabs = under(answer, "tabRenderer").into_iter().filter_map(|t| {
        let tab = match t["title"].as_str()? {
            "Videos" => Tab::Videos,
            "Playlists" => Tab::Playlists,
            "Posts" => Tab::Posts,
            _ => return None,
        };
        Some((tab, t["endpoint"]["browseEndpoint"]["params"].as_str()?.to_owned()))
    });
    let shelves = under(&answer["contents"], "shelfRenderer").into_iter().map(|s| Shelf { title: words(&s["title"]), ..shelf(s, &channel) });
    Some(ChannelPage {
        verified: under(&header["title"], "imageName").iter().any(|i| i.as_str().is_some_and(|i| i.starts_with("CHECK_CIRCLE"))),
        banner: under(header, "imageBannerViewModel").first().and_then(|b| picture(&b["image"]["sources"])),
        about: answer["metadata"]["channelMetadataRenderer"]["description"].as_str().unwrap_or_default().trim().to_owned(),
        count,
        link: described(&first["text"], "").1.into_iter().find_map(|(_, l)| if let Link::Web(to) = l { Some((words(&first["text"]), to)) } else { None }),
        links: words(&first["suffix"]),
        more: under(header, "continuationCommand").iter().find_map(|c| c["token"].as_str()).map(str::to_owned),
        tabs: tabs.collect(),
        // those of Shorts, members and other channels come out empty
        shelves: shelves.filter(|s| !s.clips.is_empty() || !s.sets.is_empty() || !s.posts.is_empty()).collect(),
        channel,
    })
}

/// The videos, playlists and posts in a part of a channel's page.
fn shelf(v: &Value, of: &Channel) -> Shelf {
    let lockups = under(v, "lockupViewModel");
    // videos made with others say whose they are
    let own = |c: Clip| if c.channel.is_empty() { Clip { channel: of.name.clone(), channel_id: of.id.clone(), ..c } } else { c };
    let set = |l: &&Value| {
        let count = under(&l["contentImage"], "thumbnailBadgeViewModel").iter().filter_map(|b| b["text"].as_str()).find(|t| t.contains(" video"));
        Some(Set {
            id: l["contentId"].as_str().filter(|id| id.starts_with("PL") && l["contentType"] == "LOCKUP_CONTENT_TYPE_PLAYLIST")?.to_owned(),
            name: words(&l["metadata"]["lockupMetadataViewModel"]["title"]),
            count: count.unwrap_or_default().to_owned(),
            cover: under(&l["contentImage"], "sources").into_iter().find_map(picture),
        })
    };
    let posts = [under(v, "backstagePostRenderer"), under(v, "postRenderer")].concat();
    Shelf {
        clips: unique(lockups.iter().filter_map(|l| from_lockup(l)).filter(|c| !c.is_short()).map(own)),
        sets: lockups.iter().filter_map(set).collect(),
        posts: posts.into_iter().filter_map(from_post).collect(),
        ..Default::default()
    }
}

fn from_post(v: &Value) -> Option<Post> {
    let (mut text, mut links) = (String::new(), vec![]);
    for run in v["contentText"]["runs"].as_array().into_iter().flatten() {
        // marks for the order of reading, which have no picture
        let part: String = run["text"].as_str()?.chars().filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}')).collect();
        let to = &run["navigationEndpoint"];
        let link = if let Some(id) = to["watchEndpoint"]["videoId"].as_str() {
            Some(Link::Video(id.to_owned()))
        } else if let Some(id) = to["browseEndpoint"]["browseId"].as_str().filter(|id| is_channel(id)) {
            Some(Link::Channel(id.to_owned()))
        } else {
            to["urlEndpoint"]["url"].as_str().and_then(outside).map(Link::Web)
        };
        let from = text.chars().count();
        text += &part;
        links.extend(link.map(|l| (from..text.chars().count(), l)));
    }
    let with = &v["backstageAttachment"];
    let wide = |s: &Value| {
        let best = s.as_array()?.iter().max_by_key(|s| s["width"].as_u64().unwrap_or(0))?;
        Some((picture(s)?, best["width"].as_f64()? as f32 / best["height"].as_f64().filter(|h| *h > 0.0)? as f32))
    };
    Some(Post {
        id: v["postId"].as_str()?.to_owned(),
        text,
        links,
        age: words(&v["publishedTimeText"]),
        likes: words(&v["voteCount"]),
        pictures: under(with, "backstageImageRenderer").iter().filter_map(|i| wide(&i["image"]["thumbnails"])).collect(),
        clip: from_search(&with["videoRenderer"]),
        choices: under(with, "choices").into_iter().filter_map(Value::as_array).flatten().map(|c| words(&c["text"])).collect(),
    })
}

fn parse_about(answer: &Value) -> Option<About> {
    let a = under(answer, "aboutChannelViewModel").into_iter().next()?;
    let link = |l: &Value| {
        let l = &l["channelExternalLinkViewModel"];
        let to = under(&l["link"], "urlEndpoint").first().and_then(|e| outside(e["url"].as_str()?));
        let reads = words(&l["link"]);
        Some((words(&l["title"]), reads.clone(), to.or_else(|| (!reads.is_empty()).then(|| format!("https://{reads}")))?))
    };
    let said = |key: &str| a[key].as_str().unwrap_or_default().to_owned();
    Some(About {
        text: said("description").trim().to_owned(),
        links: a["links"].as_array().into_iter().flatten().filter_map(link).collect(),
        address: said("displayCanonicalChannelUrl"),
        joined: words(&a["joinedDateText"]),
        views: said("viewCountText"),
        country: said("country"),
    })
}

fn parse_comments(answer: &Value, id: &str) -> Comments {
    let header = under(answer, "commentsHeaderRenderer").into_iter().next().unwrap_or(&Value::Null);
    let count: String = words(&header["countText"]).chars().take_while(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | 'K' | 'M')).collect();
    let orders = under(header, "subMenuItems").into_iter().filter_map(Value::as_array).flatten();
    let bodies: HashMap<&str, &Value> =
        under(answer, "commentEntityPayload").into_iter().filter_map(|c| Some((c["properties"]["commentId"].as_str()?, c))).collect();
    let hearts: Vec<&str> = under(answer, "engagementToolbarStateEntityPayload")
        .into_iter()
        .filter(|s| s["heartState"] == "TOOLBAR_HEART_STATE_HEARTED")
        .filter_map(|s| s["key"].as_str())
        .collect();
    let mut list = vec![];
    // the replies to a comment come without the thread around them
    let threads = under(answer, "commentThreadRenderer");
    let views = if threads.is_empty() { under(answer, "commentViewModel") } else { threads };
    for t in views {
        let view = under(t, "commentViewModel").into_iter().find(|v| v["commentId"].is_string()).unwrap_or(t);
        let Some(body) = view["commentId"].as_str().and_then(|id| bodies.get(id)) else { continue };
        let (props, author, bar) = (&body["properties"], &body["author"], &body["toolbar"]);
        let replies = &t["replies"]["commentRepliesRenderer"];
        let (text, links) = described(&props["content"], id);
        list.push(Comment {
            id: props["commentId"].as_str().unwrap_or_default().to_owned(),
            author: author["displayName"].as_str().unwrap_or_default().to_owned(),
            channel_id: author["channelId"].as_str().unwrap_or_default().to_owned(),
            avatar: author["avatarThumbnailUrl"].as_str().filter(|u| u.starts_with("https://")).map(str::to_owned),
            text: crate::library::plain_text(&text),
            links,
            age: props["publishedTime"].as_str().unwrap_or_default().to_owned(),
            likes: bar["likeCountNotliked"].as_str().unwrap_or_default().trim().to_owned(),
            replies: next(replies).map(|t| (words(&replies["viewReplies"]["buttonRenderer"]["text"]), t)),
            pinned: view["pinnedText"].is_string(),
            creator: author["isCreator"] == true,
            heart: view["toolbarStateKey"].as_str().is_some_and(|k| hearts.contains(&k)),
        });
    }
    // the threads carry the way to their replies: only what stands after them leads on
    let after = under(answer, "continuationItems").into_iter().filter_map(Value::as_array).filter_map(|items| items.last()).find_map(|last| {
        let last = &last["continuationItemRenderer"];
        let token = last["continuationEndpoint"]["continuationCommand"]["token"].as_str();
        token.or(last["button"]["buttonRenderer"]["command"]["continuationCommand"]["token"].as_str())
    });
    Comments {
        count,
        list,
        more: after.map(str::to_owned),
        orders: orders
            .filter_map(|o| Some((o["title"].as_str()?.to_owned(), o["serviceEndpoint"]["continuationCommand"]["token"].as_str()?.to_owned())))
            .collect(),
    }
}

/// Undo the escapes of XML.
pub fn entities(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&")
}

/// The videos in a channel's feed.
fn parse_feed(xml: &str) -> Vec<Clip> {
    let plain = |s: &str| crate::library::plain_text(&entities(s));
    let read = |entry: &str| {
        let tag = |name: &str| Some(entry.split_once(&format!("<{name}>"))?.1.split_once("</")?.0.trim().to_owned());
        let views = entry.split_once("<media:statistics views=\"").and_then(|(_, v)| v.split_once('"')?.0.parse().ok());
        Some(Clip {
            id: tag("yt:videoId").filter(|id| is_id(id))?,
            title: plain(&tag("title")?),
            channel: plain(&tag("name").unwrap_or_default()),
            channel_id: tag("yt:channelId").filter(|id| is_channel(id))?,
            views: views.map(|n| format!("{} view{}", short(n), if n == 1 { "" } else { "s" })).unwrap_or_default(),
            published: crate::when::unix_time(&tag("published")?)?,
            ..Default::default()
        })
    };
    xml.split("<entry>").skip(1).filter_map(read).collect()
}

/// 1234567 as "1.2M".
fn short(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..10_000 => format!("{:.1}K", (n / 100) as f64 / 10.0).replace(".0", ""),
        10_000..1_000_000 => format!("{}K", n / 1000),
        1_000_000..10_000_000 => format!("{:.1}M", (n / 100_000) as f64 / 10.0).replace(".0", ""),
        10_000_000..1_000_000_000 => format!("{}M", n / 1_000_000),
        _ => format!("{:.1}B", (n / 100_000_000) as f64 / 10.0).replace(".0", ""),
    }
}

/// "1,848,951,425 views" as lists word it: "1.8B views".
pub fn brief(views: &str) -> String {
    match views.split_once(' ').and_then(|(n, what)| Some((n.replace(',', "").parse().ok()?, what))) {
        Some((n, what)) => format!("{} {what}", short(n)),
        None => views.to_owned(),
    }
}

fn unique(clips: impl Iterator<Item = Clip>) -> Vec<Clip> {
    let mut seen = std::collections::HashSet::new();
    clips.filter(|c| seen.insert(c.id.clone())).collect()
}

/// A search result. One without a length that isn't live hasn't begun yet, and is left out.
fn from_search(v: &Value) -> Option<Clip> {
    let live = v["badges"].as_array().is_some_and(|b| b.iter().any(|b| b["metadataBadgeRenderer"]["style"] == "BADGE_STYLE_TYPE_LIVE_NOW"));
    Some(Clip {
        id: v["videoId"].as_str().filter(|id| is_id(id))?.to_owned(),
        title: words(&v["title"]),
        channel: words(&v["ownerText"]),
        channel_id: channel_id(&v["ownerText"]),
        avatar: picture(&v["channelThumbnailSupportedRenderers"]["channelThumbnailWithLinkRenderer"]["thumbnail"]["thumbnails"]),
        views: words(&v["shortViewCountText"]),
        age: words(&v["publishedTimeText"]),
        length: if live { 0.0 } else { seconds(&words(&v["lengthText"]))? },
        live,
        ..Default::default()
    })
}

/// A related video, or one in any of YouTube's newer lists.
fn from_lockup(v: &Value) -> Option<Clip> {
    if v["contentType"] != "LOCKUP_CONTENT_TYPE_VIDEO" {
        return None;
    }
    let badges = under(&v["contentImage"], "thumbnailBadgeViewModel");
    let live = badges.iter().any(|b| b["badgeStyle"] == "THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE");
    let length = if live { 0.0 } else { badges.iter().find_map(|b| seconds(b["text"].as_str()?))? };
    let meta = &v["metadata"]["lockupMetadataViewModel"];
    let mut clip = Clip {
        id: v["contentId"].as_str().filter(|id| is_id(id))?.to_owned(),
        title: words(&meta["title"]),
        channel_id: channel_id(meta),
        avatar: under(&meta["image"], "sources").first().and_then(|s| picture(s)),
        length,
        live,
        // the still of a Short has bars at its sides, and its address says so
        short: under(&v["contentImage"], "url").iter().filter_map(|u| u.as_str()).any(|u| u.contains("sqp=-oaymwF")),
        ..Default::default()
    };
    for part in under(&meta["metadata"], "metadataParts").into_iter().filter_map(Value::as_array).flatten() {
        let text = words(&part["text"]);
        let label = part["accessibilityLabel"].as_str().unwrap_or(&text).to_owned();
        if label.ends_with(" ago") {
            clip.age = label;
        } else if live && text.ends_with(" watching") {
            clip.views = text;
        } else if label.contains(" view") || text.contains(" view") {
            clip.views = if text.contains(" view") { text } else { format!("{text} views") };
        } else if clip.channel.is_empty() {
            clip.channel = text;
        }
    }
    Some(clip)
}

fn parse_page(answer: &Value, id: &str) -> Option<Page> {
    let main = under(answer, "videoPrimaryInfoRenderer").into_iter().next()?;
    let side = under(answer, "videoSecondaryInfoRenderer").into_iter().next()?;
    let owner = maker(&side["owner"]["videoOwnerRenderer"]);
    let likes = under(main, "likeButtonViewModel").iter().flat_map(|b| under(b, "title")).filter_map(Value::as_str).next().unwrap_or_default();
    let (description, links) = described(&side["attributedDescription"], id);
    let related = &answer["contents"]["twoColumnWatchNextResults"]["secondaryResults"];
    let chapter = |c: &Value| Some(Chapter { title: words(&c["title"]), start: c["timeRangeStartMillis"].as_f64()? / 1000.0 });
    // the ones the channel wrote before those YouTube made up
    let mut lists: Vec<&Value> = under(answer, "markersMap").into_iter().filter_map(Value::as_array).flatten().collect();
    lists.sort_by_key(|l| l["key"] != "DESCRIPTION_CHAPTERS");
    let chapters =
        lists.iter().filter_map(|l| l["value"]["chapters"].as_array()).map(|l| l.iter().filter_map(|c| chapter(&c["chapterRenderer"])).collect::<Vec<_>>());
    let comments = under(answer, "itemSectionRenderer").into_iter().find(|s| s["sectionIdentifier"] == "comment-item-section").and_then(next);
    Some(Page {
        title: words(&main["title"]),
        views: words(&main["viewCount"]["videoViewCountRenderer"]["viewCount"]),
        date: words(&main["dateText"]),
        // "Like" stands there when the count is hidden
        likes: if likes.starts_with(|c: char| c.is_ascii_digit()) { likes.to_owned() } else { String::new() },
        channel: owner.name,
        channel_id: owner.id,
        avatar: owner.avatar,
        subscribers: owner.subscribers,
        description,
        links,
        related: unique(under(related, "lockupViewModel").into_iter().filter_map(from_lockup).filter(|c| c.id != id)),
        chapters: { chapters }.find(|c| c.len() > 1).unwrap_or_default(),
        comments,
    })
}

/// Whose a video is; the first of them when several channels made it together.
fn maker(v: &Value) -> Channel {
    let channel = |name: &Value, avatar: &Value, subscribers| Channel {
        id: channel_id(v),
        name: words(name),
        avatar: picture(avatar),
        subscribers,
        ..Default::default()
    };
    let Some(first) = under(v, "listItemViewModel").into_iter().next() else {
        return channel(&v["title"], &v["thumbnail"]["thumbnails"], words(&v["subscriberCountText"]));
    };
    // "@name • 12M subscribers", with marks for the direction of the text around each
    let subtitle = words(&first["subtitle"]).replace(|c| matches!(c, '\u{200e}' | '\u{200f}' | '\u{2066}'..='\u{2069}'), "");
    let subscribers = subtitle.split('•').map(str::trim).find(|p| p.contains(" subscriber")).unwrap_or_default().to_owned();
    channel(&first["title"], &first["leadingAccessory"]["avatarViewModel"]["image"]["sources"], subscribers)
}

/// A description or a comment, and its links. YouTube counts their places in UTF-16 units; here they're characters.
fn described(v: &Value, id: &str) -> (String, Vec<(Range<usize>, Link)>) {
    let text = v["content"].as_str().unwrap_or_default();
    let units: Vec<usize> = text.chars().enumerate().flat_map(|(i, c)| std::iter::repeat_n(i, c.len_utf16())).chain([text.chars().count()]).collect();
    let links = v["commandRuns"].as_array().map(Vec::as_slice).unwrap_or_default();
    let links = links.iter().filter_map(|run| {
        let from = run["startIndex"].as_u64()? as usize;
        let to = from + run["length"].as_u64()? as usize;
        let command = &run["onTap"]["innertubeCommand"];
        let watch = &command["watchEndpoint"];
        let link = match watch["videoId"].as_str() {
            Some(v) if v == id => Link::Time(watch["startTimeSeconds"].as_f64().unwrap_or(0.0)),
            Some(v) if is_id(v) => Link::Video(v.to_owned()),
            _ => Link::Web(outside(command["urlEndpoint"]["url"].as_str()?)?),
        };
        Some((*units.get(from)?..*units.get(to)?, link))
    });
    (text.to_owned(), links.collect())
}

/// Where a link leads, without passing through YouTube's redirect page.
fn outside(url: &str) -> Option<String> {
    let target = match url.split_once("/redirect?") {
        Some((_, query)) => decode(query.split('&').find_map(|p| p.strip_prefix("q="))?)?,
        None => url.to_owned(),
    };
    (target.starts_with("https://") || target.starts_with("http://")).then_some(target)
}

/// Undo percent-encoding.
fn decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => (char::from(bytes.next()?).to_digit(16)? * 16 + char::from(bytes.next()?).to_digit(16)?) as u8,
            b'+' => b' ',
            b => b,
        });
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_from_a_music_search() {
        let row = |about: &str| {
            let text = |t: &str| json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": t }] } } });
            json!({ "playlistItemData": { "videoId": "F9gJGtiG6oI" }, "flexColumns": [text("Summertime Sadness"), text(about), text("2.3B plays")] })
        };
        let s = song(&row("Lana Del Rey • Born To Die • 4:25")).unwrap();
        assert_eq!((s.artist.as_str(), s.album.as_deref(), s.length), ("Lana Del Rey", Some("Born To Die"), 265.0));
        assert_eq!(song(&row("Lana Del Rey • 4:25")).unwrap().album, None);
        assert_eq!(song(&row("Lana Del Rey")), None);
    }

    /// cargo test -- --ignored song_lengths
    #[test]
    #[ignore]
    fn song_lengths_live() {
        let ids = ["FGBhQbmPwH8", "aaaaaaaaaaa", "d_HlPboLRL8", "djV11Xbc914"].map(String::from);
        let found = lengths(&ids);
        println!("{found:?}");
        assert_eq!(found.len(), 3);
        assert!(found.iter().all(|(_, s)| (120.0..400.0).contains(s)));
    }

    #[test]
    fn lengths_are_read_from_a_queue() {
        let row = |id: &str, length: Value| json!({ "content": { "playlistPanelVideoRenderer": { "videoId": id, "lengthText": length } } });
        let answer = json!({ "queueDatas": [row("a", json!({ "runs": [{ "text": "4:46" }] })), row("live", Value::Null), row("b", json!({ "runs": [{ "text": "1:00:02" }] }))] });
        assert_eq!(queue_lengths(&answer), [("a".to_owned(), 286.0), ("b".to_owned(), 3602.0)]);
    }

    /// cargo test -- --ignored music_songs
    #[test]
    #[ignore]
    fn music_songs_live() {
        let (first, more) = songs("Lana Del Rey", None).unwrap();
        assert!(first.len() >= 15 && first.iter().filter(|s| s.artist.contains("Lana Del Rey")).count() > 10);
        let (next, _) = songs("Lana Del Rey", more.as_deref()).unwrap();
        assert!(!next.is_empty() && next[0].id != first[0].id);
    }

    #[test]
    fn releases_say_whose_they_are() {
        let row = |about: &str| {
            let text = |t: &str| json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": t }] } } });
            json!({ "musicResponsiveListItemRenderer": { "flexColumns": [text("Greatest Hits"), text(about)], "menu": { "playlistId": "OLAK5uy_a" } } })
        };
        let read = |about: &str| release(&row(about)["musicResponsiveListItemRenderer"]).map(|r| (r.kind, r.artist, r.year));
        assert_eq!(read("Album • Ice Cube • 2001"), Some(("Album".into(), "Ice Cube".into(), "2001".into())));
        assert_eq!(read("EP • Air"), Some(("EP".into(), "Air".into(), String::new())));
        assert_eq!(read("Artist"), None);
    }

    #[test]
    fn a_channel_is_known_by_its_link() {
        let own = |s: &str| channel_link(s).map(|l| l.trim_start_matches("https://www.youtube.com/").to_owned());
        assert_eq!(own(" @name ").as_deref(), Some("@name"));
        assert_eq!(own("https://youtube.com/@name/playlists?view=1").as_deref(), Some("@name"));
        assert_eq!(own("https://www.youtube.com/channel/UCx/videos").as_deref(), Some("channel/UCx"));
        for no in ["", "@", "@a b", "name", "https://www.youtube.com/", "https://www.youtube.com/watch?v=aaaaaaaaaaa", "https://example.com/@name"] {
            assert_eq!(own(no), None, "{no}");
        }
    }

    #[test]
    fn a_channel_s_page_is_read_part_by_part() {
        let id = "UCaaaaaaaaaaaaaaaaaaaaaa";
        let post = json!({ "postId": "Ugk1", "publishedTimeText": { "simpleText": "2 days ago" }, "voteCount": { "simpleText": "1.2K" },
            "contentText": { "runs": [{ "text": "New one: " }, { "text": "watch", "navigationEndpoint": { "watchEndpoint": { "videoId": "aaaaaaaaaaa" } } }] },
            "backstageAttachment": { "backstageImageRenderer": { "image": { "thumbnails": [
                { "url": "https://e.com/s.jpg", "width": 100, "height": 50 }, { "url": "https://e.com/l.jpg", "width": 800, "height": 400 }] } } } });
        let set = json!({ "contentId": "PLa", "contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST",
            "contentImage": { "thumbnailBadgeViewModel": { "text": "11 videos" }, "image": { "sources": [{ "url": "https://e.com/c.jpg", "width": 1 }] } },
            "metadata": { "lockupMetadataViewModel": { "title": { "content": "Talks" } } } });
        let page = json!({
            "metadata": { "channelMetadataRenderer": { "title": "Someone", "description": "Short.\nThen more." } },
            "header": { "pageHeaderRenderer": { "content": { "pageHeaderViewModel": {
                "title": { "attachmentRuns": [{ "imageName": "CHECK_CIRCLE_FILLED" }] },
                "metadata": { "metadataParts": [
                    { "text": { "content": "@some" } }, { "text": { "content": "1M subscribers" } }, { "text": { "content": "257 videos" } }] },
                "attribution": { "attributionViewModel": { "suffix": { "content": "and 3 more links" } } },
                "more": { "continuationCommand": { "token": "about" } } } } } },
            "contents": [
                { "tabRenderer": { "title": "Home" } },
                { "tabRenderer": { "title": "Shorts", "endpoint": { "browseEndpoint": { "params": "s" } } } },
                { "tabRenderer": { "title": "Posts", "endpoint": { "browseEndpoint": { "params": "p" } } } },
                { "shelfRenderer": { "title": { "simpleText": "Playlists" }, "content": { "lockupViewModel": set } } },
                { "shelfRenderer": { "title": { "simpleText": "Shorts" }, "content": {} } },
                { "shelfRenderer": { "title": { "simpleText": "Posts" }, "content": { "postRenderer": post } } }] });
        let p = parse_channel(&page, id).unwrap();
        assert_eq!((p.channel.handle.as_str(), p.channel.subscribers.as_str(), p.count.as_str()), ("@some", "1M subscribers", "257 videos"));
        assert!(p.verified);
        assert_eq!((p.links.as_str(), p.more.as_deref(), p.tabs), ("and 3 more links", Some("about"), vec![(Tab::Posts, "p".to_owned())]));
        // what has nothing to show, like Shorts, isn't there
        assert_eq!(p.shelves.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["Playlists", "Posts"]);
        assert_eq!((p.shelves[0].sets[0].name.as_str(), p.shelves[0].sets[0].count.as_str()), ("Talks", "11 videos"));
        let post = &p.shelves[1].posts[0];
        assert_eq!((post.text.as_str(), &post.links), ("New one: watch", &vec![(9..14, Link::Video("aaaaaaaaaaa".into()))]));
        assert_eq!(post.pictures, [("https://e.com/l.jpg".to_owned(), 2.0)]);

        let about = json!({ "aboutChannelViewModel": { "description": "All of it", "country": "Norway", "viewCountText": "5 views",
            "joinedDateText": { "content": "Joined Aug 7, 2018" }, "links": [{ "channelExternalLinkViewModel": {
                "title": { "content": "Site" }, "link": { "content": "example.com" } } }] } });
        let a = parse_about(&about).unwrap();
        assert_eq!((a.text.as_str(), a.country.as_str(), a.joined.as_str()), ("All of it", "Norway", "Joined Aug 7, 2018"));
        assert_eq!(a.links, [("Site".to_owned(), "example.com".to_owned(), "https://example.com".to_owned())]);
    }

    #[test]
    fn a_filter_is_written_as_youtube_reads_it() {
        assert_eq!(Filter::default().params(), "EgIQAQ==");
        assert_eq!(Filter { date: 3, ..Default::default() }.params(), NEW_VIDEOS);
        // 4K and HDR, most viewed first
        let all = Filter { length: 3, popular: true, features: 0b1010, ..Default::default() }.params();
        assert_eq!(all, "CAMSCRABGAJwAcgBAQ==");
    }

    #[test]
    fn a_page_s_views_are_worded_as_in_lists() {
        assert_eq!((brief("1,848,951,425 views"), brief("No views")), ("1.8B views".into(), "No views".into()));
    }

    #[test]
    fn links_to_videos_are_recognized() {
        for link in [
            "https://www.youtube.com/watch?v=abcdefghi_1&t=10",
            "https://youtu.be/abcdefghi_1?si=x",
            " https://m.youtube.com/watch?list=PL1&v=abcdefghi_1 ",
            "https://youtube.com/shorts/abcdefghi_1",
        ] {
            assert_eq!(video_id(link).as_deref(), Some("abcdefghi_1"), "{link}");
        }
        for other in ["abcdefghi_1", "https://example.com/watch?v=abcdefghi_1", "https://www.youtube.com/@channel", "https://youtu.be/short"] {
            assert_eq!(video_id(other), None, "{other}");
        }
    }

    #[test]
    fn an_age_in_words_is_a_time() {
        assert_eq!(["7 hours ago", "1 day ago", "Streamed 2 weeks ago", "just now", ""].map(since), [Some(25_200), Some(86_400), Some(1_209_600), None, None]);
    }

    #[test]
    fn a_length_is_read_and_live_has_none() {
        assert_eq!(seconds("7:20"), Some(440.0));
        assert_eq!(seconds("1:02:03"), Some(3723.0));
        assert_eq!(seconds("LIVE"), None);
        assert_eq!(seconds(""), None);
    }

    #[test]
    fn search_results_become_clips_once_and_without_those_to_come() {
        let video = |id: &str, length: &str| {
            json!({ "videoRenderer": {
                "videoId": id, "title": { "runs": [{ "text": "A " }, { "text": "title" }] }, "lengthText": { "simpleText": length },
                "ownerText": { "runs": [{ "text": "Someone", "navigationEndpoint": { "browseEndpoint": { "browseId": "UCx" } } }] },
                "shortViewCountText": { "simpleText": "1.2M views" }, "publishedTimeText": { "simpleText": "3 years ago" },
            }})
        };
        let more = json!({ "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": "next" } } } });
        let found = found(&json!({ "a": [video("aaaaaaaaaaa", "1:00"), video("bbbbbbbbbbb", ""), video("aaaaaaaaaaa", "1:00"), more] }));
        assert_eq!(found.clips.len(), 1);
        let c = &found.clips[0];
        assert_eq!((c.title.as_str(), c.channel.as_str(), c.channel_id.as_str(), c.length), ("A title", "Someone", "UCx", 60.0));
        assert_eq!(found.more.as_deref(), Some("next"));
    }

    #[test]
    fn a_live_stream_is_listed_with_who_is_watching() {
        let c = from_search(&json!({
            "videoId": "aaaaaaaaaaa", "title": { "simpleText": "News" }, "shortViewCountText": { "runs": [{ "text": "622" }, { "text": " watching" }] },
            "badges": [{ "metadataBadgeRenderer": { "style": "BADGE_STYLE_TYPE_LIVE_NOW", "label": "LIVE" } }],
        }));
        let c = c.unwrap();
        assert_eq!((c.live, c.length, c.views.as_str()), (true, 0.0, "622 watching"));
        let c = from_lockup(&json!({
            "contentId": "aaaaaaaaaaa", "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "contentImage": { "x": [{ "thumbnailBadgeViewModel": { "text": "LIVE", "badgeStyle": "THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE" } }] },
            "metadata": { "lockupMetadataViewModel": { "title": { "content": "News" }, "metadata": { "rows": [
                { "metadataParts": [{ "text": { "content": "Someone" } }, { "text": { "content": "2.9K watching" }, "accessibilityLabel": "2.9 thousand watching" }] },
            ]}}},
        }));
        let c = c.unwrap();
        assert_eq!((c.live, c.channel.as_str(), c.views.as_str()), (true, "Someone", "2.9K watching"));
    }

    #[test]
    fn a_related_video_is_read_from_its_labels() {
        let clip = from_lockup(&json!({
            "contentId": "aaaaaaaaaaa", "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
            "contentImage": { "x": [{ "thumbnailBadgeViewModel": { "text": "5:01" } }] },
            "metadata": { "lockupMetadataViewModel": { "title": { "content": "Title" }, "metadata": { "rows": [
                { "metadataParts": [{ "text": { "content": "Someone" } }] },
                { "metadataParts": [
                    { "text": { "content": "3.7M" }, "accessibilityLabel": "3.7 million views" },
                    { "text": { "content": "4y ago" }, "accessibilityLabel": "4 years ago" },
                ]},
            ]}}},
        }));
        let c = clip.unwrap();
        assert_eq!((c.channel.as_str(), c.views.as_str(), c.age.as_str(), c.length), ("Someone", "3.7M views", "4 years ago", 301.0));
    }

    #[test]
    fn a_video_by_several_channels_is_the_first_one_s() {
        let one = |id: &str, name: &str| {
            json!({ "listItemViewModel": { "title": { "content": name, "commandRuns": [{ "onTap": { "browseEndpoint": { "browseId": id } } }] },
            "subtitle": { "content": "\u{200e}\u{2068}@one\u{2069} \u{2022} \u{2068}12M subscribers\u{2069}" },
            "leadingAccessory": { "avatarViewModel": { "image": { "sources": [{ "url": "https://a.example/p.jpg" }] } } } } })
        };
        let c = maker(&json!({ "navigationEndpoint": { "listItems": [one("UCaaaaaaaaaaaaaaaaaaaaaa", "One"), one("UCbbbbbbbbbbbbbbbbbbbbbb", "Two")] } }));
        assert_eq!((c.id.as_str(), c.name.as_str(), c.subscribers.as_str()), ("UCaaaaaaaaaaaaaaaaaaaaaa", "One", "12M subscribers"));
        assert_eq!(c.avatar.as_deref(), Some("https://a.example/p.jpg"));
    }

    #[test]
    fn description_links_keep_their_place_after_an_emoji() {
        let watch = |id: &str| json!({ "innertubeCommand": { "watchEndpoint": { "videoId": id, "startTimeSeconds": 62 } } });
        let web = json!({ "innertubeCommand": { "urlEndpoint": { "url": "https://www.youtube.com/redirect?event=x&q=https%3A%2F%2Fexample.com%2Fa" } } });
        // the emoji takes two UTF-16 units
        let (text, links) = described(
            &json!({ "content": "\u{1F600} 1:02 part, example.com/a", "commandRuns": [
                { "startIndex": 3, "length": 4, "onTap": watch("aaaaaaaaaaa") },
                { "startIndex": 14, "length": 13, "onTap": web },
                { "startIndex": 400, "length": 5, "onTap": watch("aaaaaaaaaaa") },
            ]}),
            "aaaaaaaaaaa",
        );
        let part = |r: &Range<usize>| text.chars().skip(r.start).take(r.len()).collect::<String>();
        assert_eq!(links.len(), 2);
        assert_eq!((part(&links[0].0).as_str(), &links[0].1), ("1:02", &Link::Time(62.0)));
        assert_eq!((part(&links[1].0).as_str(), &links[1].1), ("example.com/a", &Link::Web("https://example.com/a".into())));
    }

    #[test]
    fn only_web_links_leave_the_app() {
        assert_eq!(outside("https://www.youtube.com/redirect?q=file%3A%2F%2F%2Fetc"), None);
        assert_eq!(outside("javascript:alert(1)"), None);
        assert_eq!(outside("https://example.com").as_deref(), Some("https://example.com"));
    }

    #[test]
    fn a_channels_feed_is_read() {
        let xml = r#"<feed><title>Videos</title><entry><id>yt:video:aaaaaaaaaaa</id><yt:videoId>aaaaaaaaaaa</yt:videoId>
            <yt:channelId>UCaaaaaaaaaaaaaaaaaaaaaa</yt:channelId><title>Salt &amp; &quot;pepper&quot;</title><author><name>Someone</name></author>
            <published>2026-12-15T14:00:01+00:00</published><media:group><media:title>x</media:title>
            <media:statistics views="1383287"/></media:group></entry><entry><title>broken</title></entry></feed>"#;
        let clips = parse_feed(xml);
        assert_eq!(clips.len(), 1);
        let c = &clips[0];
        assert_eq!((c.title.as_str(), c.channel.as_str(), c.views.as_str(), c.published), ("Salt & \"pepper\"", "Someone", "1.3M views", 1_797_343_201));
        assert_eq!(c.aged(1_797_343_201 + 7300), "2 hours ago");
    }

    #[test]
    fn times_and_counts_in_words() {
        let words: Vec<_> = [5, 60, 86_400, 86_400 * 8, 86_400 * 400].map(ago).into();
        assert_eq!(words, ["just now", "1 minute ago", "1 day ago", "1 week ago", "1 year ago"]);
        let counts: Vec<_> = [999, 1000, 1499, 23_456, 2_000_000, 34_567_890].map(short).into();
        assert_eq!(counts, ["999", "1K", "1.4K", "23K", "2M", "34M"]);
    }

    #[test]
    fn comments_are_read_with_their_replies_and_marks() {
        let thread = |id: &str, replies: Value| {
            json!({ "commentThreadRenderer": { "replies": replies, "commentViewModel": { "commentViewModel":
            { "commentId": id, "toolbarStateKey": format!("k{id}"), "pinnedText": "Pinned" } } } })
        };
        let more = |t: &str| json!({ "continuationItemRenderer": { "continuationEndpoint": { "continuationCommand": { "token": t } } } });
        let body = |id: &str| {
            json!({ "payload": { "commentEntityPayload": { "properties": { "commentId": id, "content": { "content": "At 1:02", "commandRuns": [{ "startIndex": 3, "length": 4, "onTap": { "innertubeCommand": { "watchEndpoint": { "videoId": "abcdefghijk", "startTimeSeconds": 62 } } } }] }, "publishedTime": "1 day ago" },
            "author": { "displayName": "@me", "channelId": "UCx", "isCreator": true }, "toolbar": { "likeCountNotliked": "12" } } } })
        };
        let c = parse_comments(
            &json!({
                "items": [{ "continuationItems": [{ "commentsHeaderRenderer": { "countText": { "runs": [{ "text": "1,946" }, { "text": " Comments" }] },
                    "sortMenu": { "subMenuItems": [{ "title": "Top", "serviceEndpoint": { "continuationCommand": { "token": "top" } } }] } } }] },
                    { "continuationItems": [thread("a", json!({ "commentRepliesRenderer": { "contents": [more("replies")],
                        "viewReplies": { "buttonRenderer": { "text": { "runs": [{ "text": "3 replies" }] } } } } })), more("next")] }],
                "mutations": [body("a"), { "payload": { "engagementToolbarStateEntityPayload": { "key": "ka", "heartState": "TOOLBAR_HEART_STATE_HEARTED" } } }]
            }),
            "abcdefghijk",
        );
        assert_eq!((c.count.as_str(), c.more.as_deref(), c.orders.len(), c.list.len()), ("1,946", Some("next"), 1, 1));
        let a = &c.list[0];
        assert_eq!((a.author.as_str(), a.text.as_str(), a.likes.as_str()), ("@me", "At 1:02", "12"));
        assert_eq!(a.links, [(3..7, Link::Time(62.0))]);
        assert_eq!(a.replies, Some(("3 replies".into(), "replies".into())));
        assert!(a.pinned && a.creator && a.heart);
        let replies = parse_comments(&json!({ "continuationItems": [{ "commentViewModel": { "commentId": "b" } }], "mutations": [body("b")] }), "abcdefghijk");
        assert_eq!((replies.list.len(), replies.more), (1, None));
    }

    #[test]
    fn a_feed_mixes_your_channels_with_what_is_near_your_videos() {
        let clip = |id: &str, of: &str| Clip { id: id.into(), channel_id: of.into(), ..Default::default() };
        let ids = |v: Vec<Clip>| v.into_iter().map(|c| c.id).collect::<Vec<_>>().join(" ");
        let near = || vec![vec![clip("a", "A"), clip("b", "B"), clip("c", "C")], vec![clip("d", "D"), clip("b", "B")]];
        // b is beside two of your videos, and new ones come first and third
        assert_eq!(ids(blend(vec![clip("n", "N"), clip("m", "M")], near(), &HashMap::new())), "n b m a d c");
        // c's channel is one you watch a lot
        assert_eq!(ids(blend(vec![], near(), &HashMap::from([("C".into(), 1.0)]))), "b c a d");
        let same = || (0..40).map(|i| clip(&i.to_string(), "A")).collect();
        assert_eq!(blend(vec![], vec![same()], &HashMap::new()).len(), NEAR, "far down it's about something else");
        let tiny = Clip { length: 20.0, ..clip("s", "S") };
        assert_eq!(ids(blend(vec![], vec![vec![tiny, Clip { short: true, ..clip("t", "T") }, clip("a", "A")]], &HashMap::new())), "a");
        let mixed = blend(vec![], vec![same(), vec![clip("x", "X")]], &HashMap::from([("A".into(), 0.1)]));
        assert!(mixed.len() == 24 && mixed[..2].iter().any(|c| c.id == "x"), "one channel doesn't fill the start");
    }

    #[test]
    #[ignore]
    fn youtube_live() {
        let lists = playlists_of(&channel_link("https://www.youtube.com/@veritasium/videos").unwrap()).unwrap();
        println!("{} playlists, {:?}", lists.len(), lists.iter().map(|(n, c)| (n, c.len())).collect::<Vec<_>>());
        assert!(lists.len() > 5 && lists.iter().all(|(n, c)| !n.is_empty() && c.iter().all(|c| !c.title.is_empty())));
        let first = search("how a mechanical watch works", Filter::default()).unwrap();
        assert!(first.clips.len() >= 10 && first.clips.iter().all(|c| !c.title.is_empty() && !c.channel.is_empty()));
        let second = search_more(&first.more.unwrap(), Filter::default()).unwrap();
        assert!(second.clips.len() >= 10 && second.clips[0].id != first.clips[0].id);
        // few of a channel's are this long: the first page alone has none
        let long = search("veritasium", Filter { length: 4, ..Default::default() }).unwrap().clips;
        assert!(!long.is_empty() && long.iter().all(|c| c.length >= 3600.0));
        let p = page("9_QsCLYs2mY").unwrap();
        println!("{} · {} · {} · {} · {} · {} links", p.title, p.channel, p.subscribers, p.views, p.likes, p.links.len());
        assert!(!p.likes.is_empty() && p.channel_id.starts_with("UC") && !p.links.is_empty());
        assert!(p.related.len() >= 10 && p.related.iter().all(|c| !c.channel.is_empty() && !c.views.is_empty()), "{:?}", p.related);
        assert!(page("aaaaaaaaaaa").is_err());
        assert!(p.comments.is_some());
        let c = comments(&p.comments.unwrap(), "9_QsCLYs2mY").unwrap();
        println!("{} comments, {:?}", c.count, c.list.first());
        assert!(!c.count.is_empty() && c.list.len() >= 10 && c.more.is_some() && c.orders.len() == 2 && c.list.iter().all(|c| !c.author.is_empty()));
        let replies = comments(&c.list.iter().find_map(|c| c.replies.clone()).unwrap().1, "").unwrap();
        assert!(!replies.list.is_empty());
        assert!(comments(&c.more.unwrap(), "").unwrap().list[0].id != c.list[0].id);
        assert!(page("8jLOx1hD3_o").unwrap().chapters.len() > 5);
        let id = "UCMOqf8ab-42UUQIdVoKwjlQ";
        let c = channel(id).unwrap();
        println!("{:?} {} {:?} {:?} {:?}", c.channel, c.count, c.banner, c.link, c.shelves.iter().map(|s| &s.title).collect::<Vec<_>>());
        assert!(c.channel.handle.starts_with('@') && !c.channel.subscribers.is_empty() && c.channel.avatar.is_some() && c.verified);
        assert!(!c.shelves.is_empty() && c.tabs[0].0 == Tab::Videos && !c.links.is_empty());
        let told = about(c.more.as_deref().unwrap()).unwrap();
        assert!(!told.links.is_empty() && told.joined.starts_with("Joined ") && told.address.contains('@'), "{told:?}");
        let found = videos_of(id).unwrap();
        assert!(found.clips.len() >= 20 && found.clips[0].channel == c.channel.name && found.orders.len() == 3);
        assert!(channel_more(&found.orders[1].1, &c.channel).unwrap().clips[0].id != found.clips[0].id);
        assert!(channel_more(&found.more.unwrap(), &c.channel).unwrap().clips.len() >= 5);
        assert!(!search_in(id, "bridge").unwrap().clips.is_empty());
        for (tab, of) in &c.tabs[1..] {
            let part = part_of(&c.channel, of, false).unwrap();
            println!("{tab:?}: {} playlists, {} posts, more: {}", part.sets.len(), part.posts.len(), part.more.is_some());
            assert!(if *tab == Tab::Posts {
                !part.posts.is_empty()
            } else {
                !part.sets.is_empty() && part.sets.iter().all(|s| s.cover.is_some() && !s.count.is_empty())
            });
        }
        // the feeds have days when YouTube sends none
        let new = newest(id).or_else(|e| latest(id, 1 << 31).inspect(|_| println!("feed: {e}"))).unwrap();
        assert!(new.len() == 15 && new.iter().all(|c| c.published > 0));
        assert_eq!(named(&new.iter().map(|c| c.id.clone()).collect::<Vec<_>>()).unwrap().len(), 15);
        let found = search("practical engineering", Filter::default()).unwrap();
        assert!(found.channels[0].id == id && found.channels.len() > 3);
        let long = search("how a mechanical watch works", Filter { date: 4, length: 3, popular: true, features: 1 << 2, unwatched: false }).unwrap();
        assert!(long.clips.len() >= 5 && long.clips.iter().all(|c| c.length > 1190.0), "{:?}", long.clips);
        assert!(topic("Science").unwrap().clips.len() >= 10);
        assert!(
            feed(&[], vec![], &HashMap::new()).unwrap().clips.len() >= 30 && feed(&["9_QsCLYs2mY".into()], vec![], &HashMap::new()).unwrap().clips.len() >= 10
        );
    }
}
