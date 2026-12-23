//! The YouTube side's history: what you watched, day by day, with a search and a way to pause or clear it.

use super::*;
use clips::{block, clip_row, frame, menu_button, strip, title, topic_chip};
use lists::window;
use tube::Do;
use youtube::Clip;

/// A video's row, and a Short's card
const TALL: f32 = 128.0;
const CARD: Vec2 = vec2(152.0, 326.0);
const KINDS: [(&str, Kind); 4] = [("All", Kind::All), ("Videos", Kind::Videos), ("Shorts", Kind::Shorts), ("Not finished", Kind::Unfinished)];

#[derive(Default, Clone, Copy, PartialEq)]
enum Kind {
    #[default]
    All,
    Videos,
    Shorts,
    Unfinished,
}

impl Kind {
    fn has(self, c: &Clip) -> bool {
        match self {
            Kind::All => true,
            Kind::Videos => !c.is_short(),
            Kind::Shorts => c.is_short(),
            Kind::Unfinished => !c.is_short() && c.stopped >= 10.0 && c.stopped < c.length * 0.9,
        }
    }
}

/// What the page is narrowed to.
#[derive(Default)]
pub(crate) struct Past {
    kind: Kind,
    find: String,
    /// Asking whether to clear it all
    clearing: bool,
}

/// A piece of the page, by the places of its videos in the history.
#[derive(Debug, PartialEq)]
enum Part {
    Day(String),
    Row(usize),
    Shorts(Vec<usize>),
}

impl Part {
    fn tall(&self) -> f32 {
        match self {
            Part::Day(_) => 52.0,
            Part::Row(_) => TALL,
            Part::Shorts(_) => CARD.y + 44.0,
        }
    }
}

/// When each was watched. One that doesn't say was watched no earlier than the one after it; 0 when none after it does.
fn times(clips: &[Clip]) -> Vec<u64> {
    let mut last = 0;
    let mut out: Vec<u64> = clips
        .iter()
        .rev()
        .map(|c| {
            last = if c.seen > 0 { c.seen } else { last };
            last
        })
        .collect();
    out.reverse();
    out
}

/// Newest first, those of one time as they were.
pub(crate) fn by_time(clips: &mut Vec<Clip>) {
    let mut all: Vec<(u64, Clip)> = times(clips).into_iter().zip(std::mem::take(clips)).collect();
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    clips.extend(all.into_iter().map(|(_, c)| c));
}

/// The page in order: each day's videos, then its Shorts on one line.
fn parts(clips: &[Clip], past: &Past, now: u64, offset: i64) -> Vec<Part> {
    let find = past.find.to_lowercase();
    let words: Vec<&str> = find.split_whitespace().collect();
    let fits =
        |c: &Clip| past.kind.has(c) && (words.is_empty() || words.iter().all(|w| c.title.to_lowercase().contains(w) || c.channel.to_lowercase().contains(w)));
    let mut days: Vec<(String, Vec<usize>, Vec<usize>)> = vec![];
    for ((i, c), at) in clips.iter().enumerate().zip(times(clips)).filter(|((_, c), _)| fits(c)) {
        let day = if at == 0 { "Earlier".to_owned() } else { when::day(at, now, offset) };
        if days.last().is_none_or(|d| d.0 != day) {
            days.push((day, vec![], vec![]));
        }
        if let Some((_, rows, shorts)) = days.last_mut() {
            if c.is_short() { shorts.push(i) } else { rows.push(i) }
        }
    }
    let of = |(day, rows, shorts): (String, Vec<usize>, Vec<usize>)| {
        let shorts = (!shorts.is_empty()).then_some(Part::Shorts(shorts));
        std::iter::once(Part::Day(day)).chain(rows.into_iter().map(Part::Row)).chain(shorts)
    };
    days.into_iter().flat_map(of).collect()
}

