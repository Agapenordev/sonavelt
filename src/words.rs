//! Lyrics word by word: LRCLIB's timings of them (a "Lyricsfile", which is a small YAML), and a line with what's sung lit.

use crate::rtl;
use eframe::egui::{Color32, FontId, Galley, Painter, Pos2, Rect, pos2, vec2};
use std::sync::Arc;

/// One word of a line, or a part of one that's sung on its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Word {
    /// When it's sung, in seconds after its line begins
    from: f64,
    to: f64,
    /// The letters of the line up to its end
    end: usize,
}

#[derive(Default, Debug)]
struct Item {
    text: Option<String>,
    from: Option<f64>,
    to: Option<f64>,
}

/// A text as YAML writes it: plain, 'quoted' or "quoted with escapes".
fn text(s: &str) -> Option<String> {
    if s.starts_with('"') {
        return serde_json::from_str(s).ok();
    }
    match s.strip_prefix('\'') {
        Some(s) => Some(s.strip_suffix('\'')?.replace("''", "'")),
        // a block of several lines, which no word is
        None => (!s.starts_with(['|', '>'])).then(|| s.to_owned()),
    }
}

/// The lines of a Lyricsfile, each with its words.
fn read(file: &str) -> Vec<(Item, Vec<Item>)> {
    let mut lines: Vec<(Item, Vec<Item>)> = vec![];
    // the column a line's own keys are in: its words' are further in
    let mut own = None;
    for l in file.lines().skip_while(|l| l.trim_end() != "lines:").skip(1) {
        let key = l.trim_start_matches([' ', '-']);
        let column = l.len() - key.len();
        if key.is_empty() {
            continue;
        }
        let own = *own.get_or_insert(column);
        if column < own {
            break;
        }
        if l.trim_start().starts_with("- ") {
            match lines.last_mut() {
                Some((_, words)) if column > own => words.push(Item::default()),
                _ => lines.push(Default::default()),
            }
        }
        let (Some((key, value)), Some((line, words))) = (key.split_once(':'), lines.last_mut()) else { continue };
        let item = match words.last_mut() {
            Some(word) if column > own => word,
            _ => line,
        };
        let value = value.trim();
        let secs = || value.parse::<f64>().ok().filter(|ms| ms.is_finite() && *ms >= 0.0).map(|ms| ms / 1000.0);
        match key {
            "text" => item.text = text(value),
            "start_ms" => item.from = secs(),
            "end_ms" => item.to = secs(),
            _ => {}
        }
    }
    lines
}

/// A line as a Lyricsfile has it: when it's sung, its text and its words.
type Line = (f64, String, Vec<Word>);

fn sheet(file: &str) -> Vec<Line> {
    let line = |(l, items): (Item, Vec<Item>)| -> Option<Line> {
        let start = l.from?;
        let starts: Vec<f64> = items.iter().map_while(|w| w.from).collect();
        let mut said = String::new();
        let mut words: Vec<Word> = vec![];
        for (i, w) in items.iter().enumerate().take_while(|_| starts.len() == items.len()) {
            said.push_str(w.text.as_deref()?);
            let from = (starts[i] - start).max(words.last().map_or(0.0, |l| l.to));
            // a word lasts to the next one when nothing says otherwise
            let to = w.to.or(starts.get(i + 1).copied()).or(l.to).unwrap_or(starts[i] + 0.4);
            words.push(Word { from, to: (to - start).max(from), end: said.trim_start().chars().count() });
        }
        let text = l.text?.trim().to_owned();
        let words = if said.trim() == text { words } else { vec![] };
        Some((start, text, words))
    };
    let mut lines: Vec<Line> = read(file).into_iter().filter_map(line).collect();
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

fn letters(s: &str) -> impl Iterator<Item = char> {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase)
}

/// Lyrics with their words timed.
pub struct Sheet {
    pub lines: Vec<(f64, String)>,
    pub words: Vec<Vec<Word>>,
    /// How many of the lines timed by hand it agrees with
    agrees: usize,
}

