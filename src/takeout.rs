//! What you kept elsewhere, read from a file: Google Takeout's zip or any file out of it, and what NewPipe, FreeTube,
//! Invidious, LibreTube and feed readers write.

use crate::library::{WATCHED, parse_csv_row, plain_text};
use crate::tools;
use crate::when;
use crate::youtube::{self, Channel, Clip};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

/// The most that's read of one file.
const MOST: usize = 256 << 20;

const ONLY_NAMES: &str = "This file only has the names of your playlists. Choose the zip from Google, or a playlist's own file";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Brought {
    pub channels: Vec<Channel>,
    pub lists: Vec<(String, Vec<Clip>)>,
    pub later: Vec<Clip>,
    pub liked: Vec<Clip>,
    pub watched: Vec<Clip>,
}

/// Takeout names these two in the language of the account.
const LATER: [&str; 14] = [
    "watch later",
    "später ansehen",
    "à regarder plus tard",
    "ver más tarde",
    "assistir mais tarde",
    "ver mais tarde",
    "guarda più tardi",
    "later bekijken",
    "do obejrzenia",
    "смотреть позже",
    "daha sonra izle",
    "المشاهدة لاحقًا",
    "後で見る",
    "나중에 볼 동영상",
];
const LIKED: [&str; 6] = ["liked videos", "videos que me gustan", "vidéos j'aime", "mag ich-videos", "vídeos marcados como gostei", "الفيديوهات التي أعجبتني"];

/// Tables of videos by the name of their file, and the names playlists have in `playlists.csv`.
#[derive(Default)]
struct Tables {
    found: Vec<(String, Vec<Clip>)>,
    names: Vec<String>,
}

pub fn read(path: &Path) -> Result<Brought, String> {
    let mut out = Brought::default();
    let mut tables = Tables::default();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        let wanted = |name: &str| [".csv", ".json", ".html", ".db"].iter().any(|e| name.to_lowercase().ends_with(e));
        tools::unzip_find(path, wanted, |name, bytes| -> Option<()> {
            take(name, &bytes, &mut out, &mut tables);
            None
        })?;
    } else {
        let size = std::fs::metadata(path).map_err(|_| "Couldn't open the file")?.len();
        if size > MOST as u64 {
            return Err("This file is too large".into());
        }
        take(&path.to_string_lossy(), &std::fs::read(path).map_err(|_| "Couldn't open the file")?, &mut out, &mut tables);
        // the list of playlists has only their names: what's in them lies beside it
        if tables.found.is_empty() && !tables.names.is_empty() {
            for file in path.parent().and_then(|dir| dir.read_dir().ok()).into_iter().flatten().flatten().map(|f| f.path()) {
                if file != path && file.extension().is_some_and(|e| e.eq_ignore_ascii_case("csv")) && file.metadata().is_ok_and(|m| m.len() <= MOST as u64) {
                    take(&file.to_string_lossy(), &std::fs::read(&file).unwrap_or_default(), &mut out, &mut tables);
                }
            }
        }
    }
    let named = !tables.names.is_empty();
    out.name_tables(tables);
    out.tidy();
    if out == Brought::default() {
        return Err(if named { ONLY_NAMES } else { "Nothing from YouTube in this file" }.into());
    }
    Ok(out)
}

fn take(name: &str, bytes: &[u8], out: &mut Brought, tables: &mut Tables) {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MOST)]);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.starts_with(['{', '[']) {
        let from = out.watched.len();
        // FreeTube writes one object a line, and its history in no order
        let mut all: Vec<Value> = serde_json::Deserializer::from_str(text).into_iter().map_while(Result::ok).collect();
        all.sort_by_key(|v| std::cmp::Reverse(v["timeWatched"].as_f64().unwrap_or(0.0) as u64));
        all.iter().for_each(|v| walk(v, "", out));
        if text.contains("\"titleUrl\"") {
            plain_titles(&mut out.watched[from..]);
        }
    } else if text.contains("<outline") {
        for tag in text.split("<outline").skip(1).map(|o| o.split('>').next().unwrap_or_default()) {
            let attr = |name: &str| tag.split_once(&format!(" {name}=\"")).and_then(|(_, v)| v.split('"').next());
            if let Some(id) = attr("xmlUrl").and_then(channel_in) {
                out.channels.push(channel(id, &youtube::entities(attr("title").or(attr("text")).unwrap_or_default())));
            }
        }
    } else if text.starts_with('<') {
        let offset = when::offset();
        out.watched.extend(text.split("outer-cell").skip(1).filter_map(|cell| seen_in(cell, offset)));
    } else {
        table(name.rsplit(['/', '\\']).next().unwrap_or(name), text, out, tables);
    }
}

