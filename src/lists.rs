//! The YouTube side's playlists: their pages, putting videos in them, playing them through, and bringing yours along
//! from YouTube or another app.

use super::*;
use clips::{block, clip_row, dotted, frame, title};
use empty::{Ghost, Go};
use library::VideoList;
use takeout::Brought;
use tube::Do;
use youtube::Clip;

/// The videos that play one after another, from a playlist's page.
pub(crate) struct Line {
    pub(crate) name: String,
    /// The page they came from
    pub(crate) view: View,
    pub(crate) clips: Vec<Clip>,
}

impl Line {
    fn at(&self, id: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }
    /// The one `by` places from this one.
    pub(crate) fn near(&self, id: &str, by: isize) -> Option<&Clip> {
        self.clips.get(self.at(id)?.checked_add_signed(by)?)
    }
}

/// The windows of this side, and what's being typed or chosen in them.
#[derive(Default)]
pub(crate) struct Windows {
    /// The video being put in playlists
    saving: Option<Clip>,
    new_name: String,
    /// The playlist getting a name (none yet for a new one), the name so far, and whether it just opened
    naming: Option<(Option<String>, String, bool)>,
    import: Option<Import>,
}

#[derive(Default)]
struct Import {
    link: String,
    found: Option<Brought>,
    /// The one thing it was opened for, by its place in `parts`
    only: Option<usize>,
    /// Which of what was found to take, in the order of `parts`
    skip: [bool; 5],
    problem: Option<String>,
}

/// "3 hr 20 min".
fn long(secs: f64) -> String {
    let min = (secs / 60.0).round() as u64;
    match (min / 60, min % 60) {
        (0, m) => format!("{} min", m.max(1)),
        (h, 0) => format!("{h} hr"),
        (h, m) => format!("{h} hr {m} min"),
    }
}

/// "1,250".
fn grouped(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What a file brought, in the order the window lists it.
fn parts(b: &Brought) -> [(&'static str, &'static str, usize); 5] {
    [
        (icon::MONITOR_PLAY, "Subscriptions", b.channels.len()),
        (icon::QUEUE, "Playlists", b.lists.len()),
        (icon::CLOCK, "Watch later", b.later.len()),
        (icon::THUMBS_UP, "Liked videos", b.liked.len()),
        (icon::CLOCK_COUNTER_CLOCKWISE, "History", b.watched.len()),
    ]
}

/// Puts what isn't there yet at the end.
fn join(to: &mut Vec<Clip>, new: Vec<Clip>) {
    let known: HashSet<String> = to.iter().map(|c| c.id.clone()).collect();
    to.extend(new.into_iter().filter(|c| !known.contains(&c.id)));
}

/// Adds what was found to the library. What's there already stays as it is.
fn bring(lib: &mut Library, b: Brought) {
    let known: HashSet<String> = lib.channels.iter().map(|c| c.id.clone()).collect();
    lib.channels.extend(b.channels.into_iter().filter(|c| !known.contains(&c.id)));
    // the first of the file ends up first
    for (name, clips) in b.lists.into_iter().rev() {
        join(&mut lib.video_list(&name).clips, clips);
    }
    join(&mut lib.watch_later, b.later);
    join(&mut lib.liked, b.liked);
    let when: HashMap<String, u64> = b.watched.iter().filter(|c| c.seen > 0).map(|c| (c.id.clone(), c.seen)).collect();
    for c in lib.watched.iter_mut().filter(|c| c.seen == 0) {
        c.seen = when.get(&c.id).copied().unwrap_or(0);
    }
    join(&mut lib.watched, b.watched);
    history::by_time(&mut lib.watched);
    lib.watched.truncate(library::WATCHED);
}

pub(crate) fn window_frame() -> egui::Frame {
    egui::Frame::new().fill(MENU).corner_radius(20).inner_margin(24).stroke(Stroke::new(1.0, HAIR))
}

pub(crate) fn window(ctx: &egui::Context, id: &str, w: f32, add: impl FnOnce(&mut Ui)) -> bool {
    let m = egui::Modal::new(egui::Id::new(id)).frame(window_frame()).show(ctx, |ui| {
        ui.set_width(w);
        add(ui)
    });
    m.should_close()
}

/// A row that can be ticked.
fn tick_row(ui: &mut Ui, on: bool, ic: &str, label: &str, note: &str) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.15);
    let p = ui.painter();
    p.rect_filled(r, 10, white((13.0 * h) as u8));
    let tick = Rect::from_center_size(r.left_center() + vec2(22.0, 0.0), Vec2::splat(20.0));
    p.rect_filled(tick, 6, TEXT.gamma_multiply(t));
    p.rect_stroke(tick, 6, Stroke::new(1.5, lerp(white(90), TEXT, t)), egui::StrokeKind::Inside);
    p.text(tick.center(), egui::Align2::CENTER_CENTER, icon::CHECK, FontId::proportional(14.0), INK.gamma_multiply(t));
    p.text(r.left_center() + vec2(56.0, 0.0), egui::Align2::CENTER_CENTER, ic, FontId::proportional(18.0), TEXT2);
    let side = p.layout_no_wrap(note.to_owned(), FontId::proportional(13.0), MUTED);
    let w = r.width() - 80.0 - side.size().x - 28.0;
    p.galley(pos2(r.right() - 12.0 - side.size().x, r.center().y - side.size().y / 2.0), side, MUTED);
    text(p, r.left_center() + vec2(80.0, -10.0), label, 15.0, TEXT, w, FontFamily::Proportional);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// A playlist's face: its first video, with the edges of the ones behind it.