/// A Lyricsfile moved to where these lines have it. They were timed by hand, while words are timed by a program and
/// sometimes to another recording, or lose their place on the way: None when too few lines are where they should be.
pub fn fit(file: &str, by_hand: &[(f64, String)]) -> Option<Sheet> {
    let lines = sheet(file);
    // every letter of the file, and when the words that begin with one are sung
    let (mut all, mut at) = (vec![], vec![]);
    for (n, (start, text, words)) in lines.iter().enumerate() {
        let mut done = 0;
        for w in words {
            let word: String = text.chars().skip(done).take(w.end - done).collect();
            done = w.end;
            for (i, c) in letters(&word).enumerate() {
                all.push(c);
                at.push((i == 0).then_some((start + w.from, n)));
            }
        }
    }
    let openings: Vec<(f64, Vec<char>)> =
        by_hand.iter().map(|(t, s)| (*t, letters(s).take(12).collect::<Vec<_>>())).filter(|(_, opening)| opening.len() > 3).collect();
    // each line's opening words where the file has them nearest to its time: when, how far off, and in which of its lines
    let found = |off: f64| -> Vec<(f64, f64, usize)> {
        let nearest = |(t, opening): &(f64, Vec<char>)| {
            let places = all.windows(opening.len()).enumerate().filter(|(_, w)| w == opening).filter_map(|(i, _)| at[i]);
            places.map(|(there, n)| (*t, there - t, n)).min_by(|a, b| (a.1 - off).abs().total_cmp(&(b.1 - off).abs()))
        };
        openings.iter().filter_map(nearest).collect()
    };
    let middle = |found: &[(f64, f64, usize)]| {
        let mut off: Vec<f64> = found.iter().map(|f| f.1).collect();
        off.sort_by(f64::total_cmp);
        off.get(off.len() / 2).copied()
    };
    let found = found(middle(&found(0.0))?);
    let off = middle(&found)?;
    let agrees = found.iter().filter(|f| (f.1 - off).abs() < 0.7).count();
    if agrees < 4 || agrees * 2 < openings.len() || agrees * 5 < found.len() * 4 {
        return None;
    }
    // a hand is late or early by some tenths of a second; more is another beginning of the recording
    let moved = if off.abs() < 0.5 { 0.0 } else { off };
    let mut sheet = Sheet { lines: vec![], words: vec![], agrees };
    let mut last = 0.0;
    for (n, (start, text, words)) in lines.into_iter().enumerate() {
        let wrong = found.iter().find(|f| f.2 == n && (f.1 - off).abs() > 1.2);
        let at = wrong.map_or(start - moved, |f| f.0).max(last);
        last = at;
        sheet.lines.push((at, text));
        sheet.words.push(if wrong.is_some() { vec![] } else { words });
    }
    Some(sheet)
}

/// The one of these files that goes best with the lines timed by hand.
pub fn best<'a>(files: impl Iterator<Item = &'a str>, by_hand: &[(f64, String)]) -> Option<Sheet> {
    let mut seen: Vec<&str> = vec![];
    // several entries of a song have the same one
    files
        .filter(|f| {
            !seen.contains(f) && {
                seen.push(f);
                true
            }
        })
        .filter_map(|f| fit(f, by_hand))
        .max_by_key(|s| s.agrees)
}

/// How many letters of the line are sung `at` seconds into it, the last one in part.
pub fn sung(words: &[Word], at: f64) -> f32 {
    let mut before = 0;
    for w in words {
        if at < w.to {
            let part = ((at - w.from) / (w.to - w.from).max(0.01)).clamp(0.0, 1.0) as f32;
            return before as f32 + (w.end - before) as f32 * part;
        }
        before = w.end;
    }
    before as f32
}

/// How wide the edge between sung and not yet is.
const EDGE: f32 = 14.0;

