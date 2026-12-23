//! The YouTube side's sidebar: its places, your playlists and the channels you subscribed to. It folds to a narrow strip,
//! and slides over a video's page, which has none.

use super::*;
use clips::{face, frame};
use egui_phosphor::fill;
use lists::list_menu;
use tube::{Do, Side};
use youtube::Channel;

const WIDE: f32 = 248.0;
const NARROW: f32 = 72.0;
/// Rows of playlists and of channels before the rest is folded away
const FEW: usize = 5;

#[derive(Default)]
pub(crate) struct Drawer {
    /// Open over a video's page
    pub(crate) out: bool,
    /// Every playlist and every channel is listed
    lists: bool,
    channels: bool,
    find: String,
}

/// The places at the top, each with its mark for when you're there.
fn places() -> [(&'static str, &'static str, &'static str, View); 5] {
    [
        (icon::HOUSE, fill::HOUSE, "Home", View::Videos),
        (icon::MONITOR_PLAY, fill::MONITOR_PLAY, "Subscriptions", View::Subscriptions),
        (icon::CLOCK_COUNTER_CLOCKWISE, fill::CLOCK_COUNTER_CLOCKWISE, "History", View::Watched),
        (icon::CLOCK, fill::CLOCK, "Watch later", View::Later),
        (icon::THUMBS_UP, fill::THUMBS_UP, "Liked videos", View::Liked),
    ]
}

/// The space of a row and how lit it is.
fn row(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, tall: f32, here: bool, name: &str) -> (Rect, egui::Response, f32) {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), tall));
    let resp = ui.interact(r, ui.id().with(id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let on = ui.ctx().animate_bool_with_time(resp.id.with("on"), here, 0.15);
    ui.painter().rect_filled(r, 10, white((13.0 * h + 20.0 * on) as u8));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, here, name));
    (r, resp, h.max(on))
}

/// A mark, a name, and how many.
fn item(ui: &mut Ui, (ic, solid): (&str, &str), label: &str, n: usize, here: bool) -> bool {
    let (r, resp, lit) = row(ui, label, 40.0, here, label);
    let p = ui.painter();
    let color = lerp(TEXT2, TEXT, lit);
    let (mark, font) = if here { (solid, FontId::new(20.0, filled())) } else { (ic, FontId::proportional(20.0)) };
    p.text(r.left_center() + vec2(24.0, 0.0), egui::Align2::CENTER_CENTER, mark, font, color);
    let family = if here { semibold() } else { FontFamily::Proportional };
    text(p, r.left_center() + vec2(48.0, -9.5), label, 14.5, color, r.width() - 96.0, family);
    if n > 0 {
        p.text(r.right_center() - vec2(12.0, 0.0), egui::Align2::RIGHT_CENTER, n.to_string(), FontId::proportional(12.5), MUTED);
    }
    resp.clicked()
}

fn heading(ui: &mut Ui, label: &str, link: bool, buttons: impl FnOnce(&mut Ui)) -> bool {
    ui.add_space(10.0);
    ui.painter().hline(ui.max_rect().shrink2(vec2(8.0, 0.0)).x_range(), ui.cursor().top(), Stroke::new(1.0, HAIR));
    ui.add_space(8.0);
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), 36.0));
    let g = ui.painter().layout_no_wrap(label.into(), FontId::new(15.0, semibold()), TEXT);
    let name = Rect::from_min_size(r.min, vec2(g.size().x + 40.0, r.height()));
    let resp = ui.interact(name, ui.id().with(("heading", label)), if link { Sense::click() } else { Sense::hover() });
    let h = ui.ctx().animate_bool_with_time(resp.id, link && (resp.hovered() || resp.has_focus()), 0.15);
    let p = ui.painter();
    p.rect_filled(name, 10, white((13.0 * h) as u8));
    let end = r.left() + 14.0 + g.size().x;
    p.galley(pos2(r.left() + 14.0, r.center().y - g.size().y / 2.0), g, TEXT);
    if link {
        p.text(pos2(end + 12.0 + 2.0 * h, r.center().y + 1.0), egui::Align2::CENTER_CENTER, icon::CARET_RIGHT, FontId::proportional(13.0), TEXT2);
    }
    buttons(&mut ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(4.0, 0.0))).layout(egui::Layout::right_to_left(Align::Center))));
    link && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Shows the rest of a list, or fewer again.