fn stack(p: &egui::Painter, art: &mut ArtCache, clips: &[Clip], r: Rect, radius: u8) {
    for (inset, up, a) in [(16.0, 8.0, 26), (8.0, 4.0, 48)] {
        let edge = Rect::from_min_max(pos2(r.left() + inset, r.top() - up), pos2(r.right() - inset, r.top() + 12.0));
        p.rect_filled(edge, radius, white(a));
    }
    p.rect_filled(r, radius, MENU);
    match clips.first() {
        Some(c) => art_img(p, art, &frame(c), r, radius),
        None => drop(p.text(r.center(), egui::Align2::CENTER_CENTER, icon::QUEUE, FontId::proportional(r.height() * 0.24), MUTED)),
    }
}

impl App {
    // ---------- what's in them ----------

    pub(crate) fn clips_of(&mut self, v: &View) -> Option<&mut Vec<Clip>> {
        match v {
            View::Later => Some(&mut self.lib.watch_later),
            View::Liked => Some(&mut self.lib.liked),
            View::Watched => Some(&mut self.lib.watched),
            View::VideoList(id) => self.lib.video_lists.iter_mut().find(|l| l.id == *id).map(|l| &mut l.clips),
            View::LinkedList(id) => self.tube.shelf.linked.get_mut(id)?.as_mut().ok().map(|l| &mut l.clips),
            _ => None,
        }
    }

    fn name_of(&self, v: &View) -> String {
        match v {
            View::Later => "Watch later".into(),
            View::Liked => "Liked videos".into(),
            View::VideoList(id) => self.lib.video_lists.iter().find(|l| l.id == *id).map(|l| l.name.clone()).unwrap_or_default(),
            View::LinkedList(id) => self.tube.shelf.linked.get(id).and_then(|l| Some(l.as_ref().ok()?.name.clone())).unwrap_or_default(),
            _ => "History".into(),
        }
    }

    /// Take a video out of the list whose page is open.
    pub(crate) fn remove_here(&mut self, id: &str) {
        let view = self.view.clone();
        if self.clips_of(&view).is_some_and(|clips| tube::take_out(clips, id)) {
            self.lib.save();
        }
    }

    /// Play a playlist through, from `first` or its beginning.
    pub(crate) fn play_through(&mut self, view: &View, first: Option<Clip>, mix: bool) {
        let asked = self.tube.shelf.asked.clone();
        let Some(clips) = self.clips_of(view) else { return };
        // those that are gone have no name
        let mut clips: Vec<Clip> = clips.iter().filter(|c| !c.title.is_empty() || !asked.contains(&c.id)).cloned().collect();
        if mix {
            shuffle(&mut clips, seed());
        }
        let Some(first) = first.or_else(|| clips.first().cloned()) else { return };
        self.tube.line = Some(Line { name: self.name_of(view), view: view.clone(), clips });
        self.open_clip(first);
    }

    /// Ask what videos are called that came as ids alone, a few at a time: those on this page first.
    pub(crate) fn names_tick(&mut self) {
        if self.tube.side != tube::Side::YouTube || Instant::now() < self.tube.shelf.names_at || self.busy.contains("video-names") {
            return;
        }
        let here = match &self.view {
            View::VideoList(id) => self.lib.video_lists.iter().position(|l| l.id == *id),
            _ => None,
        };
        let lists = &self.lib.video_lists;
        let all = here.map(|i| &lists[i].clips).into_iter().chain([&self.lib.watch_later, &self.lib.liked]).chain(lists.iter().map(|l| &l.clips));
        // a history from Google has names, but not how long the videos are
        let seen = self.lib.watched.iter().filter(|c| c.length <= 0.0);
        let mut some = HashSet::new();
        for c in all.flatten().filter(|c| c.title.is_empty()).chain(seen).filter(|c| !self.tube.shelf.asked.contains(&c.id)) {
            some.insert(c.id.clone());
            if some.len() == 50 {
                break;
            }
        }
        self.tube.shelf.names_at = Instant::now() + Duration::from_secs(2);
        if !some.is_empty() {
            let ids: Vec<String> = some.into_iter().collect();
            self.spawn("video-names", move || {
                let found = youtube::named(&ids);
                Msg::VideoNames(ids, found)
            });
        }
    }

    pub(crate) fn names_found(&mut self, ids: Vec<String>, found: Option<Vec<Clip>>) {
        self.busy.remove("video-names");
        let Some(found) = found else {
            self.tube.shelf.names_at = Instant::now() + Duration::from_secs(60);
            return;
        };
        self.tube.shelf.asked.extend(ids);
        let by_id: HashMap<&str, &Clip> = found.iter().map(|c| (c.id.as_str(), c)).collect();
        let lib = &mut self.lib;
        for c in lib.video_lists.iter_mut().flat_map(|l| &mut l.clips).chain(&mut lib.watch_later).chain(&mut lib.liked) {
            if let Some(f) = by_id.get(c.id.as_str()).filter(|_| c.title.is_empty()) {
                *c = Clip { stopped: c.stopped, ..(*f).clone() };
            }
        }
        for c in lib.watched.iter_mut().filter(|c| c.length <= 0.0) {
            if let Some(f) = by_id.get(c.id.as_str()) {
                *c = Clip { stopped: c.stopped, seen: c.seen, ..(*f).clone() };
                // it says now what you like: the next feed is made with it
                self.tube.shelf.fed = None;
            }
        }
        lib.save();
    }