/// `galley` at `pos` with its first `sung` letters in `lit`, the others in `dim`.
pub fn paint(p: &Painter, pos: Pos2, galley: &Arc<Galley>, sung: f32, dim: Color32, lit: Color32) {
    p.galley_with_override_text_color(pos, galley.clone(), dim);
    let mirrored = rtl::has(galley.text());
    let mut left = sung;
    for row in &galley.rows {
        let n = row.glyphs.len() as f32;
        let r = row.rect().translate(pos.to_vec2());
        let whole = left.min(n);
        left -= n;
        if whole <= 0.0 {
            break;
        }
        // the letters of the others lie in reading order; those of these were put in order word by word, so by the width
        let wide = if mirrored || whole >= n {
            r.width() * whole / n
        } else {
            let x = |i: usize| row.glyphs.get(i).map_or(row.size.x, |g| g.pos.x);
            let i = whole as usize;
            x(i) + (x(i + 1) - x(i)) * whole.fract()
        };
        let clip = |from: f32, to: f32| {
            let x = |v: f32| if mirrored { r.right() - v } else { r.left() + v };
            Rect::from_two_pos(pos2(x(from), r.top()), pos2(x(to), r.bottom())).expand2(vec2(0.0, 4.0))
        };
        let draw = |rect: Rect, color: Color32| p.with_clip_rect(rect.intersect(p.clip_rect())).galley_with_override_text_color(pos, galley.clone(), color);
        if whole >= n {
            draw(clip(-4.0, r.width() + 4.0), lit);
            continue;
        }
        let solid = (wide - EDGE / 2.0).max(0.0);
        draw(clip(-4.0, solid), lit);
        let step = (wide + EDGE / 2.0 - solid) / 7.0;
        for i in 0..7 {
            let from = solid + step * i as f32;
            draw(clip(from, from + step), dim.lerp_to_gamma(lit, 1.0 - (i as f32 + 0.5) / 7.0));
        }
    }
}