fn channel(id: &str, name: &str) -> Channel {
    Channel { id: id.to_owned(), name: plain_text(name.trim()), ..Default::default() }
}

/// The channel id in an address like youtube.com/channel/UC… or a feed's.
fn channel_in(s: &str) -> Option<&str> {
    let id = ["channel/", "channel_id="].iter().find_map(|k| s.split_once(k)).map_or(s, |(_, id)| id).get(..24)?;
    youtube::is_channel(id).then_some(id)
}

/// The video id in an address, or the id alone.
fn video_in(s: &str) -> Option<String> {
    if youtube::is_id(s) { Some(s.to_owned()) } else { youtube::video_id(s).or_else(|| video_in(s.strip_prefix("/watch?v=")?)) }
}

/// One of Takeout's tables: subscriptions, a playlist's videos, or what the playlists are called.
fn table(file: &str, text: &str, out: &mut Brought, tables: &mut Tables) {
    let mut clips = vec![];
    for row in text.lines().map(parse_csv_row) {
        let cell = |i: usize| row.get(i).map_or("", |c| c.trim());
        let dated = |s: &str| s.len() >= 10 && s.as_bytes()[..4].iter().all(u8::is_ascii_digit) && matches!(s.as_bytes()[4], b'-' | b'/');
        if let Some(id) = channel_in(cell(1)).filter(|id| *id == cell(0) && row.len() == 3) {
            // id, address, name. Other tables have channel ids too, but not with their address beside them
            out.channels.push(channel(id, cell(2)));
        } else if row.len() <= 2 && youtube::is_id(cell(0)) && (row.len() == 1 || dated(cell(1))) {
            clips.push(Clip { id: cell(0).to_owned(), ..Default::default() });
        } else if row.len() > 5 && cell(0).starts_with("PL") {
            tables.names.extend(row[1..].iter().filter(|c| !c.trim().is_empty()).map(|c| c.trim().to_owned()));
        }
    }
    if !clips.is_empty() {
        tables.found.push((file.rsplit_once('.').map_or(file, |(stem, _)| stem).to_owned(), clips));
    }
}

impl Brought {
    /// Playlists under their own names: a file is called after its playlist, without what a file name can't hold and
    /// with "-videos" after it, in the language of the account.
    fn name_tables(&mut self, t: Tables) {
        let end = |s: &str| s.rsplit_once('-').map(|(_, e)| e.trim().to_lowercase());
        let ends: HashSet<Option<String>> = t.found.iter().map(|(stem, _)| end(stem)).collect();
        let alike = t.found.len() > 2 && ends.len() == 1;
        let flat = |s: &str| s.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect::<String>();
        for (stem, clips) in t.found {
            let videos = end(&stem).is_some_and(|e| alike || e.starts_with("video") || e.starts_with("vidéo") || e.starts_with("vídeo"));
            let name = if videos { stem.rsplit_once('-').map_or(stem.as_str(), |(n, _)| n).trim().to_owned() } else { stem };
            let low = name.to_lowercase();
            // long names are cut
            let own = t.names.iter().find(|n| flat(n) == flat(&name) || name.chars().count() > 40 && flat(n).starts_with(&flat(&name)));
            // some accounts have them among their playlists, with an id like any other
            if LATER.contains(&low.as_str()) {
                self.later.extend(clips);
            } else if LIKED.contains(&low.replace('"', "").as_str()) {
                self.liked.extend(clips);
            } else {
                self.lists.push((own.cloned().unwrap_or(name), clips));
            }
        }
    }