    pub(crate) fn delete_list(&mut self, id: &str) {
        let Some(i) = self.lib.video_lists.iter().position(|l| l.id == id) else { return };
        let old = self.lib.video_lists.remove(i);
        self.lib.save();
        self.toast(format!("Deleted {}", old.name));
        if self.view == View::VideoList(id.to_owned()) {
            self.set_view(View::VideoLists);
        }
    }

    pub(crate) fn name_list(&mut self, id: Option<String>) {
        let name = id.as_ref().map(|id| self.name_of(&View::VideoList(id.clone()))).unwrap_or_default();
        self.tube.windows.naming = Some((id, name, true));
    }

    pub(crate) fn save_to_lists(&mut self, c: Clip) {
        (self.tube.windows.saving, self.tube.windows.new_name) = (Some(c), String::new());
    }

    /// Keep a playlist that was opened by its link.
    pub(crate) fn keep_linked(&mut self, id: &str) {
        let Some(Ok(l)) = self.tube.shelf.linked.get(id) else { return };
        let (name, clips) = (l.name.clone(), l.clips.clone());
        let own = self.lib.video_list(&name);
        join(&mut own.clips, clips);
        let view = View::VideoList(own.id.clone());
        self.lib.save();
        self.toast(format!("Saved {name}"));
        self.set_view(view);
    }

    pub(crate) fn open_linked(&mut self, id: String) {
        self.set_view(View::LinkedList(id.clone()));
        if !matches!(self.tube.shelf.linked.get(&id), Some(Ok(_))) {
            self.tube.shelf.linked.remove(&id);
            self.spawn("linked-list", move || {
                let r = youtube::playlist(&id).map(|(name, clips)| VideoList { id: id.clone(), name, clips });
                Msg::LinkedList(id, r)
            });
        }
    }

    pub(crate) fn linked_found(&mut self, id: String, r: Result<VideoList, String>) {
        self.busy.remove("linked-list");
        self.tube.shelf.linked.insert(id, r);
    }

    // ---------- pages ----------