/// A line of lyrics broken into rows, with its words in reading order.
pub fn layout(p: &Painter, line: &str, font: FontId, max: f32) -> Arc<Galley> {
    let line = if rtl::has(line) { rtl::arranged(p, line, &font, max, usize::MAX) } else { line.to_owned() };
    p.layout(line, font, Color32::WHITE, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"version: "1.0"
metadata:
  title: 'Song: one'
lines:
- text: "I can't sleep until "
  start_ms: 10004
  end_ms: 12000
  words:
  - text: "I "
    start_ms: 10004
    end_ms: 10200
  - text: "can't "
    start_ms: 10200
    end_ms: 10600
  - text: "sleep "
    start_ms: 10900
    end_ms: 11200
  - text: un
    start_ms: 11200
    end_ms: 11400
  - text: 'til '
    start_ms: 11400
    end_ms: 12000
- text: No words here
  start_ms: 13000
  end_ms: 14000
- text: "\"Quoted\" "
  start_ms: 15000
  words:
  - text: "\"Quoted\" "
    start_ms: 15000
    end_ms: 15500
  end_ms: 16000
plain: |
  - text: x
"#;

    fn by_hand(lines: &[(f64, &str)]) -> Vec<(f64, String)> {
        lines.iter().map(|(t, s)| (*t, s.to_string())).collect()
    }

    #[test]
    fn reads_lines_and_their_words() {
        let s = sheet(FILE);
        assert_eq!(s.iter().map(|l| (l.1.as_str(), l.2.len())).collect::<Vec<_>>(), [("I can't sleep until", 5), ("No words here", 0), ("\"Quoted\"", 1)]);
        assert_eq!(s[0].2.iter().map(|w| w.end).collect::<Vec<_>>(), [2, 8, 14, 16, 20]);
        assert!((s[0].2[1].from - 0.196).abs() < 1e-9);
        assert!(sheet("").is_empty() && sheet("lines:\n- text: |\n  start_ms: 10000\n  words:\n  - text: >\n").is_empty());
        // words without an end last to the next one, the last one to the line's
        let s = sheet("lines:\n- text: a b\n  start_ms: 1000\n  end_ms: 3000\n  words:\n  - text: 'a '\n    start_ms: 1000\n  - text: b\n    start_ms: 1500\n");
        assert_eq!(s[0].2, [Word { from: 0.0, to: 0.5, end: 2 }, Word { from: 0.5, to: 2.0, end: 3 }]);
    }

    #[test]
    fn letters_light_up_as_they_are_sung() {
        let w = &sheet(FILE)[0].2;
        assert_eq!(sung(w, -0.5), 0.0);
        assert!((sung(w, 0.098) - 1.0).abs() < 0.01, "half of a word");
        assert_eq!(sung(w, 0.7), 8.0, "between two words");
        assert_eq!(sung(w, 60.0), 20.0);
    }

    #[test]
    fn times_out_of_order_never_go_back() {
        let file = "lines:\n- text: a b\n  start_ms: 1000\n  words:\n  - text: 'a '\n    start_ms: 1500\n    end_ms: 1200\n  - text: b\n    start_ms: 1100\n    end_ms: 1300\n";
        let w = &sheet(file)[0].2;
        assert_eq!(w.len(), 2);
        assert!(w[0].from <= w[0].to && w[0].to <= w[1].from && w[1].from <= w[1].to, "{w:?}");
    }

    /// A file of two-word lines at these times.
    fn timed(lines: &[(f64, &str)]) -> String {
        let line = |(t, s): &(f64, &str)| {
            let (a, b) = s.split_once(' ').unwrap();
            let ms = t * 1000.0;
            format!(
                "- text: {s}\n  start_ms: {ms}\n  end_ms: {}\n  words:\n  - text: '{a} '\n    start_ms: {ms}\n  - text: {b}\n    start_ms: {}\n",
                ms + 900.0,
                ms + 400.0
            )
        };
        format!("lines:\n{}", lines.iter().map(line).collect::<String>())
    }

    #[test]
    fn words_go_where_the_lines_were_timed_by_hand() {
        let song = [(10.0, "Hello darkness"), (14.0, "Mountains calling"), (18.0, "Rivers running"), (22.0, "Hello darkness"), (26.0, "Goodnight moon")];
        let hand = by_hand(&song);
        let shifted = |by: f64| song.map(|(t, s)| (t + by, s));
        // tenths of a second are the hand's; a second and more is another beginning
        assert_eq!(fit(&timed(&shifted(0.3)), &hand).unwrap().lines[0].0, 10.3);
        let s = fit(&timed(&shifted(3.0)), &hand).unwrap();
        assert!(s.lines.iter().zip(&hand).all(|(a, b)| (a.0 - b.0).abs() < 1e-6) && s.words.iter().all(|w| w.len() == 2));
        // a line that lost its place goes back to it, without its words
        let mut one = song;
        one[2].0 = 21.0;
        let s = fit(&timed(&one), &hand).unwrap();
        assert_eq!((s.lines[2].0, s.words[2].len(), s.words[3].len()), (18.0, 0, 2));
        // another recording, and another song
        let slower = [(10.0, 0), (16.0, 1), (22.0, 2), (28.0, 3), (34.0, 4)].map(|(t, i)| (t, song[i].1));
        assert!(fit(&timed(&slower), &hand).is_none());
        assert!(fit(&timed(&song.map(|(t, _)| (t, "Something else"))), &hand).is_none());
        assert!(fit("", &hand).is_none() && fit(&timed(&song), &[]).is_none());
        // lines broken elsewhere, with a word written otherwise
        let broken = by_hand(&[(10.0, "Hello darkness Mountains calling"), (18.0, "Rivers runnin'"), (22.0, "Hello darkness"), (26.0, "Goodnight moon")]);
        assert_eq!(fit(&timed(&song), &broken).unwrap().lines.len(), 5);
        let files = [timed(&slower), timed(&one), timed(&song)];
        assert_eq!(best(files.iter().map(String::as_str), &hand).unwrap().agrees, 5);
    }
}
