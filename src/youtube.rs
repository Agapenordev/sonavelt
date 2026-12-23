//! YouTube the way its website shows it, signed out: searching for videos, and what a video's page says.
//! All functions block; call them from a worker thread.

use crate::sources;
use serde_json::{Value, json};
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
}

/// Videos found, and what to ask for the ones after them.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub clips: Vec<Clip>,
    pub more: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// Seconds into this video
    Time(f64),
    Video(String),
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
}

/// Search for videos only, without channels, playlists and films.
const VIDEOS_ONLY: &str = "EgIQAQ==";
/// The same, from the last month.
const NEW_VIDEOS: &str = "EgQIBBAB";

/// What the home page can show instead of videos picked for you.
pub const TOPICS: [&str; 12] = ["Gaming", "News", "Documentary", "Science", "Technology", "Comedy", "Sports", "Cooking", "Nature", "Travel", "Cars", "Podcast"];

fn ask(endpoint: &str, mut body: Value) -> Result<Value, String> {
    body["context"] = json!({ "client": { "clientName": "WEB", "clientVersion": "2.20261201.00.00", "hl": "en" } });
    sources::PLAYER
        .post(&format!("https://www.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false"))
        .timeout(std::time::Duration::from_secs(12))
        .send_json(body)
        .map_err(|_| "Couldn't reach YouTube")?
        .into_json()
        .map_err(|_| "YouTube's answer couldn't be read".into())
}

pub fn search(query: &str) -> Result<Found, String> {
    ask("search", json!({ "query": query, "params": VIDEOS_ONLY })).map(|a| found(&a))
}

/// The results after the ones that came with `more`.
pub fn search_more(more: &str) -> Result<Found, String> {
    ask("search", json!({ "continuation": more })).map(|a| found(&a))
}

/// What's new and popular on a topic.
pub fn topic(name: &str) -> Result<Found, String> {
    ask("search", json!({ "query": name, "params": NEW_VIDEOS })).map(|a| found(&a))
}

/// The home page: videos related to the ones you watched last, or a little of several topics before you watched any.
/// YouTube makes no home page for someone signed out.
pub fn feed(watched: &[String]) -> Result<Found, String> {
    let ask: Vec<_> = if watched.is_empty() {
        TOPICS.iter().take(5).map(|t| std::thread::spawn(|| topic(t).map(|f| f.clips))).collect()
    } else {
        watched.iter().take(5).cloned().map(|id| std::thread::spawn(move || page(&id).map(|p| p.related))).collect()
    };
    let lists: Vec<_> = ask.into_iter().map(|t| t.join().unwrap_or_else(|_| Err(String::new()))).collect();
    if let Some(Err(e)) = lists.first().filter(|_| lists.iter().all(Result::is_err)) {
        return Err(e.clone());
    }
    let clips = in_turn(lists.into_iter().flatten().collect());
    Ok(Found { clips: clips.into_iter().filter(|c| !watched.contains(&c.id)).collect(), more: None })
}

/// The first of each list, then the second of each, and so on; every video once.
fn in_turn(lists: Vec<Vec<Clip>>) -> Vec<Clip> {
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    unique((0..longest).flat_map(|i| lists.iter().filter_map(move |l| l.get(i).cloned())))
}