    /// Every playlist you made or brought along.
    pub(crate) fn lists_page(&mut self, ui: &mut Ui) {
        if self.lib.video_lists.is_empty() {
            ui.add_space(24.0);
            return self.empty_state(ui, Ghost::Rows, "No playlists", &[Go::NewList, Go::Bring]);
        }
        ui.horizontal(|ui| {
            title(ui, "Playlists");
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                if icon_btn(ui, icon::PLUS, None, 36.0).on_hover_text("New playlist").clicked() {
                    self.name_list(None);
                }
            });
        });
        ui.add_space(20.0);
        let mut open = None;
        let mut act = None;
        egui::ScrollArea::vertical().id_salt("video-lists").auto_shrink(false).show(ui, |ui| {
            let gap = 20.0;
            let (cols, w) = card_columns(ui.available_width() - 12.0, 260.0, gap);
            let size = vec2(w, w * 9.0 / 16.0 + 76.0);
            for row in self.lib.video_lists.chunks(cols) {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, size.y), Sense::hover());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                for (i, l) in row.iter().enumerate() {
                    let r = Rect::from_min_size(r.min + vec2(i as f32 * (w + gap), 8.0), size - vec2(0.0, 8.0));
                    let resp = ui.interact(r, ui.id().with(&l.id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
                    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
                    let p = ui.painter();
                    let pic = Rect::from_min_size(r.min, vec2(w, w * 9.0 / 16.0));
                    stack(p, &mut self.art, &l.clips, pic, 12);
                    p.rect_filled(pic, 12, white((16.0 * h) as u8));
                    let g = p.layout_no_wrap(format!("{}  {}", icon::QUEUE, count(l.clips.len(), "video")), FontId::new(12.0, semibold()), TEXT);
                    let tag = Rect::from_min_max(pic.max - vec2(8.0, 8.0) - g.size() - vec2(14.0, 8.0), pic.max - vec2(8.0, 8.0));
                    p.rect_filled(tag, 6, black(200));
                    p.galley(tag.center() - g.size() / 2.0, g, TEXT);
                    block(p, pic.left_bottom() + vec2(0.0, 12.0), &l.name, FontId::new(15.0, semibold()), TEXT, w - 8.0, 2);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &l.name));
                    if resp.clicked() {
                        open = Some(l.id.clone());
                    }
                    resp.context_menu(|ui| list_menu(ui, l, &mut act));
                }
            }
            ui.add_space(24.0 + self.under_mini());
        });
        if let Some(id) = open {
            self.set_view(View::VideoList(id));
        }
        if let Some(what) = act {
            self.act(what);
        }
    }

    /// A playlist, Watch later, Liked videos or the history: what it is, then its videos.
    pub(crate) fn kept_page(&mut self, ui: &mut Ui, view: &View) {
        if let View::LinkedList(id) = view {
            match self.tube.shelf.linked.get(id) {
                Some(Ok(_)) => {}
                Some(Err(e)) => {
                    ui.add_space(48.0);
                    if empty::trouble(ui, e, self.aura.accent, self.lib.settings.motion) {
                        self.open_linked(id.clone());
                    }
                    return;
                }
                None => return ghost_rows(ui, 6),
            }
        }
        if *view == View::Watched && !self.lib.watched.is_empty() {
            return self.history_page(ui);
        }
        // taken out while it's drawn, and back when that's done
        let Some(mut clips) = self.clips_of(view).map(std::mem::take) else { return self.set_view(View::VideoLists) };
        let mut act = None;
        let mut moved = None;
        if clips.is_empty() && !matches!(view, View::VideoList(_) | View::LinkedList(_)) {
            let (ghost, name) = match view {
                View::Later => (Ghost::Clock, "Nothing in Watch later"),
                View::Liked => (Ghost::Like, "No liked videos"),
                _ => (Ghost::Past, "No videos watched"),
            };
            ui.add_space(24.0);
            return self.empty_state(ui, ghost, name, &[Go::Bring]);
        }
        egui::ScrollArea::vertical().id_salt(self.name_of(view)).auto_shrink(false).show(ui, |ui| {
            if clips.is_empty() {
                self.list_head(ui, view, &clips, &mut act);
                ui.add_space(44.0);
                empty::scene(ui, Ghost::Videos, "No videos", 216.0, self.aura.accent, self.lib.settings.motion);
                return;
            }
            ui.set_max_width(980.0);
            self.list_head(ui, view, &clips, &mut act);
            ui.add_space(20.0);
            self.rows(ui, view, &clips, &mut act, &mut moved);
            ui.add_space(24.0 + self.under_mini());
        });
        if let Some((from, to)) = moved {
            let c = clips.remove(from);
            clips.insert(to.min(clips.len()), c);
        }
        if let Some(own) = self.clips_of(view) {
            *own = clips;
        }
        if moved.is_some() {
            self.lib.save();
        }
        match act {
            // from its page a playlist plays on with the next one
            Some(Do::Open(c)) => self.play_through(view, Some(c), false),
            Some(what) => self.act(what),
            None => {}
        }
    }

    /// A playlist's picture, name and size, and what can be done with all of it.
    fn list_head(&mut self, ui: &mut Ui, view: &View, clips: &[Clip], act: &mut Option<Do>) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 166.0), Sense::hover());
        let pic = Rect::from_min_size(r.min + vec2(0.0, 8.0), vec2(280.0, 157.5));
        stack(ui.painter(), &mut self.art, clips, pic, 12);
        let at = pic.right_top() + vec2(28.0, 4.0);
        let w = r.right() - at.x;
        let name = self.name_of(view);
        let tall = block(ui.painter(), at, &name, FontId::new(28.0, semibold()), TEXT, w, 2);
        let total: f64 = clips.iter().map(|c| c.length).sum();
        let waiting = clips.iter().filter(|c| c.title.is_empty() && !self.tube.shelf.asked.contains(&c.id)).count();
        let time = if total > 0.0 { long(total) } else { String::new() };
        let more = if waiting > 0 { format!("Getting {} more names", grouped(waiting)) } else { String::new() };
        let many = if clips.is_empty() { String::new() } else { format!("{} video{}", grouped(clips.len()), if clips.len() == 1 { "" } else { "s" }) };
        let what = dotted(&[&many, &time, &more]);
        text(ui.painter(), at + vec2(0.0, tall + 6.0), &what, 14.0, TEXT2, w, FontFamily::Proportional);
        let buttons = Rect::from_min_max(pos2(at.x, pic.bottom() - 40.0), pos2(r.right(), pic.bottom()));
        ui.scope_builder(egui::UiBuilder::new().max_rect(buttons).layout(egui::Layout::left_to_right(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if !clips.is_empty() {
                if round_play(ui, TEXT, false).on_hover_text("Play all").clicked() {
                    *act = Some(Do::PlayAll(view.clone(), false));
                }
                if soft(ui, |ui| icon_btn(ui, icon::SHUFFLE, None, 36.0)).on_hover_text("Shuffle").clicked() {
                    *act = Some(Do::PlayAll(view.clone(), true));
                }
            }
            match view {
                View::LinkedList(id) => {
                    if soft(ui, |ui| heart_btn(ui, false, 36.0)).on_hover_text("Save playlist").clicked() {
                        *act = Some(Do::KeepLinked(id.clone()));
                    }
                }
                View::VideoList(id) => {
                    if soft(ui, |ui| icon_btn(ui, icon::PENCIL_SIMPLE, None, 36.0)).on_hover_text("Rename").clicked() {
                        *act = Some(Do::NameList(Some(id.clone())));
                    }
                    if soft(ui, |ui| icon_btn(ui, icon::TRASH, None, 36.0)).on_hover_text("Delete playlist").clicked() {
                        *act = Some(Do::DeleteList(id.clone()));
                    }
                }
                _ => {}
            }
        });
    }

    /// The videos, drawn only where you look: an imported playlist can hold thousands.
    fn rows(&mut self, ui: &mut Ui, view: &View, clips: &[Clip], act: &mut Option<Do>, moved: &mut Option<(usize, usize)>) {
        const TALL: f32 = 128.0;
        let ordered = matches!(view, View::VideoList(_));
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL * clips.len() as f32), Sense::hover());
        let place = |y: f32| ((y - area.top()) / TALL).max(0.0);
        let seen = place(ui.clip_rect().top()) as usize..(place(ui.clip_rect().bottom()) as usize + 1).min(clips.len());
        let lead = if ordered { 32.0 } else { 0.0 };
        // Watch later has its own line for that in every video's menu
        let from = if matches!(view, View::LinkedList(_) | View::Later) { String::new() } else { self.name_of(view) };
        for (i, c) in clips.iter().enumerate().take(seen.end).skip(seen.start) {
            let r = Rect::from_min_size(area.min + vec2(0.0, i as f32 * TALL), vec2(area.width(), TALL - 12.0));
            let child = |rect| egui::UiBuilder::new().id_salt(&c.id).max_rect(rect);
            if ordered {
                let hold = Rect::from_min_size(r.min, vec2(24.0, r.height()));
                let resp = ui.interact(hold, ui.id().with(("hold", &c.id)), Sense::click_and_drag());
                let h = ui.ctx().animate_bool_with_time(resp.id, ui.rect_contains_pointer(r) || resp.dragged(), 0.15);
                let p = ui.painter();
                p.text(hold.center(), egui::Align2::CENTER_CENTER, (i + 1).to_string(), FontId::proportional(13.0), MUTED.gamma_multiply(1.0 - h));
                p.text(hold.center(), egui::Align2::CENTER_CENTER, icon::DOTS_SIX_VERTICAL, FontId::proportional(18.0), TEXT2.gamma_multiply(h));
                if let Some(at) = resp.interact_pointer_pos().filter(|_| resp.dragged() || resp.drag_stopped()) {
                    // between which two it would go
                    let gap = (place(at.y) + 0.5) as usize;
                    let gap = gap.min(clips.len());
                    let y = area.top() + gap as f32 * TALL - 6.0;
                    p.hline(area.left() + lead..=area.right() - 44.0, y, Stroke::new(2.0, TEXT));
                    if resp.drag_stopped() && gap != i && gap != i + 1 {
                        *moved = Some((i, if gap > i { gap - 1 } else { gap }));
                    }
                    ui.scroll_to_rect(Rect::from_center_size(at, vec2(1.0, 120.0)), None);
                }
                resp.context_menu(|ui| {
                    if ui.button(format!("{}  Move to the top", icon::ARROW_LINE_UP)).clicked() {
                        *moved = Some((i, 0));
                    }
                    if ui.button(format!("{}  Move to the end", icon::ARROW_LINE_DOWN)).clicked() {
                        *moved = Some((i, clips.len()));
                    }
                });
                resp.on_hover_cursor(egui::CursorIcon::Grab).on_hover_text("Drag to move");
            }
            let row = Rect::from_min_max(r.min + vec2(lead, 0.0), r.max);
            let unnamed;
            let c = if c.title.is_empty() {
                let title = if self.tube.shelf.asked.contains(&c.id) { "This video isn't available anymore" } else { "Loading…" };
                unnamed = Clip { title: title.into(), ..c.clone() };
                &unnamed
            } else {
                c
            };
            clip_row(&mut ui.new_child(child(row)), &mut self.art, &self.lib, c, 206.0, &from, act);
        }
    }

    /// The playlist that's playing, beside its video.
    pub(crate) fn line_panel(&mut self, ui: &mut Ui, id: &str, act: &mut Option<Do>) {
        let Some(line) = self.tube.line.take() else { return };
        let at = line.at(id).unwrap_or(0);
        egui::Frame::new().fill(white(12)).corner_radius(14).inner_margin(Margin { left: 14, right: 8, top: 12, bottom: 8 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            let w = head.width() - 44.0;
            let name = Rect::from_min_size(head.min, vec2(w, 22.0));
            let resp = ui.interact(name, ui.id().with("line"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            text(ui.painter(), head.min, &line.name, 16.0, TEXT, w, semibold());
            text(ui.painter(), head.min + vec2(0.0, 22.0), &format!("{} of {}", at + 1, line.clips.len()), 13.0, TEXT2, w, FontFamily::Proportional);
            if resp.clicked() {
                *act = Some(Do::Go(line.view.clone()));
            }
            let x = Rect::from_center_size(head.right_center() - vec2(18.0, 0.0), Vec2::splat(32.0));
            if icon_btn(&mut ui.new_child(egui::UiBuilder::new().max_rect(x)), icon::X, None, 32.0).on_hover_text("Stop playing the playlist").clicked() {
                *act = Some(Do::LeaveLine);
            }
            const TALL: f32 = 64.0;
            let moved = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<String>(egui::Id::new("line-at")), id.to_owned()) != id);
            let mut rows = egui::ScrollArea::vertical().id_salt("line-rows").max_height(TALL * 6.0);
            if moved {
                rows = rows.vertical_scroll_offset(at.saturating_sub(1) as f32 * TALL);
            }
            rows.show_rows(ui, TALL - 4.0, line.clips.len(), |ui, rows| {
                for i in rows {
                    let c = &line.clips[i];
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width() - 6.0, TALL - 4.0), Sense::click());
                    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
                    let p = ui.painter();
                    p.rect_filled(r, 8, white((13.0 * h) as u8 + if i == at { 22 } else { 0 }));
                    let pic = Rect::from_min_size(r.min + vec2(4.0, 4.0), vec2(92.0, 52.0));
                    art_img(p, &mut self.art, &frame(c), pic, 6);
                    let w = r.right() - pic.right() - 20.0;
                    let y = pic.top() + block(p, pic.right_top() + vec2(12.0, 0.0), &c.title, FontId::new(13.0, semibold()), TEXT, w, 2);
                    if y < pic.top() + 34.0 {
                        text(p, pos2(pic.right() + 12.0, y + 2.0), &c.channel, 12.0, TEXT2, w, FontFamily::Proportional);
                    }
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &c.title));
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        *act = Some(Do::Open(c.clone()));
                    }
                }
            });
        });
        ui.add_space(8.0);
        self.tube.line = Some(line);
    }

    // ---------- windows ----------

    pub(crate) fn tube_windows(&mut self, ctx: &egui::Context) {
        self.save_window(ctx);
        self.name_window(ctx);
        self.import_window(ctx);
        self.about_window(ctx);
    }

    /// Which playlists a video is in, and putting it in more.
    fn save_window(&mut self, ctx: &egui::Context) {
        let Some(c) = self.tube.windows.saving.clone() else { return };
        let mut name = std::mem::take(&mut self.tube.windows.new_name);
        let (mut done, mut toggled, mut made) = (false, None, false);
        let closed = window(ctx, "save-video", 380.0, |ui| {
            ui.label(RichText::new("Save to").font(FontId::new(22.0, semibold())).color(TEXT));
            ui.add_space(2.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
            text(ui.painter(), r.min, &c.title, 13.0, TEXT2, r.width(), FontFamily::Proportional);
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().max_height(308.0).auto_shrink([false, true]).show(ui, |ui| {
                let has = |clips: &[Clip]| clips.iter().any(|o| o.id == c.id);
                if tick_row(ui, has(&self.lib.watch_later), icon::CLOCK, "Watch later", "") {
                    toggled = Some(None);
                }
                for (i, l) in self.lib.video_lists.iter().enumerate() {
                    if tick_row(ui, has(&l.clips), icon::QUEUE, &l.name, &grouped(l.clips.len())) {
                        toggled = Some(Some(i));
                    }
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let field = ui.add(input(&mut name, "New playlist", ui.available_width() - 80.0, 14.0));
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.add_enabled_ui(!name.trim().is_empty(), |ui| pill(ui, "Create", white(26), TEXT).clicked()).inner || enter {
                    made = !name.trim().is_empty();
                }
            });
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| done = pill(ui, "Done", TEXT, INK).clicked());
        });
        // a change is kept at once, as the ticks say
        let put = |clips: &mut Vec<Clip>, front: bool| match clips.iter().position(|o| o.id == c.id) {
            Some(i) => drop(clips.remove(i)),
            None if front => clips.insert(0, c.clone()),
            None => clips.push(c.clone()),
        };
        match toggled {
            Some(None) => put(&mut self.lib.watch_later, true),
            Some(Some(i)) => put(&mut self.lib.video_lists[i].clips, false),
            None => {}
        }
        if made {
            join(&mut self.lib.video_list(name.trim()).clips, vec![c.clone()]);
            name.clear();
        }
        if made || toggled.is_some() {
            self.lib.save();
        }
        self.tube.windows.new_name = name;
        if done || closed {
            self.tube.windows.saving = None;
        }
    }

    fn name_window(&mut self, ctx: &egui::Context) {
        let Some((id, mut name, first)) = self.tube.windows.naming.take() else { return };
        let (mut go, mut cancel) = (false, false);
        let new = name.trim().to_owned();
        let taken = self.lib.video_lists.iter().any(|l| l.name == new && Some(&l.id) != id.as_ref());
        let valid = !new.is_empty() && !taken;
        let closed = window(ctx, "name-list", 360.0, |ui| {
            let head = if id.is_some() { "Rename playlist" } else { "New playlist" };
            ui.label(RichText::new(head).font(FontId::new(22.0, semibold())).color(TEXT));
            ui.add_space(14.0);
            let r = ui.add(input(&mut name, "Playlist name", f32::INFINITY, 15.0));
            if first {
                r.request_focus();
            }
            if taken {
                ui.add_space(6.0);
                ui.label(RichText::new("You already have a playlist with that name").size(13.0).color(HEART_RED));
            }
            ui.add_space(20.0);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let label = if id.is_some() { "Save" } else { "Create" };
                go = ui.add_enabled_ui(valid, |ui| pill(ui, label, TEXT, INK).clicked()).inner || valid && enter;
                cancel = pill(ui, "Cancel", white(26), TEXT).clicked();
            });
        });
        if go {
            match id {
                Some(id) => {
                    if let Some(l) = self.lib.video_lists.iter_mut().find(|l| l.id == id) {
                        l.name = new;
                    }
                }
                None => {
                    let view = View::VideoList(self.lib.video_list(&new).id.clone());
                    self.set_view(view);
                }
            }
            self.lib.save();
        } else if !closed && !cancel {
            self.tube.windows.naming = Some((id, name, false));
        }
    }

    pub(crate) fn open_import(&mut self, only: Option<usize>) {
        self.tube.windows.import = Some(Import { only, ..Default::default() });
    }

    /// Settings > YouTube: what can be brought along, and what's shown of a video.
    pub(crate) fn video_settings(&mut self, ui: &mut Ui) {
        let mut open_eq = false;
        group(ui, "Sound", |ui| row(ui, "Equalizer", &self.lib.settings.eq_said(), |ui| open_eq = ui.button("Open").clicked()));
        if open_eq {
            self.open_equalizer();
        }
        group(ui, "Import from YouTube", |ui| {
            let mut open = None;
            row(ui, "Everything", "", |ui| {
                if ui.button("Import").clicked() {
                    open = Some(None);
                }
            });
            let (lib, have) = (&self.lib, |n: usize, what: &str| if n == 0 { String::new() } else { format!("{} {what}", grouped(n)) });
            for (i, (name, n, what)) in [
                ("Subscriptions", lib.channels.len(), "channels"),
                ("Playlists", lib.video_lists.len(), "playlists"),
                ("Watch later", lib.watch_later.len(), "videos"),
                ("Liked videos", lib.liked.len(), "videos"),
                ("History", lib.watched.len(), "videos"),
            ]
            .into_iter()
            .enumerate()
            {
                row(ui, name, &have(n, if n == 1 { what.trim_end_matches('s') } else { what }), |ui| {
                    if ui.push_id(name, |ui| ui.button("Import")).inner.clicked() {
                        open = Some(Some(i));
                    }
                });
            }
            if let Some(only) = open {
                self.open_import(only);
            }
        });
        group(ui, "Watching", |ui| {
            let words = "An estimate by returnyoutubedislike.com";
            row(ui, "Show dislikes", words, |ui| toggle(ui, &mut self.lib.settings.dislikes));
            if !self.lib.settings.music() {
                // on the Music page otherwise, which isn't there
                row(ui, "Private session", "Nothing is remembered until Sonavelt closes", |ui| toggle(ui, &mut self.private));
                self.hidden_row(ui);
            }
        });
    }

    /// Bringing what you have on YouTube: from a file, or a playlist by its link.
    fn import_window(&mut self, ctx: &egui::Context) {
        let Some(mut im) = self.tube.windows.import.take() else { return };
        let (mut choose, mut add, mut take, mut cancel, mut web, mut link) = (false, false, false, false, false, false);
        let reading = self.busy.contains("import-file");
        let closed = window(ctx, "import-videos", 460.0, |ui| {
            let what = im.only.map(|i| parts(&Brought::default())[i].1);
            let head = if im.found.is_some() { "Found".to_owned() } else { format!("Import {}", what.map_or("from YouTube".into(), str::to_lowercase)) };
            ui.label(RichText::new(head).font(FontId::new(22.0, semibold())).color(TEXT));
            if let Some(b) = &im.found {
                ui.add_space(12.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, (ic, label, n)) in parts(b).into_iter().enumerate().filter(|(_, p)| p.2 > 0) {
                    if tick_row(ui, !im.skip[i], ic, label, &grouped(n)) {
                        im.skip[i] = !im.skip[i];
                    }
                }
                if let Some(why) = &im.problem {
                    ui.add_space(8.0);
                    ui.label(RichText::new(why).size(13.0).color(HEART_RED));
                }
                if b.lists.is_empty() && im.only.is_none_or(|i| i == 1) {
                    ui.add_space(12.0);
                    link = ui.link(RichText::new("Get playlists by link").size(13.0).color(LINK_BLUE)).clicked();
                }
                ui.add_space(20.0);
                let any = parts(b).iter().zip(im.skip).any(|(p, skip)| p.2 > 0 && !skip);
                ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    take = ui.add_enabled_ui(any, |ui| pill(ui, "Import", TEXT, INK).clicked()).inner;
                    cancel = pill(ui, "Cancel", white(26), TEXT).clicked();
                });
                return;
            }
            let line = |ui: &mut Ui| {
                ui.add_space(18.0);
                ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), Stroke::new(1.0, HAIR));
                ui.add_space(18.0);
            };
            ui.add_space(6.0);
            ui.label(RichText::new("The zip from Google, or a file from FreeTube, NewPipe, LibreTube or Invidious").size(14.0).color(TEXT2));
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if reading {
                    ui.add_enabled_ui(false, |ui| pill(ui, "Reading…", white(26), TEXT));
                } else {
                    choose = pill(ui, &format!("{}  Choose file", icon::FOLDER_OPEN), TEXT, INK).clicked();
                }
                web = pill(ui, &format!("{}  Get it from Google", icon::ARROW_SQUARE_OUT), white(26), TEXT).clicked();
            });
            if let Some(why) = &im.problem {
                ui.add_space(8.0);
                ui.label(RichText::new(why).size(13.0).color(HEART_RED));
            }
            if !matches!(what, None | Some("Playlists")) {
                ui.add_space(20.0);
                ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| cancel = pill(ui, "Close", white(26), TEXT).clicked());
                return;
            }
            line(ui);
            ui.label(RichText::new("Or paste a link").size(14.0).color(TEXT2));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let r = ui.add(input(&mut im.link, "A playlist, or a channel for all its playlists", ui.available_width() - 72.0, 14.0));
                let ok = !reading && (youtube::playlist_id(&im.link).is_some() || youtube::channel_link(&im.link).is_some());
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                add = ui.add_enabled_ui(ok, |ui| pill(ui, "Open", white(26), TEXT).clicked()).inner || ok && enter;
            });
            ui.add_space(20.0);
            ui.with_layout(egui::Layout::right_to_left(Align::Min), |ui| cancel = pill(ui, "Close", white(26), TEXT).clicked());
        });
        if web {
            self.ctx.open_url(egui::OpenUrl::new_tab("https://takeout.google.com/settings/takeout/custom/youtube"));
        }
        if choose {
            im.problem = None;
            self.spawn("import-file", || {
                let kinds = ["zip", "csv", "json", "html", "db", "opml", "xml"];
                Msg::Brought(picker::file("Choose your YouTube data", "YouTube data", &kinds).map(|p| takeout::read(&p)))
            });
        }
        if add && let Some(id) = youtube::playlist_id(&im.link) {
            return self.open_linked(id);
        }
        if add && let Some(channel) = youtube::channel_link(&im.link) {
            (im.problem, im.only) = (None, None);
            self.spawn("import-file", move || Msg::Brought(Some(youtube::playlists_of(&channel).map(|lists| Brought { lists, ..Default::default() }))));
        }
        if link {
            (im.found, im.problem) = (None, None);
        }
        if take && let Some(mut b) = im.found.take() {
            let [channels, lists, later, liked, watched] = im.skip;
            for (skip, clips) in [(later, &mut b.later), (liked, &mut b.liked), (watched, &mut b.watched)] {
                if skip {
                    clips.clear();
                }
            }
            if channels {
                b.channels.clear();
            }
            if lists {
                b.lists.clear();
            }
            let to = if !b.lists.is_empty() {
                View::VideoLists
            } else if !b.channels.is_empty() {
                View::Subscriptions
            } else if !b.later.is_empty() {
                View::Later
            } else {
                View::Watched
            };
            bring(&mut self.lib, b);
            self.channels_changed();
            self.toast("Imported");
            return self.set_view(to);
        }
        if !closed && !cancel {
            self.tube.windows.import = Some(im);
        }
    }

    pub(crate) fn brought(&mut self, r: Option<Result<Brought, String>>) {
        self.busy.remove("import-file");
        let Some(im) = &mut self.tube.windows.import else { return };
        match r {
            Some(Ok(b)) => {
                im.problem = im.only.map(|i| parts(&b)[i]).filter(|p| p.2 == 0).map(|p| format!("Nothing for {} in this file", p.1));
                im.skip = std::array::from_fn(|i| im.only.is_some_and(|only| only != i));
                im.found = Some(b);
            }
            Some(Err(e)) => im.problem = Some(e),
            None => {}
        }
    }
}

