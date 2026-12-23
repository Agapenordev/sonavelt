//! Subtitles of a video: reading YouTube's file of them, and which belong to a moment.

use crate::sources;

#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub from: f64,
    pub to: f64,
    pub text: String,
}

/// One language a video has subtitles in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Caption {
    pub lang: String,
    /// "English", "English (auto-generated)"
    pub name: String,
    pub auto: bool,
    pub url: String,
}

impl Caption {
    /// What's remembered of it: the language, and whether it's the one YouTube heard.
    pub fn key(&self) -> String {
        if self.auto { format!("{}:auto", self.lang) } else { self.lang.clone() }
    }
}

/// The one to show for what you chose on another video: the same kind if there is one, in the nearest dialect.
pub fn pick<'a>(all: &'a [Caption], key: &str) -> Option<&'a Caption> {
    let (lang, auto) = key.strip_suffix(":auto").map_or((key, false), |l| (l, true));
    let short = |s: &str| s.split('-').next().unwrap_or_default().to_owned();
    let same = |c: &&Caption| c.lang == lang;
    let near = |c: &&Caption| short(&c.lang) == short(lang);
    all.iter().filter(near).min_by_key(|c| (c.auto != auto, !same(c)))
}

/// Blocks: call from a worker thread.
pub fn load(url: &str) -> Option<Vec<Cue>> {
    let answer = sources::PLAYER.get(url).timeout(std::time::Duration::from_secs(12)).call().ok()?;
    // into_string stops at 10 MB: a day of speech, more than any video needs
    Some(parse(&answer.into_string().ok()?)).filter(|c| !c.is_empty())
}

fn parse(xml: &str) -> Vec<Cue> {
    let read = |part: &str| {
        let (tag, rest) = part.split_once('>')?;
        let attr = |name: &str| tag.split_once(&format!("{name}=\""))?.1.split('"').next()?.parse::<f64>().ok();
        let from = attr("start")?;
        // escaped twice: once as text, once as XML
        let text = crate::youtube::entities(&crate::youtube::entities(rest.split("</text>").next()?));
        let text = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
        (!text.is_empty()).then(|| Cue { from, to: from + attr("dur").unwrap_or(3.0), text })
    };
    xml.split("<text ").skip(1).filter_map(read).collect()
}

/// What to show at `at`: the last one said, under the one before while that still lasts. Those YouTube heard overlap.
pub fn at(cues: &[Cue], at: f64) -> &[Cue] {
    let end = cues.partition_point(|c| c.from <= at);
    let live = |i: usize| cues[i].to > at;
    let start = match end {
        0 => 0,
        _ if !live(end - 1) => end,
        1 => 0,
        _ if live(end - 2) => end - 2,
        _ => end - 1,
    };
    &cues[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_and_shown_by_time() {
        let cues = parse(
            r#"<?xml version="1.0"?><transcript><text start="0.5" dur="2">Don&amp;#39;t
 stop</text><text start="2" dur="3">two</text><text start="4" dur="1"> </text><text start="9" dur="1">last</text></transcript>"#,
        );
        assert_eq!(cues.len(), 3);
        assert_eq!(cues[0].text, "Don't\nstop");
        let shown = |t| at(&cues, t).iter().map(|c| c.text.as_str()).collect::<Vec<_>>();
        assert!(shown(0.1).is_empty() && shown(6.0).is_empty() && shown(20.0).is_empty());
        assert_eq!(shown(1.0), ["Don't\nstop"]);
        assert_eq!(shown(2.2), ["Don't\nstop", "two"]);
        assert_eq!(shown(3.0), ["two"]);
        assert_eq!(shown(9.0), ["last"]);
    }

    #[test]
    fn your_language_is_found_again_in_the_same_kind_first() {
        let c = |lang: &str, auto| Caption { lang: lang.into(), auto, ..Default::default() };
        let all = [c("de", false), c("en", true), c("en-GB", false)];
        assert_eq!(pick(&all, "en").unwrap().lang, "en-GB");
        assert_eq!(pick(&all[..2], "en-US").unwrap().lang, "en");
        assert_eq!(pick(&all, "en:auto").unwrap().key(), "en:auto");
        assert!(pick(&all, "fr").is_none());
    }
}