fn unfold(ui: &mut Ui, id: &str, open: &mut bool, hidden: usize) {
    let label = if *open { "Show fewer".to_owned() } else { format!("Show {hidden} more") };
    let ic = if *open { icon::CARET_UP } else { icon::CARET_DOWN };
    let (r, resp, lit) = row(ui, id, 36.0, false, &label);
    let color = lerp(TEXT2, TEXT, lit);
    ui.painter().text(r.left_center() + vec2(24.0, 0.0), egui::Align2::CENTER_CENTER, ic, FontId::proportional(15.0), color);
    text(ui.painter(), r.left_center() + vec2(48.0, -9.0), &label, 14.0, color, r.width() - 60.0, FontFamily::Proportional);
    *open ^= resp.clicked();
}

fn step(ui: &mut Ui, ic: &str, label: &str) -> bool {
    let (r, resp, lit) = row(ui, label, 40.0, false, label);
    let color = lerp(TEXT2, TEXT, lit);
    ui.painter().text(r.left_center() + vec2(24.0, 0.0), egui::Align2::CENTER_CENTER, ic, FontId::proportional(18.0), color);
    text(ui.painter(), r.left_center() + vec2(48.0, -9.0), label, 14.0, color, r.width() - 60.0, FontFamily::Proportional);
    resp.clicked()
}

fn channel_menu(resp: &egui::Response, c: &Channel, act: &mut Option<Do>) {
    resp.context_menu(|ui| {
        if ui.button(format!("{}  Go to channel", icon::USER)).clicked() {
            *act = Some(Do::Channel(c.id.clone()));
        }
        if ui.button(format!("{}  Unsubscribe", icon::X)).clicked() {
            *act = Some(Do::Subscribe(c.clone()));
        }
    });
}

impl App {
    /// The button that folds the sidebar, or slides it out over a video.
    pub(crate) fn side_button(&mut self, ui: &mut Ui) {
        let over = matches!(self.view, View::Watch(_));
        let tip = if over || self.lib.video_rail { "Show the sidebar" } else { "Fold the sidebar" };
        if icon_btn(ui, icon::SIDEBAR_SIMPLE, None, 36.0).on_hover_text(tip).clicked() {
            if over {
                self.tube.drawer.out = !self.tube.drawer.out;
            } else {
                self.lib.video_rail = !self.lib.video_rail;
                self.lib.save();
            }
        }
    }