    /// Everything once, playlists of one name as one, and no more history than is kept.
    fn tidy(&mut self) {
        let mut seen = HashSet::new();
        self.channels.retain(|c| seen.insert(c.id.clone()));
        let mut lists: Vec<(String, Vec<Clip>)> = vec![];
        for (name, clips) in std::mem::take(&mut self.lists) {
            let name = plain_text(name.trim());
            match lists.iter_mut().find(|(n, _)| *n == name) {
                Some((_, there)) => there.extend(clips),
                None if name.is_empty() || clips.is_empty() => {}
                None => lists.push((name, clips)),
            }
        }
        self.lists = lists;
        for clips in self.lists.iter_mut().map(|l| &mut l.1).chain([&mut self.later, &mut self.liked, &mut self.watched]) {
            let mut seen = HashSet::new();
            clips.retain(|c| seen.insert(c.id.clone()));
        }
        self.watched.truncate(WATCHED);
    }
}

/// A video as other apps write it: its id, its address, or an object with either.
fn clip(v: &Value) -> Option<Clip> {
    if let Some(s) = v.as_str() {
        return Some(Clip { id: video_in(s)?, ..Default::default() });
    }
    let word = |keys: &[&str]| keys.iter().find_map(|k| v[*k].as_str()).unwrap_or_default();
    let by = word(&["authorId", "uploaderUrl", "channelId"]);
    Some(Clip {
        id: ["videoId", "id", "url"].iter().find_map(|k| video_in(v[*k].as_str()?))?,
        title: plain_text(word(&["title"])),
        channel: plain_text(word(&["author", "uploader", "uploaderName"])),
        channel_id: channel_in(by).unwrap_or_default().to_owned(),
        length: ["lengthSeconds", "duration"].iter().find_map(|k| v[*k].as_f64()).unwrap_or(0.0).max(0.0),
        stopped: v["watchProgress"].as_f64().unwrap_or(0.0).max(0.0),
        seen: v["timeWatched"].as_f64().map_or(0, |ms| (ms / 1000.0) as u64),
        ..Default::default()
    })
}

/// One line of Takeout's history: what it's about, when it's a video and not a song or an ad.
fn seen(v: &Value) -> Option<Clip> {
    let ad = v["details"].as_array().is_some_and(|d| d.iter().any(|d| d["name"].as_str().is_some_and(|n| n.contains("Google Ads"))));
    let (title, by) = (v["title"].as_str()?, &v["subtitles"][0]);
    // a video that's gone has its address for a title
    if ad || v["header"] == "YouTube Music" || title.contains("youtube.com/watch") {
        return None;
    }
    Some(Clip {
        id: youtube::video_id(v["titleUrl"].as_str()?)?,
        title: plain_text(title),
        channel: plain_text(by["name"].as_str().unwrap_or_default()),
        channel_id: by["url"].as_str().and_then(channel_in).unwrap_or_default().to_owned(),
        seen: v["time"].as_str().and_then(when::unix_time).unwrap_or(0),
        ..Default::default()
    })
}

/// The same from the page Takeout writes unless asked for JSON.
fn seen_in(cell: &str, offset: i64) -> Option<Clip> {
    if cell.contains("Google Ads") || cell.split_once("--title\">").is_some_and(|(_, t)| t.starts_with("YouTube Music")) {
        return None;
    }
    let mut links = cell.split("<a href=\"").skip(1).filter_map(|a| {
        let (url, rest) = a.split_once('"')?;
        Some((youtube::entities(url), plain_text(&youtube::entities(rest.split_once('>')?.1.split("</a>").next()?))))
    });
    let (url, title) = links.next()?;
    let (by, channel) = links.next().unwrap_or_default();
    (!title.contains("youtube.com/watch")).then_some(())?;
    let seen = cell.split("<br>").find_map(|s| when::written(s.split('<').next()?, offset)).unwrap_or(0);
    Some(Clip { id: youtube::video_id(&url)?, title, channel, channel_id: channel_in(&by).unwrap_or_default().to_owned(), seen, ..Default::default() })
}

