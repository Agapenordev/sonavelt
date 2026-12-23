//! Arabic and Hebrew in reading order. egui shapes their words but lays words out left to right, so a line's first
//! word would be read last: here a text is broken into lines, and each line's words put where they belong.

use eframe::egui::{Color32, FontId, Painter};

pub fn has(s: &str) -> bool {
    s.chars().any(is_rtl)
}

fn is_rtl(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}')
}

/// Which way a word runs; None for one of signs only.
fn rightward(word: &str) -> Option<bool> {
    word.chars().find_map(|c| if is_rtl(c) { Some(true) } else { c.is_alphanumeric().then_some(false) })
}

/// Stands for "…" among a line's words
pub const CUT: usize = usize::MAX;

/// The words of each line, by number, in the order to draw them from the left. `widths` are the words', and a last one
/// for "…", which ends a text that needs more than `rows`.
pub fn lines(words: &[&str], widths: &[f32], space: f32, max: f32, rows: usize) -> Vec<Vec<usize>> {
    let base = words.iter().find_map(|w| rightward(w)).unwrap_or(false);
    let mut lines: Vec<Vec<usize>> = vec![];
    let mut x = f32::INFINITY;
    for (i, w) in widths.iter().take(words.len()).enumerate() {
        if x + space + w > max {
            if lines.len() == rows {
                let line = lines.last_mut().unwrap();
                while line.len() > 1 && x + space + widths[words.len()] > max {
                    x -= space + widths[line.pop().unwrap()];
                }
                line.push(CUT);
                break;
            }
            lines.push(vec![]);
            x = -space;
        }
        lines.last_mut().unwrap().push(i);
        x += space + w;
    }
    lines.iter().map(|l| in_order(words, l, base)).collect()
}

fn in_order(words: &[&str], line: &[usize], base: bool) -> Vec<usize> {
    let way = |i: &usize| words.get(*i).and_then(|w| rightward(w));
    // signs between two words that run the same way go with them, others with the text
    let ways: Vec<bool> = (0..line.len())
        .map(|n| {
            way(&line[n]).unwrap_or_else(|| {
                let (before, after) = (line[..n].iter().rev().find_map(way), line[n + 1..].iter().find_map(way));
                if before == after { before.unwrap_or(base) } else { base }
            })
        })
        .collect();
    let mut runs: Vec<Vec<usize>> = vec![];
    for (n, i) in line.iter().enumerate() {
        if n == 0 || ways[n] != ways[n - 1] {
            runs.push(vec![]);
        }
        let run = runs.last_mut().unwrap();
        if ways[n] { run.insert(0, *i) } else { run.push(*i) }
    }
    if base {
        runs.reverse();
    }
    runs.concat()
}

/// `lines` for words in `font`.
pub fn fit(p: &Painter, words: &[&str], font: &FontId, max: f32, rows: usize) -> Vec<Vec<usize>> {
    let width = |s: &str| p.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size().x;
    let widths: Vec<f32> = words.iter().copied().chain(["…"]).map(width).collect();
    lines(words, &widths, width("a a") - 2.0 * width("a"), max, rows)
}

/// A word with the signs around it on the sides they're read from: egui draws the ones that open it on its left.
pub fn turned(word: &str) -> String {
    let core = word.trim_matches(|c: char| !c.is_alphanumeric() && !is_rtl(c));
    if rightward(word) != Some(true) || core.len() == word.len() {
        return word.to_owned();
    }
    let (before, after) = word.split_once(core).unwrap_or_default();
    let turn =
        |s: &str| s.chars().rev().map(|c| "()[]{}<>«»".chars().zip(")(][}{><»«".chars()).find(|(a, _)| *a == c).map_or(c, |(_, b)| b)).collect::<String>();
    turn(after) + core + &turn(before)
}

/// `s` as lines ready to draw.
pub fn arranged(p: &Painter, s: &str, font: &FontId, max: f32, rows: usize) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    let lines = fit(p, &words, font, max, rows);
    lines.iter().map(|l| l.iter().map(|&i| words.get(i).map_or("…".into(), |w| turned(w))).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(s: &str, max: f32, rows: usize) -> Vec<String> {
        let words: Vec<&str> = s.split_whitespace().collect();
        let widths: Vec<f32> = words.iter().copied().chain(["…"]).map(|w| w.chars().count() as f32).collect();
        lines(&words, &widths, 1.0, max, rows).iter().map(|l| l.iter().map(|&i| if i == CUT { "…" } else { words[i] }).collect::<Vec<_>>().join(" ")).collect()
    }

    #[test]
    fn the_first_word_is_on_the_right() {
        assert_eq!(draw("אא בב גג", 99.0, 1), ["גג בב אא"]);
        // Latin words and numbers inside keep their own order
        assert_eq!(draw("אא New York 5 בב", 99.0, 1), ["בב New York 5 אא"]);
        assert_eq!(draw("אא | בב", 99.0, 1), ["בב | אא"]);
    }

    #[test]
    fn a_latin_text_keeps_its_order_around_other_words() {
        assert_eq!(draw("Al Jazeera אא בב - live", 99.0, 1), ["Al Jazeera בב אא - live"]);
        assert_eq!(draw("only latin words", 99.0, 1), ["only latin words"]);
    }

    #[test]
    fn signs_stand_where_the_word_opens_and_ends() {
        assert_eq!(turned("אא:"), ":אא");
        assert_eq!(turned("(אא"), "אא)");
        assert_eq!(turned("(אא)!"), "!(אא)");
        assert_eq!(turned("אא"), "אא");
        assert_eq!(turned("(live)"), "(live)");
        assert_eq!(turned("|"), "|");
    }

    #[test]
    fn a_long_text_breaks_and_ends_in_dots() {
        assert_eq!(draw("אא בב גג דד הה", 5.0, 9), ["בב אא", "דד גג", "הה"]);
        assert_eq!(draw("אא בב גג דד הה", 5.0, 2), ["בב אא", "… גג"]);
        assert_eq!(draw("אאאאאאאא", 5.0, 1), ["אאאאאאאא"]);
        assert!(draw("", 5.0, 1).is_empty());
    }
}