    pub(crate) fn tube_side(&mut self, ui: &mut Ui) {
        let inner = |side: f32| egui::Frame::new().inner_margin(Margin { left: side as i8, right: side as i8, top: 4, bottom: 0 });
        if !matches!(self.view, View::Watch(_)) {
            self.tube.drawer.out = false;
            let folded = self.lib.video_rail;
            let t = ui.ctx().animate_bool_with_time(egui::Id::new("video-rail"), folded, 0.18);
            let w = egui::lerp(WIDE..=NARROW, ease(t));
            egui::Panel::left("tube-nav").exact_size(w).resizable(false).show_separator_line(false).frame(inner(12.0)).show(ui, |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(ui.max_rect().expand(8.0)));
                if folded { self.rail(ui) } else { self.places_list(ui) }
            });
            return;
        }
        let t = ui.ctx().animate_bool_with_time(egui::Id::new("video-drawer"), self.tube.drawer.out, 0.18);
        if t <= 0.0 {
            return;
        }
        let all = ui.ctx().content_rect();
        let from = self.view.clone();
        let shade = egui::Area::new("drawer-shade".into()).order(egui::Order::Middle).fixed_pos(all.min + vec2(0.0, 76.0)).show(ui.ctx(), |ui| {
            let (r, resp) = ui.allocate_exact_size(all.size() - vec2(0.0, 76.0), Sense::click());
            ui.painter().rect_filled(r, 0, black((150.0 * t) as u8));
            resp.clicked()
        });
        egui::Area::new("drawer".into()).order(egui::Order::Foreground).fixed_pos(all.min + vec2(-WIDE * (1.0 - ease(t)), 76.0)).show(ui.ctx(), |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(WIDE, all.height() - 76.0), Sense::click());
            ui.painter().rect_filled(r, CornerRadius { nw: 0, sw: 0, ne: 16, se: 0 }, MENU);
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 0.0))));
            ui.set_clip_rect(r);
            ui.add_space(12.0);
            self.places_list(ui);
        });
        if shade.inner || self.view != from || ui.input(|i| i.key_pressed(Key::Escape)) {
            self.tube.drawer.out = false;
        }
    }

    fn go_place(&mut self, v: View) {
        if v == View::Videos && self.view == v {
            self.fresh_feed();
        }
        self.set_view(v);
    }

    /// Your channels, those with something new first.
    fn by_news(&self) -> Vec<Channel> {
        let (new, rest): (Vec<_>, Vec<_>) = self.lib.channels.iter().cloned().partition(|c| self.tube.shelf.news.unseen(&c.id));
        new.into_iter().chain(rest).collect()
    }

    /// Folded: marks alone, their names under the pointer.
    fn rail(&mut self, ui: &mut Ui) {
        let mut go = None;
        ui.spacing_mut().item_spacing.y = 4.0;
        egui::ScrollArea::vertical().id_salt("rail").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).auto_shrink(false).show(
            ui,
            |ui| {
                let news = self.by_news();
                let lists = (icon::QUEUE, fill::QUEUE, "Playlists", View::VideoLists);
                for (ic, solid, label, v) in places().into_iter().chain([lists]) {
                    let here = self.view == v || v == View::VideoLists && matches!(self.view, View::VideoList(_));
                    let (r, resp, lit) = row(ui, label, 44.0, here, label);
                    let (mark, font) = if here { (solid, FontId::new(21.0, filled())) } else { (ic, FontId::proportional(21.0)) };
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, mark, font, lerp(TEXT2, TEXT, lit));
                    if v == View::Subscriptions && news.first().is_some_and(|c| self.tube.shelf.news.unseen(&c.id)) {
                        ui.painter().circle_filled(r.center() + vec2(12.0, -9.0), 3.5, LINK_BLUE);
                    }
                    if resp.on_hover_text(label).clicked() {
                        go = Some(v);
                    }
                }
                if !news.is_empty() {
                    ui.add_space(4.0);
                    ui.painter().hline(ui.max_rect().shrink2(vec2(8.0, 0.0)).x_range(), ui.cursor().top(), Stroke::new(1.0, HAIR));
                    ui.add_space(8.0);
                }
                for c in &news {
                    let v = View::Channel(c.id.clone());
                    let (r, resp, _) = row(ui, &c.id, 44.0, self.view == v, &c.name);
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let who = Rect::from_center_size(r.center(), Vec2::splat(28.0));
                    face(ui.painter(), &mut self.art, &c.id, &c.name, &c.avatar, who);
                    if self.tube.shelf.news.unseen(&c.id) {
                        ui.painter().circle_filled(who.right_top() + vec2(-3.0, 4.0), 6.0, INK);
                        ui.painter().circle_filled(who.right_top() + vec2(-3.0, 4.0), 4.0, LINK_BLUE);
                    }
                    if resp.on_hover_text(&c.name).clicked() {
                        go = Some(v);
                    }
                }
                ui.add_space(16.0);
            },
        );
        if let Some(v) = go {
            self.go_place(v);
        }
    }

    /// Unfolded: the places, then your playlists and your channels.
    fn places_list(&mut self, ui: &mut Ui) {
        let (mut go, mut act) = (None, None);
        let mut drawer = std::mem::take(&mut self.tube.drawer);
        // while it folds and unfolds the rows keep their width
        ui.set_min_width(WIDE - 24.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        egui::ScrollArea::vertical().id_salt("places").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).auto_shrink(false).show(
            ui,
            |ui| {
                for (i, (ic, solid, label, v)) in places().into_iter().enumerate() {
                    if i == 2 {
                        heading(ui, "You", false, |_| {});
                    }
                    let n = match v {
                        View::Later => self.lib.watch_later.len(),
                        View::Liked => self.lib.liked.len(),
                        _ => 0,
                    };
                    if item(ui, (ic, solid), label, n, self.view == v) {
                        go = Some(v);
                    }
                }

                let lists = &self.lib.video_lists;
                if heading(ui, "Playlists", true, |ui| {
                    if icon_btn(ui, icon::PLUS, None, 30.0).on_hover_text("New playlist").clicked() {
                        act = Some(Do::NameList(None));
                    }
                }) {
                    go = Some(View::VideoLists);
                }
                if lists.is_empty() && step(ui, icon::QUEUE, "Make a playlist") {
                    act = Some(Do::NameList(None));
                }
                // one more isn't worth a row that says so
                let shown = if drawer.lists || lists.len() == FEW + 1 { lists.len() } else { FEW };
                for l in lists.iter().take(shown) {
                    let v = View::VideoList(l.id.clone());
                    let (r, resp, lit) = row(ui, &l.id, 44.0, self.view == v, &l.name);
                    if ui.is_rect_visible(r) {
                        let p = ui.painter();
                        let pic = Rect::from_center_size(r.left_center() + vec2(32.0, 0.0), vec2(48.0, 27.0));
                        p.rect_filled(pic, 5, white(22));
                        match l.clips.first() {
                            Some(c) => art_img(p, &mut self.art, &frame(c), pic, 5),
                            None => drop(p.text(pic.center(), egui::Align2::CENTER_CENTER, icon::QUEUE, FontId::proportional(14.0), TEXT2)),
                        }
                        let family = if self.view == v { semibold() } else { FontFamily::Proportional };
                        let n = p.layout_no_wrap(l.clips.len().to_string(), FontId::proportional(12.5), MUTED);
                        let w = r.width() - 66.0 - n.size().x - 20.0;
                        p.galley(pos2(r.right() - 12.0 - n.size().x, r.center().y - n.size().y / 2.0), n, MUTED);
                        text(p, r.left_center() + vec2(66.0, -9.0), &l.name, 14.0, lerp(TEXT2, TEXT, lit), w, family);
                    }
                    resp.context_menu(|ui| list_menu(ui, l, &mut act));
                    if resp.clicked() {
                        go = Some(v);
                    }
                }
                if lists.len() > FEW + 1 {
                    unfold(ui, "more-lists", &mut drawer.lists, lists.len() - FEW);
                }

                let mut import = false;
                heading(ui, "Channels", false, |ui| {
                    import = icon_btn(ui, icon::DOWNLOAD_SIMPLE, None, 30.0).on_hover_text("Import from YouTube").clicked();
                });
                let mut all = self.by_news();
                import |= all.is_empty() && step(ui, icon::DOWNLOAD_SIMPLE, "Import subscriptions");
                if import {
                    act = Some(Do::Import);
                }
                let total = all.len();
                if drawer.channels && total > 12 {
                    ui.add_space(2.0);
                    ui.add(input(&mut drawer.find, "Find a channel", f32::INFINITY, 13.0));
                    ui.add_space(4.0);
                    let q = drawer.find.trim().to_lowercase();
                    all.retain(|c| c.name.to_lowercase().contains(&q));
                } else {
                    drawer.find.clear();
                }
                let most = FEW + 2;
                let shown = if drawer.channels || total == most + 1 { total } else { most };
                for c in all.iter().take(shown) {
                    let v = View::Channel(c.id.clone());
                    let here = self.view == v;
                    let (r, resp, lit) = row(ui, &c.id, 40.0, here, &c.name);
                    if ui.is_rect_visible(r) {
                        let new = self.tube.shelf.news.unseen(&c.id);
                        let p = ui.painter();
                        face(p, &mut self.art, &c.id, &c.name, &c.avatar, Rect::from_center_size(r.left_center() + vec2(24.0, 0.0), Vec2::splat(26.0)));
                        let family = if here || new { semibold() } else { FontFamily::Proportional };
                        let w = r.width() - 48.0 - if new { 32.0 } else { 12.0 };
                        text(p, r.left_center() + vec2(48.0, -9.0), &c.name, 14.0, lerp(TEXT2, TEXT, if new { 1.0 } else { lit }), w, family);
                        if new {
                            p.circle_filled(r.right_center() - vec2(16.0, 0.0), 3.5, LINK_BLUE);
                        }
                    }
                    channel_menu(&resp, c, &mut act);
                    if resp.clicked() {
                        go = Some(v);
                    }
                }
                if total > most + 1 {
                    unfold(ui, "more-channels", &mut drawer.channels, total - most);
                }
                ui.add_space(16.0);
            },
        );
        self.tube.drawer = drawer;
        if let Some(v) = go {
            self.go_place(v);
        }
        if let Some(what) = act {
            self.act(what);
        }
        debug_assert!(self.tube.side == Side::YouTube);
    }
}