/// The JSON says "Watched" with every title, in the language of the account: what they all begin or end with goes.
fn plain_titles(clips: &mut [Clip]) {
    let same = |rev: bool| {
        let turned = |s: &str| if rev { s.chars().rev().collect::<Vec<_>>() } else { s.chars().collect() };
        let mut all = clips.iter().map(|c| turned(&c.title));
        let first = all.next().unwrap_or_default();
        let n = all.fold(first.len(), |n, t| first.iter().zip(&t).take(n).take_while(|(a, b)| a == b).count());
        // up to the space beside the title
        first[..n].iter().rposition(|c| c.is_whitespace()).map_or(0, |i| i + 1)
    };
    let (start, end) = if clips.len() > 20 { (same(false), same(true)) } else { (0, 0) };
    for c in clips {
        let title: Vec<char> = c.title.chars().collect();
        c.title = title[start.min(title.len())..title.len().saturating_sub(end).max(start.min(title.len()))].iter().collect();
        c.title = c.title.strip_prefix("Watched ").unwrap_or(&c.title).to_owned();
    }
}

fn walk(v: &Value, key: &str, out: &mut Brought) {
    match v {
        // Invidious and LibreTube, both oldest first
        Value::Array(a) if matches!(key, "watch_history" | "watchHistory") => out.watched.extend(a.iter().rev().filter_map(clip)),
        Value::Array(a) => {
            for v in a {
                match v.as_str() {
                    Some(s) if key == "subscriptions" => out.channels.extend(channel_in(s).map(|id| channel(id, ""))),
                    _ => walk(v, key, out),
                }
            }
        }
        Value::Object(o) => {
            let name = ["playlistName", "name", "title"].iter().find_map(|k| o.get(*k)?.as_str()).or_else(|| v["playlist"]["name"].as_str());
            if let (Some(name), Some(videos)) = (name, v["videos"].as_array().or(v["relatedStreams"].as_array())) {
                let clips: Vec<Clip> = videos.iter().filter_map(clip).map(|c| Clip { stopped: 0.0, seen: 0, ..c }).collect();
                if LATER.contains(&name.to_lowercase().as_str()) { out.later.extend(clips) } else { out.lists.push((name.to_owned(), clips)) }
            } else if o.contains_key("titleUrl") {
                out.watched.extend(seen(v));
            } else if o.contains_key("timeWatched") {
                out.watched.extend(clip(v));
            } else if let (Some(id), Some(name)) = (["url", "id", "channelId"].iter().find_map(|k| channel_in(o.get(*k)?.as_str()?)), name) {
                out.channels.push(channel(id, name));
            } else {
                o.iter().for_each(|(k, v)| walk(v, k, out));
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

    fn from(files: &[(&str, &str)]) -> Brought {
        let (mut out, mut tables) = (Brought::default(), Tables::default());
        for (name, text) in files {
            take(name, text.as_bytes(), &mut out, &mut tables);
        }
        out.name_tables(tables);
        out.tidy();
        out
    }
    fn names(text: &str) -> Vec<(String, String)> {
        from(&[("x", text)]).channels.into_iter().map(|c| (c.id, c.name)).collect()
    }
    fn ids(clips: &[Clip]) -> Vec<&str> {
        clips.iter().map(|c| c.id.as_str()).collect()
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
    fn other_tables_of_an_export_are_nothing_of_yours() {
        let none = Brought::default();
        assert_eq!(from(&[("comments.csv", &format!("Comment ID,Channel ID,Text\nx,{A},hello\n{A},2024-01-01,hello"))]), none);
        assert_eq!(from(&[("videos.csv", "Video ID,Approx Duration (ms),Title\naaaaaaaaaaa,1234,Mine")]), none);
        assert_eq!(from(&[("a", ""), ("b", "{\"a\":1}"), ("c", "<html><body>hi</body></html>")]), none);
    }

    #[test]
    fn playlists_come_with_their_own_names() {
        let table = |ids: &[&str]| ids.iter().fold("Video ID,Playlist Video Creation Timestamp\n".to_owned(), |s, id| s + id + ",2023-07-17T17:52:49+00:00\n");
        let b = from(&[
            ("Takeout/YouTube/playlists/Rock_Pop-videos.csv", &table(&["aaaaaaaaaaa", "bbbbbbbbbbb", "aaaaaaaaaaa"])),
            ("Takeout/YouTube/playlists/Trip-to - Oslo-videos.csv", &table(&["ccccccccccc"])),
            ("Takeout/YouTube/playlists/Watch later-videos.csv", &table(&["ddddddddddd"])),
            (
                "Takeout/YouTube/playlists/playlists.csv",
                "Playlist ID,Add new videos to top,Playlist Title (Original),Language,Created,Updated,Order,Visibility\nPLabc,False,Rock/Pop,,2023-01-01,2023-01-01,Manual,Private\n",
            ),
        ]);
        assert_eq!(
            b.lists.iter().map(|(n, c)| (n.as_str(), ids(c))).collect::<Vec<_>>(),
            [("Rock/Pop", vec!["aaaaaaaaaaa", "bbbbbbbbbbb"]), ("Trip-to - Oslo", vec!["ccccccccccc"])]
        );
        assert_eq!(ids(&b.later), ["ddddddddddd"]);
        let listed = "Playlist ID,Add new videos to top,Playlist Title (Original),Playlist Title (Original) Language,Playlist Create Timestamp,Playlist Update Timestamp,Playlist Video Order,Playlist Visibility\nPLaaaaaaaaaaa,True,Watch later,en_US,2026-01-01T00:00:00+00:00,2026-01-01T00:00:00+00:00,Manual,Private\n\n";
        let b = from(&[("Watch later-videos.csv", &table(&["ddddddddddd"])), ("playlists.csv", listed)]);
        assert_eq!((b.lists.len(), ids(&b.later)), (0, vec!["ddddddddddd"]));
        // before 2023 a table told about its playlist first
        let old = "Playlist Id,Channel Id,Time Created,Time Updated,Title,Description,Visibility\nPLabc,UCx,2020-01-01 00:00:00 UTC,2020-01-01,Old,,Private\n\nVideo Id,Time Added\naaaaaaaaaaa,2020-01-01 00:00:00 UTC\n";
        assert_eq!(from(&[("Old.csv", old)]).lists[0].0, "Old");
        // another language: every table ends the same way
        let de = from(&[
            ("A-B-Filme.csv", &table(&["aaaaaaaaaaa"])),
            ("C-Filme.csv", &table(&["bbbbbbbbbbb"])),
            ("Später ansehen-Filme.csv", &table(&["ccccccccccc"])),
        ]);
        assert_eq!((de.lists[0].0.as_str(), de.lists[1].0.as_str(), de.later.len()), ("A-B", "C", 1));
    }

    #[test]
    fn the_list_of_playlists_brings_what_lies_beside_it() {
        let dir = std::env::temp_dir().join(format!("sonavelt-takeout-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("playlists.csv");
        std::fs::write(&list, "Playlist ID,Add new videos to top,Playlist Title (Original),Language,Created,Updated,Order,Visibility\nPLabc,False,Trips,,2023-01-01,2023-01-01,Manual,Private\n").unwrap();
        assert_eq!(read(&list), Err(ONLY_NAMES.into()));
        std::fs::write(dir.join("Trips-videos.csv"), "Video ID,Playlist Video Creation Timestamp\naaaaaaaaaaa,2023-07-17T17:52:49+00:00\n").unwrap();
        let b = read(&list);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(b.unwrap().lists.iter().map(|(n, c)| (n.as_str(), ids(c))).collect::<Vec<_>>(), [("Trips", vec!["aaaaaaaaaaa"])]);
    }

    #[test]
    fn history_is_read_as_a_page_and_as_json() {
        let page = format!(
            r#"<html><div class="outer-cell mdl-cell"><p class="mdl-typography--title">YouTube<br></p><div class="content-cell">Watched <a href="https://www.youtube.com/watch?v=aaaaaaaaaaa">Tom &amp; Jerry</a><br><a href="https://www.youtube.com/channel/{A}">Toons</a><br>Jan 1, 2026, 3:00:00 PM CET<br></div></div>
            <div class="outer-cell"><p class="mdl-typography--title">YouTube Music<br></p>Watched <a href="https://www.youtube.com/watch?v=bbbbbbbbbbb">Song</a></div>
            <div class="outer-cell"><p>YouTube</p>Watched <a href="https://www.youtube.com/watch?v=ccccccccccc">Buy</a> From Google Ads</div>
            <div class="outer-cell"><p>YouTube</p>Watched <a href="https://www.youtube.com/watch?v=ddddddddddd">https://www.youtube.com/watch?v=ddddddddddd</a></div></html>"#
        );
        let watched = from(&[("watch-history.html", &page)]).watched;
        assert_eq!(
            watched,
            [Clip {
                seen: when::unix_time("2026-01-01T15:00:00Z").unwrap().wrapping_add_signed(-when::offset()),
                id: "aaaaaaaaaaa".into(),
                title: "Tom & Jerry".into(),
                channel: "Toons".into(),
                channel_id: A.into(),
                ..Default::default()
            }]
        );
        let line = |id: &str, title: &str| serde_json::json!({"header": "YouTube", "title": title, "titleUrl": format!("https://www.youtube.com/watch?v={id}"), "subtitles": [{"name": "Toons", "url": format!("https://www.youtube.com/channel/{A}")}]});
        let json = |all: Vec<Value>| from(&[("watch-history.json", &Value::Array(all).to_string())]).watched;
        let few = json(vec![line("aaaaaaaaaaa", "Watched One"), line("bbbbbbbbbbb", "Watched One two")]);
        assert_eq!((few[0].title.as_str(), few[1].title.as_str(), few[0].channel_id.as_str()), ("One", "One two", A));
        let mut dated = line("aaaaaaaaaaa", "Watched One");
        dated["time"] = "2026-01-01T14:00:00.123Z".into();
        assert_eq!(Some(json(vec![dated])[0].seen), when::unix_time("2026-01-01T14:00:00Z"));
        let german = json((0..30).map(|i| line(&format!("aaaaaaaaa{i:02}"), &format!("{} mal angesehen", if i % 2 == 0 { "Eins" } else { "Zwei" }))).collect());
        assert_eq!((german.len(), german[0].title.as_str(), german[1].title.as_str()), (30, "Eins", "Zwei"));
    }

    #[test]
    fn other_apps_bring_playlists_and_history() {
        let freetube = r#"{"playlistName":"Trips","videos":[{"videoId":"aaaaaaaaaaa","title":"Oslo","author":"Me","lengthSeconds":61}]}
            {"playlistName":"Empty","videos":[]}"#;
        let b = from(&[("freetube-playlists.db", freetube)]);
        assert_eq!((b.lists.len(), b.lists[0].1[0].title.as_str(), b.lists[0].1[0].length), (1, "Oslo", 61.0));
        let history = r#"{"videoId":"aaaaaaaaaaa","title":"Old","timeWatched":5,"watchProgress":30.5,"lengthSeconds":60}
            {"videoId":"bbbbbbbbbbb","title":"New","timeWatched":9}"#;
        let w = from(&[("freetube-history.db", history)]).watched;
        assert_eq!((ids(&w), w[1].stopped), (vec!["bbbbbbbbbbb", "aaaaaaaaaaa"], 30.5));
        let invidious =
            format!(r#"{{"subscriptions":["{A}"],"watch_history":["aaaaaaaaaaa","bbbbbbbbbbb"],"playlists":[{{"title":"P","videos":["ccccccccccc"]}}]}}"#);
        let b = from(&[("x.json", &invidious)]);
        assert_eq!((b.channels.len(), ids(&b.watched), ids(&b.lists[0].1)), (1, vec!["bbbbbbbbbbb", "aaaaaaaaaaa"], vec!["ccccccccccc"]));
        let piped = r#"{"format":"Piped","version":1,"playlists":[{"name":"Q","type":"playlist","videos":["https://youtube.com/watch?v=ccccccccccc"]}]}"#;
        assert_eq!(ids(&from(&[("x.json", piped)]).lists[0].1), ["ccccccccccc"]);
    }
}