/// What can be done with a playlist without opening it.
pub(crate) fn list_menu(ui: &mut Ui, l: &VideoList, act: &mut Option<Do>) {
    let view = View::VideoList(l.id.clone());
    if !l.clips.is_empty() {
        for (ic, label, mix) in [(icon::PLAY, "Play all", false), (icon::SHUFFLE, "Shuffle", true)] {
            if ui.button(format!("{ic}  {label}")).clicked() {
                *act = Some(Do::PlayAll(view.clone(), mix));
            }
        }
        ui.separator();
    }
    if ui.button(format!("{}  Rename", icon::PENCIL_SIMPLE)).clicked() {
        *act = Some(Do::NameList(Some(l.id.clone())));
    }
    if ui.button(RichText::new(format!("{}  Delete playlist", icon::TRASH)).color(HEART_RED)).clicked() {
        *act = Some(Do::DeleteList(l.id.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(id: &str) -> Clip {
        Clip { id: id.into(), ..Default::default() }
    }

    #[test]
    fn an_import_adds_and_changes_nothing_that_is_there() {
        let mut lib = Library::default();
        lib.video_list("Trips").clips = vec![clip("a")];
        lib.watched = vec![Clip { stopped: 30.0, ..clip("w") }];
        let b = Brought {
            lists: vec![("New".into(), vec![clip("x")]), ("Trips".into(), vec![clip("b"), clip("a")])],
            watched: (0..library::WATCHED + 5).map(|i| clip(&i.to_string())).chain([clip("w")]).collect(),
            later: vec![clip("l")],
            ..Default::default()
        };
        bring(&mut lib, b.clone());
        bring(&mut lib, b);
        let names: Vec<_> = lib.video_lists.iter().map(|l| (l.name.as_str(), l.clips.len())).collect();
        assert_eq!(names, [("New", 1), ("Trips", 2)]);
        assert_eq!((lib.watched.len(), lib.watched[0].stopped, lib.watch_later.len()), (library::WATCHED, 30.0, 1));
        assert_eq!(lib.video_lists[1].clips[0].id, "a", "what was there keeps its place");
    }

    #[test]
    fn a_playlist_goes_on_and_ends() {
        let line = Line { name: String::new(), view: View::Later, clips: vec![clip("a"), clip("b")] };
        assert_eq!(line.near("a", 1).map(|c| c.id.as_str()), Some("b"));
        assert!(line.near("b", 1).is_none() && line.near("a", -1).is_none() && line.near("z", 1).is_none());
    }

    #[test]
    fn sizes_are_said_shortly() {
        assert_eq!((long(20.0), long(3600.0), long(12_000.0)), ("1 min".into(), "1 hr".into(), "3 hr 20 min".into()));
        assert_eq!((grouped(12), grouped(1250), grouped(1_000_000)), ("12".into(), "1,250".into(), "1,000,000".into()));
    }
}