/// A Short: the middle of its still, which is all of it, over its title.
fn short_card(ui: &Ui, art: &mut ArtCache, lib: &Library, c: &Clip, r: Rect, act: &mut Option<Do>) {
    let resp = ui.interact(r, ui.id().with(&c.id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = ui.ctx().animate_bool_with_time(resp.id, ui.rect_contains_pointer(r) || resp.has_focus(), 0.15);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &c.title));
    let p = ui.painter();
    let pic = Rect::from_min_size(r.min, vec2(r.width(), r.width() * 16.0 / 9.0));
    art_img(p, art, &frame(c), pic, 10);
    p.rect_filled(pic, 10, white((16.0 * h) as u8));
    block(p, pic.left_bottom() + vec2(0.0, 10.0), &c.title, FontId::new(13.5, semibold()), TEXT, r.width() - 24.0, 2);
    menu_button(ui, lib, c, pos2(r.right() - 10.0, pic.bottom() + 19.0), &resp, h, "history", act);
    if resp.clicked() {
        *act = Some(Do::Open(c.clone()));
    }
}

impl App {
    pub(crate) fn history_page(&mut self, ui: &mut Ui) {
        let mut act = None;
        let area = ui.available_rect_before_wrap();
        // beside the videos where there's room, else over them
        let beside = area.width() > 940.0;
        let main = if beside { Rect::from_min_max(area.min, area.max - vec2(320.0, 0.0)) } else { area };
        let page = ui;
        let ui = &mut page.new_child(egui::UiBuilder::new().max_rect(main));
        ui.horizontal(|ui| {
            title(ui, "History");
            if !beside {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| self.history_tools(ui, false));
            }
        });
        ui.add_space(12.0);
        let chips = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (name, kind) in KINDS {
                if topic_chip(ui, name, self.tube.past.kind == kind) {
                    self.tube.past.kind = kind;
                }
            }
        });
        if beside {
            // the search field is level with the chips
            let r = Rect::from_min_max(pos2(area.right() - 284.0, chips.response.rect.top()), area.max - vec2(12.0, 0.0));
            self.history_tools(&mut page.new_child(egui::UiBuilder::new().max_rect(r)), true);
        }
        ui.add_space(8.0);
        let parts = parts(&self.lib.watched, &self.tube.past, unix_now(), when::offset());
        if parts.is_empty() {
            // in the middle of the whole page, not of the part beside the search
            let under = Rect::from_min_max(pos2(area.left(), ui.cursor().top() + 96.0), area.max);
            let ui = &mut page.new_child(egui::UiBuilder::new().max_rect(under));
            empty::scene(ui, empty::Ghost::Look, "No videos found", 216.0, self.aura.accent, self.lib.settings.motion);
            self.clear_window(ui.ctx());
            return;
        }
        egui::ScrollArea::vertical().id_salt("history").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for part in &parts {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, part.tall()), Sense::hover());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let child = |salt, r| egui::UiBuilder::new().id_salt(salt).max_rect(r);
                match part {
                    Part::Day(name) => text(ui.painter(), r.min + vec2(0.0, 18.0), name, 18.0, TEXT, r.width(), semibold()),
                    Part::Row(i) => {
                        let c = &self.lib.watched[*i];
                        let r = Rect::from_min_max(r.min, r.max - vec2(0.0, 12.0));
                        clip_row(&mut ui.new_child(child(c.id.as_str(), r)), &mut self.art, &self.lib, c, 206.0, "history", &mut act);
                    }
                    Part::Shorts(all) => {
                        text(ui.painter(), r.min + vec2(0.0, 6.0), "Shorts", 15.0, TEXT2, r.width(), semibold());
                        let line = Rect::from_min_max(r.min + vec2(0.0, 36.0), r.max);
                        // a line keeps its place when more are watched
                        let own = all.last().map_or("", |i| self.lib.watched[*i].id.as_str());
                        strip(&mut ui.new_child(child("shorts", line)), own, all.len(), CARD, CARD.x * 8.0 / 9.0, |ui, i, r| {
                            short_card(ui, &mut self.art, &self.lib, &self.lib.watched[all[i]], r, &mut act)
                        });
                    }
                }
            }
            ui.add_space(24.0 + self.under_mini());
        });
        self.clear_window(ui.ctx());
        if let Some(what) = act {
            self.act(what);
        }
    }

    /// A search in the history, clearing it and pausing it: in a column, or as marks on one line.
    fn history_tools(&mut self, ui: &mut Ui, column: bool) {
        let paused = self.lib.settings.pause_history;
        let (ic, pause) = if paused { (icon::PLAY, "Resume history") } else { (icon::PAUSE, "Pause history") };
        let find = &mut self.tube.past.find;
        let (clear, toggle);
        if column {
            ui.add_sized([ui.available_width(), 34.0], input(find, &format!("{}  Search history", icon::MAGNIFYING_GLASS), f32::INFINITY, 14.0));
            ui.add_space(8.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            clear = side::step(ui, icon::TRASH, "Clear history");
            toggle = side::step(ui, ic, pause);
        } else {
            ui.add_space(12.0);
            clear = icon_btn(ui, icon::TRASH, None, 36.0).on_hover_text("Clear history").clicked();
            toggle = icon_btn(ui, ic, None, 36.0).on_hover_text(pause).clicked();
            ui.add(input(find, &format!("{}  Search history", icon::MAGNIFYING_GLASS), 220.0, 14.0));
        }
        self.tube.past.clearing |= clear;
        if toggle {
            self.lib.settings.pause_history = !paused;
            self.lib.save();
            self.toast(if paused { "History is on again" } else { "History is paused" });
        }
    }

    fn clear_window(&mut self, ctx: &egui::Context) {
        if !self.tube.past.clearing {
            return;
        }
        let (mut clear, mut cancel) = (false, false);
        let closed = window(ctx, "clear-history", 360.0, |ui| {
            ui.label(RichText::new("Clear history?").font(FontId::new(22.0, semibold())).color(TEXT));
            ui.add_space(6.0);
            ui.label(RichText::new("This can't be undone").size(14.0).color(TEXT2));
            ui.add_space(20.0);
            ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                clear = pill(ui, "Clear", TEXT, INK).clicked();
                cancel = pill(ui, "Cancel", white(26), TEXT).clicked();
            });
        });
        if clear {
            self.lib.watched.clear();
            self.lib.save();
        }
        self.tube.past.clearing = !(clear || cancel || closed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86400;

    fn clip(id: &str, seen: u64) -> Clip {
        Clip { id: id.into(), title: format!("About {id}"), length: 600.0, seen, ..Default::default() }
    }

    #[test]
    fn days_have_their_videos_then_their_shorts() {
        let now = 30 * DAY + 100;
        let short = |id: &str, seen| Clip { short: true, ..clip(id, seen) };
        // the first is from before times were kept, so it's of the day of the next
        let all = [clip("a", 0), short("s", now), clip("b", now), clip("c", now - DAY), short("t", 0), clip("d", 0)];
        let day = |s: &str| Part::Day(s.into());
        let shown = |kind, find: &str| parts(&all, &Past { kind, find: find.into(), clearing: false }, now, 0);
        assert_eq!(
            shown(Kind::All, ""),
            [
                day("Today"),
                Part::Row(0),
                Part::Row(2),
                Part::Shorts(vec![1]),
                day("Yesterday"),
                Part::Row(3),
                day("Earlier"),
                Part::Row(5),
                Part::Shorts(vec![4])
            ]
        );
        assert_eq!(shown(Kind::Shorts, ""), [day("Today"), Part::Shorts(vec![1]), day("Earlier"), Part::Shorts(vec![4])]);
        assert_eq!(shown(Kind::All, "ABOUT c"), [day("Yesterday"), Part::Row(3)]);
        assert!(shown(Kind::Unfinished, "").is_empty() && shown(Kind::Videos, "nothing").is_empty());
    }

    #[test]
    fn an_import_falls_into_place_by_its_times() {
        let mut all = vec![clip("new", 0), clip("b", 20), clip("old", 0), clip("c", 30), clip("d", 10)];
        by_time(&mut all);
        assert_eq!(all.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["old", "c", "new", "b", "d"]);
    }
}