pub fn page(id: &str) -> Result<Page, String> {
    parse_page(&ask("next", json!({ "videoId": id }))?, id).ok_or_else(|| "This video isn't available".into())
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

fn is_id(id: &str) -> bool {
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
    largest.starts_with("https://").then(|| largest.to_owned())
}

fn channel_id(v: &Value) -> String {
    under(v, "browseId").into_iter().filter_map(Value::as_str).find(|id| id.starts_with("UC")).unwrap_or_default().to_owned()
}

fn found(answer: &Value) -> Found {
    let clips = unique(under(answer, "videoRenderer").into_iter().filter_map(from_search));
    let more = under(answer, "continuationItemRenderer").iter().find_map(|c| c["continuationEndpoint"]["continuationCommand"]["token"].as_str());
    Found { clips, more: more.map(str::to_owned) }
}

fn unique(clips: impl Iterator<Item = Clip>) -> Vec<Clip> {
    let mut seen = std::collections::HashSet::new();
    clips.filter(|c| seen.insert(c.id.clone())).collect()
}

/// A search result. Live streams and premieres have no length, and are left out: they can't be played yet.
fn from_search(v: &Value) -> Option<Clip> {
    Some(Clip {
        id: v["videoId"].as_str().filter(|id| is_id(id))?.to_owned(),
        title: words(&v["title"]),
        channel: words(&v["ownerText"]),
        channel_id: channel_id(&v["ownerText"]),
        avatar: picture(&v["channelThumbnailSupportedRenderers"]["channelThumbnailWithLinkRenderer"]["thumbnail"]["thumbnails"]),
        views: words(&v["shortViewCountText"]),
        age: words(&v["publishedTimeText"]),
        length: seconds(&words(&v["lengthText"]))?,
    })
}

/// A related video, or one in any of YouTube's newer lists.
fn from_lockup(v: &Value) -> Option<Clip> {
    if v["contentType"] != "LOCKUP_CONTENT_TYPE_VIDEO" {
        return None;
    }
    let length = under(&v["contentImage"], "thumbnailBadgeViewModel").iter().find_map(|b| seconds(b["text"].as_str()?))?;
    let meta = &v["metadata"]["lockupMetadataViewModel"];
    let mut clip = Clip {
        id: v["contentId"].as_str().filter(|id| is_id(id))?.to_owned(),
        title: words(&meta["title"]),
        channel_id: channel_id(meta),
        avatar: under(&meta["image"], "sources").first().and_then(|s| picture(s)),
        length,
        ..Default::default()
    };
    for part in under(&meta["metadata"], "metadataParts").into_iter().filter_map(Value::as_array).flatten() {
        let text = words(&part["text"]);
        let label = part["accessibilityLabel"].as_str().unwrap_or(&text).to_owned();
        if label.ends_with(" ago") {
            clip.age = label;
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
    let owner = &side["owner"]["videoOwnerRenderer"];
    let likes = under(main, "likeButtonViewModel").iter().flat_map(|b| under(b, "title")).filter_map(Value::as_str).next().unwrap_or_default();
    let (description, links) = described(&side["attributedDescription"], id);
    let related = &answer["contents"]["twoColumnWatchNextResults"]["secondaryResults"];
    Some(Page {
        title: words(&main["title"]),
        views: words(&main["viewCount"]["videoViewCountRenderer"]["viewCount"]),
        date: words(&main["dateText"]),
        // "Like" stands there when the count is hidden
        likes: if likes.starts_with(|c: char| c.is_ascii_digit()) { likes.to_owned() } else { String::new() },
        channel: words(&owner["title"]),
        channel_id: channel_id(owner),
        avatar: picture(&owner["thumbnail"]["thumbnails"]),
        subscribers: words(&owner["subscriberCountText"]),
        description,
        links,
        related: unique(under(related, "lockupViewModel").into_iter().filter_map(from_lockup).filter(|c| c.id != id)),
    })
}

/// The description and its links. YouTube counts their places in UTF-16 units; here they're characters.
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
    fn a_length_is_read_and_live_has_none() {
        assert_eq!(seconds("7:20"), Some(440.0));
        assert_eq!(seconds("1:02:03"), Some(3723.0));
        assert_eq!(seconds("LIVE"), None);
        assert_eq!(seconds(""), None);
    }

    #[test]
    fn search_results_become_clips_once_and_without_live_ones() {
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
    fn a_feed_takes_from_each_list_in_turn() {
        let list = |ids: &[&str]| ids.iter().map(|id| Clip { id: (*id).into(), ..Default::default() }).collect::<Vec<_>>();
        let ids: Vec<String> = in_turn(vec![list(&["a", "b", "c"]), list(&["d"]), list(&["b", "e"])]).into_iter().map(|c| c.id).collect();
        assert_eq!(ids, ["a", "d", "b", "e", "c"]);
    }

    // Network: cargo test -- --ignored youtube_live --nocapture
    #[test]
    #[ignore]
    fn youtube_live() {
        let first = search("how a mechanical watch works").unwrap();
        assert!(first.clips.len() >= 10 && first.clips.iter().all(|c| !c.title.is_empty() && !c.channel.is_empty()));
        let second = search_more(&first.more.unwrap()).unwrap();
        assert!(second.clips.len() >= 10 && second.clips[0].id != first.clips[0].id);
        let p = page("9_QsCLYs2mY").unwrap();
        println!("{} · {} · {} · {} · {} · {} links", p.title, p.channel, p.subscribers, p.views, p.likes, p.links.len());
        assert!(!p.likes.is_empty() && p.channel_id.starts_with("UC") && !p.links.is_empty());
        assert!(p.related.len() >= 10 && p.related.iter().all(|c| !c.channel.is_empty() && !c.views.is_empty()), "{:?}", p.related);
        assert!(page("aaaaaaaaaaa").is_err());
        assert!(topic("Science").unwrap().clips.len() >= 10);
        assert!(feed(&[]).unwrap().clips.len() >= 30 && feed(&["9_QsCLYs2mY".into()]).unwrap().clips.len() >= 10);
    }
}
