//! The YouTube side: videos beside the music, not in it. It has its own pages, searches and player, and a sound engine
//! of its own, so the queue and the song's place are as you left them. Starting one side pauses the other.

use super::*;
use egui_phosphor::fill;
use std::ops::Range;
use youtube::{Clip, Found, Link, Page};

#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) enum Side {
    #[default]
    Music,
    YouTube,
}

/// The search field's id
const FIELD: &str = "video-search";

/// A list of videos on a page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum List {
    Feed,
    Topic(&'static str),
    Search(String),
}

#[derive(Default)]
struct Held {
    found: Found,
    loading: bool,
    /// Why there's nothing to show
    problem: Option<String>,
}

pub(crate) struct Tube {
    pub(crate) side: Side,
    /// The page the other side is on, and its pages to go back and forward to
    other: (View, Vec<View>, Vec<View>),
    pub(crate) query: String,
    /// Your last searches are open under the field
    suggest: bool,
    lists: HashMap<List, Held>,
    /// What the home page shows
    home: List,
    /// The video you had watched last when the feed was made
    feed_from: Option<String>,
    watch: Option<Watch>,
    /// The video was started last: the player bar and media keys act on it, not on the music.
    pub(crate) lead: bool,
    full: bool,
    speed: f64,
    /// How many videos were started, to tell the desktop one from the next
    started: u64,
    /// Held while a video plays, so the screen stays on
    awake: Option<awake::Awake>,
}

impl Default for Tube {
    fn default() -> Self {
        Self {
            side: Side::Music,
            other: (View::Videos, vec![], vec![]),
            query: String::new(),
            suggest: false,
            lists: HashMap::new(),
            home: List::Feed,
            feed_from: None,
            watch: None,
            lead: false,
            full: false,
            speed: 1.0,
            started: 0,
            awake: None,
        }
    }
}

/// The open video.
struct Watch {
    clip: Clip,
    page: Option<Result<Arc<Page>, String>>,
    engine: Option<audio::Engine>,
    picture: Option<video::Video>,
    /// When the picture was last on screen: it only loads while it is.
    seen: Instant,
    ended: bool,
    error: Option<String>,
    /// The whole description is showing
    open: bool,
}

impl Watch {
    fn playing(&self) -> bool {
        !self.ended && self.engine.as_ref().is_some_and(|e| e.active() && !e.paused())
    }
    fn loading(&self) -> bool {
        self.playing() && self.engine.as_ref().is_some_and(|e| e.elapsed_audio() < 0.05)
    }
    fn position(&self) -> f64 {
        self.engine.as_ref().map_or(0.0, |e| e.position())
    }
    fn duration(&self) -> f64 {
        self.engine.as_ref().and_then(|e| e.duration()).unwrap_or(self.clip.length)
    }
}

/// What a click on the player asks for, done once it's drawn.
enum Do {
    Toggle,
    Seek(f64),
    Full(bool),
    Speed(f64),
    Close,
    Open(Clip),
    Web(String),
}

/// A video as a track, for what only knows tracks: artwork, sound addresses and the desktop.
fn track(c: &Clip) -> Track {
    Track { title: c.title.clone(), artist: c.channel.clone(), source: Source::YouTube(c.id.clone()), duration: Some(c.length), art: None, album: None }
}

/// A channel's picture, as a track the artwork cache can load.
fn face(id: &str, picture: &Option<String>) -> Option<Track> {
    let art = Some(picture.clone()?);
    Some(Track { title: String::new(), artist: String::new(), source: Source::YouTube(format!("channel:{id}")), duration: None, art, album: None })
}

fn web(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

fn dotted(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("  ·  ")
}

/// Text on at most `rows` lines; how tall it came out.
fn block(p: &egui::Painter, pos: egui::Pos2, s: &str, font: FontId, color: Color32, w: f32, rows: usize) -> f32 {
    let s = if rtl::has(s) { rtl::arranged(p, s, &font, w, rows) } else { s.to_owned() };
    let mut job = egui::text::LayoutJob::single_section(s, egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping { max_width: w, max_rows: rows, ..Default::default() };
    let g = p.layout_job(job);
    let h = g.size().y;
    p.galley(pos, g, color);
    h
}

/// The seek bar, with the time under the pointer. The second to go to, when one was picked.
fn seek_bar(ui: &mut Ui, w: f32, at: f64, length: f64) -> Option<f64> {
    let (bar, jump) = slider(ui, w, (at / length.max(1.0)) as f32, false, VIDEO_RED);
    if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|_| bar.hovered() || bar.dragged()) {
        let x = p.x.clamp(bar.rect.left(), bar.rect.right());
        let label = Rect::from_center_size(pos2(x, bar.rect.top() - 18.0), vec2(64.0, 26.0));
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, bar.id));
        p.rect_filled(label, 8, MENU);
        let secs = ((x - bar.rect.left()) / bar.rect.width()) as f64 * length;
        p.text(label.center(), egui::Align2::CENTER_CENTER, fmt_time(secs), FontId::proportional(13.0), TEXT);
    }
    jump.map(|f| f as f64 * length)
}

/// A video's still with its length in the corner.
fn still(p: &egui::Painter, art: &mut ArtCache, c: &Clip, r: Rect, radius: u8) {
    art_img(p, art, &track(c), r, radius);
    let g = p.layout_no_wrap(fmt_time(c.length), FontId::new(12.0, semibold()), TEXT);
    let tag = Rect::from_min_max(r.max - g.size() - vec2(18.0, 11.0), r.max - vec2(6.0, 6.0));
    p.rect_filled(tag, 5, black(200));
    p.galley(tag.center() - g.size() / 2.0, g, TEXT);
}

/// A video in a grid: its still, title, channel, views and age.
fn clip_card(ui: &Ui, art: &mut ArtCache, c: &Clip, r: Rect) -> egui::Response {
    let resp = ui.interact(r, ui.id().with(&c.id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &c.title));
    let p = ui.painter();
    let pic = Rect::from_min_size(r.min, vec2(r.width(), r.width() * 9.0 / 16.0));
    still(p, art, c, pic, 12);
    p.rect_filled(pic, 12, white((16.0 * h) as u8));
    let top = pic.left_bottom() + vec2(0.0, 12.0);
    let mut left = 0.0;
    if let Some(who) = face(&c.channel_id, &c.avatar) {
        art_img(p, art, &who, Rect::from_min_size(top, Vec2::splat(32.0)), 16);
        left = 44.0;
    }
    let w = r.width() - left - 4.0;
    let y = top.y + block(p, top + vec2(left, -1.0), &c.title, FontId::new(14.5, semibold()), TEXT, w, 2) + 4.0;
    text(p, pos2(top.x + left, y), &c.channel, 13.0, TEXT2, w, FontFamily::Proportional);
    text(p, pos2(top.x + left, y + 18.0), &dotted(&[&c.views, &c.age]), 13.0, MUTED, w, FontFamily::Proportional);
    resp
}

/// A video in a narrow column: its still with the words beside it.
fn clip_row(ui: &mut Ui, art: &mut ArtCache, c: &Clip, w: f32) -> egui::Response {
    let pic = vec2(w, w * 9.0 / 16.0);
    let big = w > 200.0;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), pic.y), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(r) {
        return resp;
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &c.title));
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let p = ui.painter();
    p.rect_filled(r.expand(4.0), 10, white((13.0 * h) as u8));
    let pic = Rect::from_min_size(r.min, pic);
    still(p, art, c, pic, 8);
    let at = pic.right_top() + vec2(if big { 16.0 } else { 12.0 }, 0.0);
    let w = r.right() - at.x;
    let (title, small) = if big { (17.0, 13.5) } else { (13.5, 12.5) };
    let y = at.y + block(p, at, &c.title, FontId::new(title, semibold()), TEXT, w, 2) + 4.0;
    text(p, pos2(at.x, y), &c.channel, small, TEXT2, w, FontFamily::Proportional);
    text(p, pos2(at.x, y + small + 4.5), &dotted(&[&c.views, &c.age]), small, MUTED, w, FontFamily::Proportional);
    resp
}

/// A topic above the feed; the chosen one is lit.
fn topic_chip(ui: &mut Ui, label: &str, on: bool) -> bool {
    let g = ui.painter().layout_no_wrap(label.into(), FontId::new(13.5, semibold()), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 26.0, 34.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.15);
    ui.painter().rect_filled(r, 9, lerp(white((22.0 + 16.0 * h) as u8), TEXT, t));
    ui.painter().galley(r.center() - g.size() / 2.0, g, lerp(TEXT, INK, t));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

impl View {
    /// The side this page is on; Settings belongs to both.
    fn side(&self) -> Option<Side> {
        match self {
            View::Settings => None,
            View::Videos | View::VideoSearch(_) | View::Watched | View::Watch(_) => Some(Side::YouTube),
            _ => Some(Side::Music),
        }
    }
}

impl App {
    // ---------- sides ----------

    /// Go to the other side, to the page it was left on.
    pub(crate) fn set_side(&mut self, side: Side) {
        if side == self.tube.side {
            return;
        }
        self.tube.side = side;
        let (view, back, fwd) = &mut self.tube.other;
        std::mem::swap(&mut self.view, view);
        std::mem::swap(&mut self.back, back);
        std::mem::swap(&mut self.fwd, fwd);
        self.page_dir = 0.0;
        self.entered();
    }

    /// Before opening a page: be on its side.
    pub(crate) fn side_of(&mut self, v: &View) {
        if let Some(side) = v.side() {
            self.set_side(side);
        }
    }

    /// The button beside the name: shows the side you're on, and pressed goes to the other.
    pub(crate) fn mode_button(&mut self, ui: &mut Ui) {
        let video = self.tube.side == Side::YouTube;
        let (r, resp) = ui.allocate_exact_size(vec2(40.0, 32.0), Sense::click());
        self.marks.insert("sides", r);
        let t = ui.ctx().animate_bool_with_time(egui::Id::new("mode"), video, 0.25);
        let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
        let p = ui.painter();
        p.rect_filled(r, 10, white((14.0 + 14.0 * hov) as u8));
        // one turns into the other: the old mark shrinks away while the new one grows
        for (ic, color, t) in [(fill::MUSIC_NOTES, TEXT, 1.0 - t), (fill::YOUTUBE_LOGO, VIDEO_RED, t)] {
            if t > 0.0 {
                p.text(r.center(), egui::Align2::CENTER_CENTER, ic, FontId::new(21.0 * (0.4 + 0.6 * t), filled()), color.gamma_multiply(t));
            }
        }
        let tip = if video { "Switch to Music" } else { "Switch to YouTube" };
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tip));
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip).clicked() {
            self.set_side(if video { Side::Music } else { Side::YouTube });
        }
    }

    /// YouTube mode: a bar with the search across the top, a few places on the left, and videos.
    pub(crate) fn tube_ui(&mut self, ui: &mut Ui) {
        egui::Panel::top("tube-top")
            .exact_size(76.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().inner_margin(Margin { left: 12, right: 32, top: 20, bottom: 12 }))
            .show(ui, |ui| self.tube_top(ui));
        if !matches!(self.view, View::Watch(_)) {
            egui::Panel::left("tube-nav")
                .exact_size(224.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().inner_margin(Margin { left: 12, right: 12, top: 4, bottom: 8 }))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (ic, label, v) in [(icon::HOUSE, "Home", View::Videos), (icon::CLOCK_COUNTER_CLOCKWISE, "History", View::Watched)] {
                        if nav_item(ui, ic, label, None, self.view == v, None, TEXT) {
                            if v == View::Videos {
                                self.fresh_feed();
                            }
                            self.set_view(v);
                        }
                    }
                });
        }
        let left = if matches!(self.view, View::Watch(_)) { 32 } else { 16 };
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(Margin { left, right: 20, top: 4, bottom: 0 })).show(ui, |ui| self.central(ui));
        self.mini_player(ui.ctx());
    }

    fn tube_top(&mut self, ui: &mut Ui) {
        let bar = ui.max_rect();
        self.brand(ui);
        let right = Rect::from_min_max(pos2(bar.right() - 112.0, bar.top() + 4.0), bar.max);
        self.top_bar(&mut ui.new_child(egui::UiBuilder::new().max_rect(right)));
        let music = !self.tube.lead && self.current.is_some() && self.engine.as_ref().is_ok_and(|e| e.active());
        let end = right.left() - 16.0 - if music { 216.0 } else { 0.0 };
        if music {
            self.music_chip(ui, Rect::from_min_size(pos2(end + 16.0, bar.top() + 2.0), vec2(200.0, 36.0)));
        }
        let start = bar.left() + 264.0;
        let w = (end - start).clamp(200.0, 600.0);
        // in the middle of the window, unless something there needs the room
        let x = (ui.ctx().content_rect().center().x - w / 2.0).min(end - w).max(start);
        if !self.back.is_empty() {
            let r = Rect::from_min_size(pos2(x - 48.0, bar.top()), Vec2::splat(40.0));
            if icon_btn(&mut ui.new_child(egui::UiBuilder::new().max_rect(r)), icon::ARROW_LEFT, None, 40.0).on_hover_text("Back").clicked() {
                self.go(false);
            }
        }
        self.video_search(ui, Rect::from_min_size(pos2(x, bar.top()), vec2(w, 40.0)));
    }

    /// The music, while it's what you hear: its cover, and a way to pause it from here.
    fn music_chip(&mut self, ui: &mut Ui, r: Rect) {
        let Some(t) = self.current.clone() else { return };
        let resp = ui.interact(r, egui::Id::new("music-chip"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
        ui.painter().rect_filled(r, 18, white((14.0 + 10.0 * h) as u8));
        art_img(ui.painter(), &mut self.art, &t, Rect::from_min_size(r.min + vec2(4.0, 4.0), Vec2::splat(28.0)), 14);
        text(ui.painter(), r.min + vec2(42.0, 9.0), &shown(&t).0, 13.0, TEXT, r.width() - 82.0, FontFamily::Proportional);
        let button = Rect::from_min_size(pos2(r.right() - 36.0, r.top() + 2.0), Vec2::splat(32.0));
        let ic = if self.playing() { icon::PAUSE } else { icon::PLAY };
        if icon_btn(&mut ui.new_child(egui::UiBuilder::new().max_rect(button)), ic, Some(TEXT), 32.0).clicked() {
            self.toggle_play();
        } else if resp.on_hover_text("Go to the song").clicked() {
            self.set_view(View::NowPlaying);
        }
    }

    /// The open video in the corner of every other page, still playing.
    fn mini_player(&mut self, ctx: &egui::Context) {
        if !self.tube.lead || matches!(self.view, View::Watch(_)) {
            return;
        }
        let Some(mut w) = self.tube.watch.take() else { return };
        let mut act = None;
        egui::Area::new("mini-video".into()).anchor(egui::Align2::RIGHT_BOTTOM, vec2(-24.0, -24.0)).show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(vec2(352.0, 258.0), Sense::click());
            ui.painter().rect(r, 14, MENU, Stroke::new(1.0, HAIR), egui::StrokeKind::Inside);
            let pic = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2(336.0, 189.0));
            let resp = ui.interact(pic, ui.id().with("open"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().rect_filled(pic, 8, Color32::BLACK);
            if !self.paint_video(ui, &mut w, pic, 8) {
                art_img(ui.painter(), &mut self.art, &track(&w.clip), pic, 8);
            }
            if resp.on_hover_text("Open the video").clicked() {
                act = Some(Do::Open(w.clip.clone()));
            }
            let line = Rect::from_min_size(pic.left_bottom() + vec2(0.0, 4.0), vec2(pic.width(), 2.0));
            ui.painter().rect_filled(line, 1, white(34));
            let done = (w.position() / w.duration().max(1.0)).clamp(0.0, 1.0) as f32;
            ui.painter().rect_filled(Rect::from_min_size(line.min, vec2(line.width() * done, 2.0)), 1, VIDEO_RED);
            let at = pic.left_bottom() + vec2(4.0, 14.0);
            text(ui.painter(), at, &w.clip.title, 14.0, TEXT, 236.0, semibold());
            text(ui.painter(), at + vec2(0.0, 20.0), &w.clip.channel, 12.5, TEXT2, 236.0, FontFamily::Proportional);
            let buttons = Rect::from_min_max(pos2(r.right() - 92.0, pic.bottom() + 12.0), r.max - vec2(8.0, 8.0));
            let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(buttons).layout(egui::Layout::right_to_left(Align::Center)));
            ui.spacing_mut().item_spacing.x = 4.0;
            if icon_btn(ui, icon::X, None, 36.0).on_hover_text("Close the video").clicked() {
                act = Some(Do::Close);
            }
            if icon_btn(ui, if w.playing() { icon::PAUSE } else { icon::PLAY }, Some(TEXT), 36.0).clicked() {
                act = Some(Do::Toggle);
            }
        });
        self.tube.watch = Some(w);
        if let Some(what) = act {
            self.act(what);
        }
    }

    // ---------- playback ----------

    /// Whether the keyboard acts on the video.
    pub(crate) fn on_video(&self) -> bool {
        self.tube.watch.is_some() && (self.tube.lead || matches!(self.view, View::Watch(_)))
    }

    /// What was started last, for colors, the tray and the desktop.
    pub(crate) fn face(&self) -> Option<Track> {
        match &self.tube.watch {
            Some(w) if self.tube.lead => Some(track(&w.clip)),
            _ => self.current.clone(),
        }
    }

    pub(crate) fn video_playing(&self) -> bool {
        self.tube.lead && self.tube.watch.as_ref().is_some_and(Watch::playing)
    }

    /// The music starts: the video waits.
    pub(crate) fn pause_video(&mut self) {
        self.tube.lead = false;
        if let Some(e) = self.tube.watch.as_ref().and_then(|w| w.engine.as_ref()) {
            e.set_paused(true);
        }
    }

    /// The video starts: the music waits, and nothing still on its way starts it again.
    fn pause_music(&mut self) {
        self.tube.lead = true;
        self.end_fade();
        (self.buffering, self.follow.waiting) = (false, false);
        if let Ok(e) = &self.engine {
            e.set_paused(true);
        }
    }

    pub(crate) fn open_clip(&mut self, clip: Clip) {
        if !matches!(&self.view, View::Watch(c) if c.id == clip.id) {
            self.set_view(View::Watch(Box::new(clip)));
        }
    }

    /// Start a video, unless it's the one that's open.
    pub(crate) fn play_clip(&mut self, clip: Clip) {
        if self.tube.watch.as_ref().is_some_and(|w| w.clip.id == clip.id) {
            return;
        }
        let address = self.warm.entry(clip.id.clone()).or_insert_with(|| (Default::default(), Instant::now()));
        if address.1.elapsed().as_secs() >= 3600 || address.0.failed() {
            *address = (Default::default(), Instant::now());
        }
        let address = address.0.clone();
        let old = self.tube.watch.take().and_then(|w| w.engine);
        let (engine, error) = match old.map_or_else(audio::Engine::new, Ok) {
            Ok(mut e) => {
                self.speed_of(&mut e);
                e.set_volume(self.lib.volume);
                e.start(audio::Input::YouTube(clip.id.clone(), address), 0.0);
                (Some(e), None)
            }
            Err(e) => (None, Some(format!("No audio output: {e}"))),
        };
        self.pause_music();
        self.tube.started += 1;
        let id = clip.id.clone();
        self.tube.watch = Some(Watch { clip, page: None, engine, picture: None, seen: Instant::now(), ended: false, error, open: false });
        self.spawn("video-page", move || Msg::VideoPage(id.clone(), youtube::page(&id)));
    }

    fn speed_of(&self, e: &mut audio::Engine) {
        e.speed = self.tube.speed;
        e.filter = (e.speed != 1.0).then(|| format!("atempo={}", e.speed));
    }

    pub(crate) fn toggle_video(&mut self) {
        let Some(w) = &mut self.tube.watch else { return };
        let play = !w.playing();
        if let Some(e) = &mut w.engine {
            if w.ended {
                e.restart(0.0);
            }
            e.set_paused(!play);
        }
        if play {
            w.ended = false;
            self.pause_music();
        }
    }

    pub(crate) fn seek_video(&mut self, to: f64) {
        let Some(w) = &mut self.tube.watch else { return };
        let to = to.clamp(0.0, (w.duration() - 0.5).max(0.0));
        w.ended = false;
        if let Some(e) = &mut w.engine {
            e.seek(to);
        }
    }

    pub(crate) fn skip_video(&mut self, by: f64) {
        if let Some(w) = &self.tube.watch {
            self.seek_video(w.position() + by);
        }
    }

    /// The first related video.
    pub(crate) fn next_video(&mut self) {
        let next = self.tube.watch.as_ref().and_then(|w| w.page.as_ref()?.as_ref().ok()?.related.first().cloned());
        let Some(next) = next else { return };
        if matches!(self.view, View::Watch(_)) {
            self.open_clip(next);
        } else {
            self.left_page();
            self.play_clip(next);
        }
    }

    /// Keep a video's page that's out of sight from starting its video again when it's returned to.
    fn left_page(&mut self) {
        let (view, back) = if self.tube.side == Side::YouTube { (&mut self.view, &mut self.back) } else { (&mut self.tube.other.0, &mut self.tube.other.1) };
        if matches!(view, View::Watch(_)) {
            *view = View::Videos;
            back.clear();
        }
    }

    fn close_video(&mut self) {
        self.set_video_full(false);
        self.tube.watch = None;
        (self.tube.lead, self.tube.awake) = (false, None);
        self.left_page();
    }

    pub(crate) fn set_video_full(&mut self, on: bool) {
        if self.tube.full != on {
            self.tube.full = on;
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        }
    }

    pub(crate) fn tube_tick(&mut self) {
        let volume = self.lib.volume;
        let Some(w) = &mut self.tube.watch else { return };
        if let Some(e) = &w.engine {
            e.set_volume(volume);
            w.error = e.take_error().or(w.error.take());
            w.ended = w.ended || (e.ended() && w.error.is_none());
        }
        // its page is off the screen: the sound goes on alone
        if w.picture.is_some() && w.seen.elapsed() > Duration::from_secs(1) {
            w.picture = None;
        }
        let playing = w.playing();
        if !playing || w.picture.is_none() {
            self.tube.awake = None;
        } else if self.tube.awake.is_none() {
            self.tube.awake = Some(awake::Awake::hold());
        }
        if playing {
            self.ctx.request_repaint();
        }
    }

    /// A new window: the picture's texture belonged to the old one.
    pub(crate) fn tube_attach(&mut self) {
        self.tube.full = false;
        if let Some(w) = &mut self.tube.watch {
            w.picture = None;
        }
    }

    /// What the desktop's media controls show while a video leads.
    pub(crate) fn video_now(&self) -> Option<(mpris::Now, f64)> {
        let w = self.tube.watch.as_ref().filter(|_| self.tube.lead)?;
        let now = mpris::Now {
            status: if w.playing() { "Playing" } else { "Paused" },
            // far from the ids the songs get
            id: (1 << 32) + self.tube.started,
            title: w.clip.title.clone(),
            artist: w.clip.channel.clone(),
            album: String::new(),
            art: Some(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", w.clip.id)),
            length: Some(w.duration()),
            volume: self.lib.volume as f64,
        };
        Some((now, w.position()))
    }

    /// F11 and Esc on a video's page.
    pub(crate) fn video_keys(&mut self, ctx: &egui::Context) {
        let pressed = |key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
        if self.tube.full && pressed(Key::Escape) {
            self.set_video_full(false);
        }
        if matches!(self.view, View::Watch(_)) && pressed(Key::F11) {
            self.set_video_full(!self.tube.full);
        }
    }

    fn act(&mut self, what: Do) {
        match what {
            Do::Toggle => self.toggle_video(),
            Do::Seek(to) => self.seek_video(to),
            Do::Full(on) => self.set_video_full(on),
            Do::Close => self.close_video(),
            Do::Open(clip) => self.open_clip(clip),
            Do::Web(url) => self.ctx.open_url(egui::OpenUrl::new_tab(url)),
            Do::Speed(v) => {
                self.tube.speed = v;
                if let Some(mut e) = self.tube.watch.as_mut().and_then(|w| w.engine.take()) {
                    let at = e.position();
                    self.speed_of(&mut e);
                    e.restart(at);
                    if let Some(w) = &mut self.tube.watch {
                        w.engine = Some(e);
                    }
                }
            }
        }
    }

    // ---------- search ----------

    fn search_videos(&mut self) {
        let q = self.tube.query.trim().to_owned();
        if q.is_empty() {
            return;
        }
        if let Some(id) = youtube::video_id(&q) {
            // the rest is filled in from its page
            self.tube.query.clear();
            return self.open_clip(Clip { id, ..Default::default() });
        }
        if !self.private && library::remember_search(&mut self.lib.video_searches, &q) {
            self.lib.save();
        }
        self.set_view(View::VideoSearch(q));
    }

    /// Ask for a list, or for more of it. What's there stays until the answer comes.
    fn find_videos(&mut self, list: &List, more: bool) {
        let held = self.tube.lists.entry(list.clone()).or_default();
        let next = held.found.more.clone();
        if held.loading || more && next.is_none() {
            return;
        }
        (held.loading, held.problem) = (true, None);
        let watched: Vec<String> = self.lib.watched.iter().take(5).map(|c| c.id.clone()).collect();
        if *list == List::Feed {
            self.tube.feed_from = watched.first().cloned();
        }
        let list = list.clone();
        self.spawn("videos", move || {
            let r = match (&list, next.filter(|_| more)) {
                (_, Some(next)) => youtube::search_more(&next),
                (List::Feed, None) => youtube::feed(&watched),
                (List::Topic(t), None) => youtube::topic(t),
                (List::Search(q), None) => youtube::search(q),
            };
            Msg::Videos(list, more, r)
        });
    }

    /// Home was asked for: picks that go with what you watched since the last ones.
    fn fresh_feed(&mut self) {
        if self.tube.lists.contains_key(&List::Feed) && self.lib.watched.first().map(|c| &c.id) != self.tube.feed_from.as_ref() {
            self.find_videos(&List::Feed, false);
        }
    }

    pub(crate) fn videos_found(&mut self, list: List, more: bool, r: Result<Found, String>) {
        self.busy.remove("videos");
        let held = self.tube.lists.entry(list).or_default();
        held.loading = false;
        match r {
            Ok(f) if more => {
                held.found.more = f.more;
                let known: HashSet<String> = held.found.clips.iter().map(|c| c.id.clone()).collect();
                held.found.clips.extend(f.clips.into_iter().filter(|c| !known.contains(&c.id)));
            }
            Ok(f) => {
                held.problem = f.clips.is_empty().then(|| "No videos found".into());
                held.found = f;
            }
            // what's there stays; the end of the list isn't asked for again
            Err(_) if more => held.found.more = None,
            Err(e) => held.problem = Some(e),
        }
    }

    pub(crate) fn video_page_ready(&mut self, id: &str, r: Result<Page, String>) {
        self.busy.remove("video-page");
        let Some(w) = self.tube.watch.as_mut().filter(|w| w.clip.id == id) else { return };
        if let Ok(p) = &r {
            let c = &mut w.clip;
            if c.title.is_empty() {
                (c.title, c.channel, c.channel_id, c.avatar) = (p.title.clone(), p.channel.clone(), p.channel_id.clone(), p.avatar.clone());
            }
            if !self.private {
                self.lib.watched.retain(|old| old.id != c.id);
                self.lib.watched.insert(0, c.clone());
                self.lib.watched.truncate(200);
                self.lib.save();
            }
        }
        w.page = Some(r.map(Arc::new));
    }

    pub(crate) fn focus_video_search(&mut self, ctx: &egui::Context) {
        ctx.memory_mut(|m| m.request_focus(egui::Id::new(FIELD)));
    }

    /// The search field of the top bar, with your last searches under it while you type.
    fn video_search(&mut self, ui: &mut Ui, r: Rect) {
        let id = egui::Id::new(FIELD);
        let button = Rect::from_min_max(pos2(r.right() - 64.0, r.top()), r.max);
        let bg = ui.painter().add(egui::Shape::Noop);
        let edit = egui::TextEdit::singleline(&mut self.tube.query)
            .id(id)
            .frame(egui::Frame::NONE)
            .font(FontId::proportional(15.0))
            .vertical_align(Align::Center)
            .hint_text(RichText::new("Search videos or paste a link").color(MUTED))
            .desired_width(f32::INFINITY);
        let field = ui.place(Rect::from_min_max(r.min + vec2(20.0, 0.0), pos2(button.left() - 36.0, r.bottom())), edit);
        let f = ui.ctx().animate_bool_with_time(id.with("focus"), field.has_focus(), 0.15);
        ui.painter().set(bg, egui::Shape::rect_filled(r, 20, white((12.0 + 6.0 * f) as u8)));
        let go = ui.interact(button, id.with("go"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Search");
        let h = ui.ctx().animate_bool_with_time(go.id, go.hovered(), 0.15);
        let round = egui::CornerRadius { nw: 0, sw: 0, ne: 20, se: 20 };
        ui.painter().rect_filled(button, round, white((16.0 + 14.0 * h) as u8));
        ui.painter().rect_stroke(r, 20, Stroke::new(1.0, lerp(white(30), white(110), f)), egui::StrokeKind::Inside);
        ui.painter().text(button.center(), egui::Align2::CENTER_CENTER, icon::MAGNIFYING_GLASS, FontId::proportional(18.0), TEXT);
        let mut search = go.clicked() || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if !self.tube.query.is_empty() {
            let clear = Rect::from_center_size(pos2(button.left() - 20.0, r.center().y), Vec2::splat(28.0));
            if icon_btn(&mut ui.new_child(egui::UiBuilder::new().max_rect(clear)), icon::X, None, 28.0).clicked() {
                self.tube.query.clear();
                field.request_focus();
            }
        }
        let typed = self.tube.query.trim().to_lowercase();
        let last: Vec<String> =
            self.lib.video_searches.iter().filter(|s| s.to_lowercase().contains(&typed) && s.to_lowercase() != typed).take(8).cloned().collect();
        self.tube.suggest = !last.is_empty() && !search && (field.has_focus() || self.tube.suggest);
        if self.tube.suggest {
            let (mut pick, mut forget) = (None, None);
            let area = egui::Area::new(id.with("last")).order(egui::Order::Foreground).fixed_pos(r.left_bottom() + vec2(0.0, 6.0)).show(ui.ctx(), |ui| {
                egui::Frame::new().fill(MENU).stroke(Stroke::new(1.0, HAIR)).corner_radius(14).inner_margin(8).show(ui, |ui| {
                    ui.set_width(r.width() - 16.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (i, q) in last.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.allocate_ui(vec2(ui.available_width() - 40.0, 36.0), |ui| {
                                if nav_item(ui, icon::CLOCK_COUNTER_CLOCKWISE, q, None, false, None, TEXT) {
                                    pick = Some(i);
                                }
                            });
                            if icon_btn(ui, icon::X, None, 28.0).on_hover_text("Remove search").clicked() {
                                forget = Some(i);
                            }
                        });
                    }
                });
            });
            // a press on the list takes the focus from the field: it stays until the pointer leaves
            self.tube.suggest = field.has_focus() || area.response.contains_pointer();
            if let Some(i) = forget {
                self.lib.video_searches.retain(|s| *s != last[i]);
                self.lib.save();
            }
            if let Some(i) = pick {
                self.tube.query = last[i].clone();
                self.tube.suggest = false;
                search = true;
            }
        }
        if search {
            ui.ctx().memory_mut(|m| m.surrender_focus(id));
            self.search_videos();
        }
    }

    // ---------- lists ----------

    /// Home: a feed, and topics to look into instead.
    pub(crate) fn videos_page(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            for (name, list) in std::iter::once(("All", List::Feed)).chain(youtube::TOPICS.iter().map(|t| (*t, List::Topic(t)))) {
                if topic_chip(ui, name, self.tube.home == list) {
                    self.tube.home = list;
                }
            }
        });
        ui.add_space(16.0);
        self.video_grid(ui, self.tube.home.clone());
    }

    pub(crate) fn video_results(&mut self, ui: &mut Ui, q: &str) {
        self.video_grid(ui, List::Search(q.to_owned()));
    }

    fn video_grid(&mut self, ui: &mut Ui, list: List) {
        if !self.tube.lists.contains_key(&list) {
            self.find_videos(&list, false);
        }
        let Some(held) = self.tube.lists.get(&list) else { return };
        if held.found.clips.is_empty() && held.problem.is_some() {
            let why = held.problem.clone().unwrap_or_default();
            ui.label(RichText::new(why).size(16.0).color(TEXT2));
            ui.add_space(12.0);
            if pill(ui, "Try again", white(26), TEXT).clicked() {
                self.find_videos(&list, false);
            }
            return;
        }
        let mut open = None;
        let mut rest = None;
        let out = egui::ScrollArea::vertical().id_salt(&list).auto_shrink(false).show(ui, |ui| {
            let gap = 16.0;
            let (cols, w) = card_columns(ui.available_width() - 12.0, 300.0, gap);
            let size = vec2(w, w * 9.0 / 16.0 + 92.0);
            ui.spacing_mut().item_spacing.y = 24.0;
            if held.found.clips.is_empty() {
                let a = ghost_alpha(ui);
                for _ in 0..3 {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, size.y), Sense::hover());
                    for i in 0..cols {
                        let at = r.min + vec2(i as f32 * (w + gap), 0.0);
                        let (pic, p) = (Rect::from_min_size(at, vec2(w, w * 9.0 / 16.0)), ui.painter());
                        p.rect_filled(pic, 12, white(a));
                        p.circle_filled(pic.left_bottom() + vec2(16.0, 28.0), 16.0, white(a));
                        p.rect_filled(Rect::from_min_size(pic.left_bottom() + vec2(44.0, 14.0), vec2(w * 0.7, 12.0)), 4, white(a));
                        p.rect_filled(Rect::from_min_size(pic.left_bottom() + vec2(44.0, 36.0), vec2(w * 0.4, 10.0)), 4, white(a * 2 / 3));
                    }
                }
            }
            for row in held.found.clips.chunks(cols) {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, size.y), Sense::hover());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                for (i, c) in row.iter().enumerate() {
                    let resp = clip_card(ui, &mut self.art, c, Rect::from_min_size(r.min + vec2(i as f32 * (w + gap), 0.0), size));
                    if resp.hovered() && ui.input(|i| i.pointer.time_since_last_movement()) > 0.15 {
                        rest = Some(track(c));
                    }
                    if resp.clicked() {
                        open = Some(c.clone());
                    }
                }
            }
            if held.found.more.is_some() {
                ui.vertical_centered(|ui| ui.spinner());
            }
            ui.add_space(24.0);
        });
        // the next ones, a screen before the end is reached
        if out.state.offset.y + out.inner_rect.height() * 2.0 > out.content_size.y {
            self.find_videos(&list, true);
        }
        if let Some(t) = rest {
            self.warm_up([&t]);
        }
        if let Some(c) = open {
            self.open_clip(c);
        }
    }

    /// The videos you watched, newest first.
    pub(crate) fn watched_page(&mut self, ui: &mut Ui) {
        let (mut open, mut forget) = (None, None);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(900.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("History").font(FontId::new(24.0, semibold())).color(TEXT));
                if !self.lib.watched.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Clear history").clicked() {
                            forget = Some(usize::MAX);
                        }
                    });
                }
            });
            ui.add_space(12.0);
            if self.lib.watched.is_empty() {
                ui.label(RichText::new("Videos you watch are listed here, on this device only").size(16.0).color(TEXT2));
            }
            ui.spacing_mut().item_spacing.y = 12.0;
            for (i, c) in self.lib.watched.iter().enumerate() {
                ui.horizontal(|ui| {
                    let row = ui.allocate_ui(vec2(ui.available_width() - 48.0, 132.0), |ui| clip_row(ui, &mut self.art, c, 234.0)).inner;
                    if row.clicked() {
                        open = Some(c.clone());
                    }
                    if icon_btn(ui, icon::X, None, 32.0).on_hover_text("Remove from history").clicked() {
                        forget = Some(i);
                    }
                });
            }
            ui.add_space(24.0);
        });
        match forget {
            Some(usize::MAX) => self.lib.watched.clear(),
            Some(i) => drop(self.lib.watched.remove(i)),
            None => {}
        }
        if forget.is_some() {
            self.lib.save();
        }
        if let Some(c) = open {
            self.open_clip(c);
        }
    }

    // ---------- a video's page ----------

    pub(crate) fn watch_page(&mut self, ui: &mut Ui) {
        let Some(w) = &self.tube.watch else { return self.set_view(View::Videos) };
        let (clip, page) = (w.clip.clone(), w.page.clone());
        let mut act = None;
        let tall = ui.available_height();
        egui::ScrollArea::vertical().id_salt(&clip.id).auto_shrink(false).show(ui, |ui| {
            let width = ui.available_width() - 12.0;
            let side = (width * 0.3).clamp(300.0, 400.0);
            let main = width - side - 28.0;
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.vertical(|ui| {
                    ui.set_width(main);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let (area, _) = ui.allocate_exact_size(vec2(main, (main * 9.0 / 16.0).min((tall - 120.0).max(220.0))), Sense::hover());
                    self.player(&mut ui.new_child(egui::UiBuilder::new().max_rect(area)), area, false);
                    ui.add_space(18.0);
                    self.about(ui, &clip, page.as_ref(), &mut act);
                    ui.add_space(32.0);
                });
                ui.add_space(28.0);
                ui.vertical(|ui| {
                    ui.set_width(side);
                    ui.spacing_mut().item_spacing.y = 12.0;
                    match &page {
                        Some(Ok(p)) if !p.related.is_empty() => {
                            ui.label(RichText::new("Related").font(FontId::new(18.0, semibold())).color(TEXT));
                            for c in &p.related {
                                if clip_row(ui, &mut self.art, c, 156.0).clicked() {
                                    act = Some(Do::Open(c.clone()));
                                }
                            }
                        }
                        None => ghost_rows(ui, 6),
                        _ => {}
                    }
                    ui.add_space(32.0);
                });
            });
        });
        if let Some(what) = act {
            self.act(what);
        }
    }

    /// Under the video: its title, who made it, and what they say about it.
    fn about(&mut self, ui: &mut Ui, clip: &Clip, page: Option<&Result<Arc<Page>, String>>, act: &mut Option<Do>) {
        let page = page.and_then(|p| p.as_ref().ok());
        let tall = block(ui.painter(), ui.cursor().min, &clip.title, FontId::new(22.0, semibold()), TEXT, ui.available_width(), 4);
        ui.allocate_space(vec2(ui.available_width(), tall));
        ui.add_space(14.0);
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
        let (channel, id, picture) = match page {
            Some(p) => (&p.channel, &p.channel_id, &p.avatar),
            None => (&clip.channel, &clip.channel_id, &clip.avatar),
        };
        let p = ui.painter().clone();
        let mut x = row.left();
        if let Some(who) = face(id, picture) {
            art_img(&p, &mut self.art, &who, Rect::from_min_size(row.min + vec2(0.0, 2.0), Vec2::splat(40.0)), 20);
            x += 52.0;
        }
        let subscribers = page.map_or("", |p| &p.subscribers);
        let up = if subscribers.is_empty() { 12.0 } else { 3.0 };
        text(&p, pos2(x, row.top() + up), channel, 15.0, TEXT, row.width() * 0.5, semibold());
        text(&p, pos2(x, row.top() + 24.0), subscribers, 13.0, TEXT2, row.width() * 0.5, FontFamily::Proportional);
        ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if icon_btn(ui, icon::ARROW_SQUARE_OUT, None, 36.0).on_hover_text("Open on YouTube").clicked() {
                *act = Some(Do::Web(web(&clip.id)));
            }
            if icon_btn(ui, icon::LINK, None, 36.0).on_hover_text("Copy link").clicked() {
                ui.ctx().copy_text(web(&clip.id));
                self.toast("Link copied");
            }
        });
        ui.add_space(16.0);
        let Some(page) = page else { return };
        let open = self.tube.watch.as_ref().is_some_and(|w| w.open);
        let mut toggle = false;
        egui::Frame::new().fill(white(12)).corner_radius(12).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let likes = if page.likes.is_empty() { String::new() } else { format!("{} likes", page.likes) };
            ui.label(RichText::new(dotted(&[&page.views, &page.date, &likes])).font(FontId::new(13.5, semibold())).color(TEXT));
            if page.description.trim().is_empty() {
                return;
            }
            ui.add_space(8.0);
            let more = self.description(ui, page, open, act);
            if open || more {
                ui.add_space(8.0);
                let label = RichText::new(if open { "Show less" } else { "Show more" }).font(FontId::new(13.5, semibold())).color(TEXT);
                toggle = ui.add(egui::Label::new(label).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
            }
        });
        if toggle && let Some(w) = &mut self.tube.watch {
            w.open = !open;
        }
    }

    /// The description with links that work; a time in it jumps there. True when it's cut short.
    fn description(&self, ui: &mut Ui, page: &Page, open: bool, act: &mut Option<Do>) -> bool {
        let font = FontId::proportional(14.0);
        let rows = if open { usize::MAX } else { 3 };
        let chars: Vec<char> = library::plain_text(&page.description).chars().collect();
        let piece = |a: usize, b: usize| chars[a.min(chars.len())..b.min(chars.len())].iter().collect::<String>();
        // the text as it's drawn, with the link each piece belongs to
        let mut pieces: Vec<(String, Option<usize>)> = vec![];
        let mut cut = false;
        if rtl::has(&page.description) {
            let (mut start, mut left) = (0, rows);
            for para in chars.split(|c| *c == '\n') {
                if left == 0 {
                    cut = true;
                    break;
                }
                let mut words: Vec<(String, usize)> = vec![];
                for (i, c) in para.iter().enumerate().filter(|(_, c)| !c.is_whitespace()) {
                    match words.last_mut().filter(|_| i > 0 && !para[i - 1].is_whitespace()) {
                        Some((w, _)) => w.push(*c),
                        None => words.push((c.to_string(), start + i)),
                    }
                }
                let texts: Vec<&str> = words.iter().map(|w| w.0.as_str()).collect();
                let lines = rtl::fit(ui.painter(), &texts, &font, ui.available_width(), left);
                left -= lines.len().max(1).min(left);
                for line in &lines {
                    for &i in line {
                        cut |= i == rtl::CUT;
                        let link = words.get(i).and_then(|w| page.links.iter().position(|(r, _)| r.contains(&w.1)));
                        pieces.push((words.get(i).map_or("…".into(), |w| rtl::turned(&w.0)), link));
                        pieces.push((" ".into(), None));
                    }
                    pieces.push(("\n".into(), None));
                }
                if lines.is_empty() {
                    pieces.push(("\n".into(), None));
                }
                start += para.len() + 1;
            }
            pieces.pop();
        } else {
            let mut at = 0;
            for (n, (r, _)) in page.links.iter().enumerate().filter(|(_, (r, _))| r.start < r.end) {
                if r.start >= at {
                    pieces.push((piece(at, r.start), None));
                    pieces.push((piece(r.start, r.end), Some(n)));
                    at = r.end;
                }
            }
            pieces.push((piece(at, chars.len()), None));
        }
        let mut job = egui::text::LayoutJob::default();
        let mut links: Vec<(Range<usize>, &Link)> = vec![];
        let mut at = 0;
        for (s, link) in &pieces {
            job.append(s, 0.0, egui::TextFormat::simple(font.clone(), if link.is_some() { LINK_BLUE } else { TEXT2 }));
            let end = at + s.chars().count();
            links.extend(link.map(|n| (at..end, &page.links[n].1)));
            at = end;
        }
        job.wrap = egui::text::TextWrapping { max_width: ui.available_width(), max_rows: rows, ..Default::default() };
        let g = ui.painter().layout_job(job);
        let (r, resp) = ui.allocate_exact_size(g.size(), Sense::click());
        ui.painter().galley(r.min, g.clone(), TEXT2);
        let under = resp.hover_pos().and_then(|p| {
            let on = g.cursor_from_pos(p - r.min).index;
            links.iter().find(|(r, _)| r.contains(&usize::from(on)))
        });
        if let Some((_, link)) = under {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                *act = Some(match link {
                    Link::Time(s) => Do::Seek(*s),
                    Link::Video(id) => Do::Open(Clip { id: id.clone(), ..Default::default() }),
                    Link::Web(url) => Do::Web(url.clone()),
                });
            }
        }
        g.elided || cut
    }

    // ---------- the player ----------

    /// The picture and its controls, which show while the pointer moves or nothing plays.
    fn player(&mut self, ui: &mut Ui, area: Rect, full: bool) {
        let Some(mut w) = self.tube.watch.take() else { return };
        let mut act = None;
        let radius = if full { 0 } else { 12 };
        let resp = ui.interact(area, egui::Id::new("video"), Sense::click());
        ui.painter().rect_filled(area, radius, Color32::BLACK);
        let picture = w.error.is_none() && self.paint_video(ui, &mut w, area, radius);
        if !picture && let Some(a) = self.art.get_hi(&track(&w.clip)) {
            draw_art(ui.painter(), a, area, radius);
            ui.painter().rect_filled(area, radius, black(90));
        }
        let (playing, loading) = (w.playing(), w.loading() || w.picture.as_ref().is_some_and(|v| v.loading()));
        let p = ui.painter().clone();
        let c = area.center();
        if let Some(why) = &w.error {
            p.rect_filled(area, radius, black(150));
            p.text(c - vec2(0.0, 40.0), egui::Align2::CENTER_CENTER, "This video can't be played here", FontId::new(17.0, semibold()), TEXT);
            block(&p, pos2(area.left() + 40.0, c.y - 18.0), why, FontId::proportional(13.0), TEXT2, area.width() - 80.0, 1);
            ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_center_size(c + vec2(0.0, 36.0), vec2(170.0, 36.0))), |ui| {
                if pill(ui, &format!("{}  Open on YouTube", icon::ARROW_SQUARE_OUT), white(40), TEXT).clicked() {
                    act = Some(Do::Web(web(&w.clip.id)));
                }
            });
        } else if loading && playing {
            let t = ui.input(|i| i.time) as f32;
            let arc = (0..24).map(|i| c + Vec2::angled(t * 5.0 + i as f32 * 0.19) * 12.0).collect();
            p.circle_filled(c, 26.0, black(150));
            p.add(egui::Shape::line(arc, Stroke::new(2.5, TEXT)));
            ui.ctx().request_repaint();
        } else if !playing {
            let ic = if w.ended { icon::ARROW_CLOCKWISE } else { icon::PLAY };
            p.circle_filled(c, 34.0, black(150));
            let font = if w.ended { FontId::proportional(28.0) } else { FontId::new(28.0, filled()) };
            p.text(c + vec2(if w.ended { 0.0 } else { 2.0 }, 0.0), egui::Align2::CENTER_CENTER, ic, font, TEXT);
        }
        if resp.double_clicked() {
            act = Some(Do::Full(!full));
        } else if resp.clicked() && w.error.is_none() {
            act = Some(Do::Toggle);
        }

        let strip = Rect::from_min_max(pos2(area.left(), area.bottom() - if full { 96.0 } else { 76.0 }), area.max);
        let (over, still) = ui.input(|i| (i.pointer.hover_pos().filter(|p| area.contains(*p)), i.pointer.time_since_last_movement() > 2.5));
        let over = over.filter(|_| ui.rect_contains_pointer(area));
        let busy = over.is_some_and(|p| strip.contains(p)) || egui::Popup::is_any_open(ui.ctx());
        let shown = ui.ctx().animate_bool_with_time(resp.id.with("controls"), !playing || busy || (over.is_some() && !still), 0.15);
        if full && shown == 0.0 {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
        }
        if shown > 0.0 && w.error.is_none() {
            let pad = if full { 32.0 } else { 16.0 };
            ui.scope_builder(egui::UiBuilder::new().max_rect(strip.shrink2(vec2(pad, 0.0))), |ui| {
                ui.set_opacity(shown);
                // a click between the buttons isn't meant for the video
                ui.interact(strip, resp.id.with("strip"), Sense::click());
                let mut shade = egui::Mesh::default();
                for (y, color) in [(strip.top() - 40.0, Color32::TRANSPARENT), (strip.center().y, black(150)), (strip.bottom() - radius as f32, black(200))] {
                    shade.colored_vertex(pos2(strip.left(), y), color);
                    shade.colored_vertex(pos2(strip.right(), y), color);
                }
                for i in [0, 2] {
                    shade.add_triangle(i, i + 1, i + 2);
                    shade.add_triangle(i + 1, i + 3, i + 2);
                }
                ui.painter().add(egui::Shape::mesh(shade));
                let foot = Rect::from_min_max(pos2(strip.left(), strip.bottom() - radius as f32), strip.max);
                ui.painter().rect_filled(foot, CornerRadius { nw: 0, ne: 0, sw: radius, se: radius }, black(200));
                ui.spacing_mut().item_spacing = vec2(4.0, 0.0);
                ui.add_space(6.0);
                let (at, length) = (w.position().min(w.duration()), w.duration());
                if let Some(to) = seek_bar(ui, ui.available_width(), at, length) {
                    act = Some(Do::Seek(to));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let play_tip = with_key(if playing { "Pause" } else { "Play" }, &self.lib.settings.shortcuts.label(Action::PlayPause));
                    if icon_btn(ui, if playing { icon::PAUSE } else { icon::PLAY }, Some(TEXT), 36.0).on_hover_text(play_tip).clicked() {
                        act = Some(Do::Toggle);
                    }
                    for (ic, tip, by) in [(icon::REWIND, "Back 10 seconds", -10.0), (icon::FAST_FORWARD, "Forward 10 seconds", 10.0)] {
                        if icon_btn(ui, ic, None, 36.0).on_hover_text(tip).clicked() {
                            act = Some(Do::Seek(at + by));
                        }
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("{}  /  {}", fmt_time(at), fmt_time(length))).size(13.0).color(TEXT));
                    if full {
                        ui.add_space(16.0);
                        ui.add_sized([ui.available_width() * 0.5, 20.0], egui::Label::new(RichText::new(&w.clip.title).size(14.0).color(TEXT2)).truncate());
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let (ic, tip) = if full { (icon::ARROWS_IN, "Exit full screen  Esc") } else { (icon::ARROWS_OUT, "Full screen  F11") };
                        if icon_btn(ui, ic, None, 36.0).on_hover_text(tip).clicked() {
                            act = Some(Do::Full(!full));
                        }
                        let speed = self.tube.speed;
                        let gauge = icon_btn(ui, icon::GAUGE, (speed != 1.0).then_some(self.aura.accent), 36.0).on_hover_text(format!("Speed  {speed}×"));
                        egui::Popup::menu(&gauge).show(|ui| {
                            for v in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
                                if ui.button(if v == speed { format!("{v}×  {}", icon::CHECK) } else { format!("{v}×") }).clicked() {
                                    act = Some(Do::Speed(v));
                                }
                            }
                        });
                        ui.add_space(4.0);
                        self.volume(ui);
                    });
                });
            });
        }
        self.tube.watch = Some(w);
        if let Some(what) = act {
            self.act(what);
        }
    }

    /// Draw the picture as large as fits. False when there's none yet.
    fn paint_video(&mut self, ui: &Ui, w: &mut Watch, area: Rect, radius: u8) -> bool {
        w.seen = Instant::now();
        let at = w.position();
        // the sound gets the network first
        if w.picture.is_none() && !w.engine.as_ref().is_some_and(|e| e.elapsed_audio() > 0.2 || e.paused()) {
            return false;
        }
        let height = match area.height() * ui.ctx().pixels_per_point() {
            h if h <= 540.0 => 480,
            h if h <= 800.0 => 720,
            _ => 1080,
        };
        let v = w.picture.get_or_insert_with(|| video::Video::new(&w.clip.id, height, at));
        if v.gave_up() {
            self.toast("Couldn't load the picture");
        }
        v.show(ui.ctx(), at, height);
        let Some(tex) = &v.tex else { return false };
        let size = tex.size_vec2();
        let r = Rect::from_center_size(area.center(), size * (area.width() / size.x).min(area.height() / size.y));
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        // the corners are the area's: a narrower picture has none
        let radius = if r.width() < area.width() - 2.0 { 0 } else { radius };
        ui.painter().add(egui::epaint::RectShape::filled(r, radius, Color32::WHITE).with_texture(tex.id(), uv));
        true
    }

    /// The video over the whole screen. False when there's none to show.
    pub(crate) fn video_screen(&mut self, ui: &mut Ui) -> bool {
        if !self.tube.full {
            return false;
        }
        if self.tube.watch.is_none() || !matches!(self.view, View::Watch(_)) {
            self.set_video_full(false);
            return false;
        }
        self.player(ui, ui.max_rect(), true);
        true
    }

    /// The player bar while a video leads.
    pub(crate) fn video_dock(&mut self, ui: &mut Ui, left: Rect, center: Rect, right: Rect) {
        let Some(w) = &self.tube.watch else { return };
        let (clip, playing, loading, at, length) = (w.clip.clone(), w.playing(), w.loading(), w.position(), w.duration());
        let mut act = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
            let r = Rect::from_center_size(pos2(left.left() + 44.0, left.center().y), vec2(88.0, 50.0));
            let resp = ui.interact(left, egui::Id::new("dock-video"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            art_img(ui.painter(), &mut self.art, &track(&clip), r, 8);
            let x = r.right() + 12.0;
            text(ui.painter(), pos2(x, r.top() + 6.0), &clip.title, 14.0, TEXT, left.right() - x, semibold());
            text(ui.painter(), pos2(x, r.top() + 26.0), &clip.channel, 13.0, TEXT2, left.right() - x, FontFamily::Proportional);
            if resp.on_hover_text("Open the video").clicked() {
                act = Some(Do::Open(clip.clone()));
            }
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(center), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.add_space((ui.available_width() - 132.0) / 2.0);
                if icon_btn(ui, icon::REWIND, None, 32.0).on_hover_text("Back 10 seconds").clicked() {
                    act = Some(Do::Seek(at - 10.0));
                }
                if play_btn(ui, playing, loading).clicked() {
                    act = Some(Do::Toggle);
                }
                if icon_btn(ui, icon::FAST_FORWARD, None, 32.0).on_hover_text("Forward 10 seconds").clicked() {
                    act = Some(Do::Seek(at + 10.0));
                }
            });
            ui.horizontal(|ui| {
                let time = |s| egui::Label::new(RichText::new(fmt_time(s)).size(12.0).color(MUTED));
                ui.add_sized([40.0, 16.0], time(at));
                if let Some(to) = seek_bar(ui, ui.available_width() - 48.0, at, length) {
                    act = Some(Do::Seek(to));
                }
                ui.add_sized([40.0, 16.0], time(length));
            });
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if icon_btn(ui, icon::X, None, 32.0).on_hover_text("Close the video").clicked() {
                act = Some(Do::Close);
            }
            ui.add_space(8.0);
            self.volume(ui);
        });
        if let Some(what) = act {
            self.act(what);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_is_on_one_side_and_settings_on_both() {
        let clip = Box::new(Clip::default());
        assert!(View::Watch(clip).side() == Some(Side::YouTube) && View::Watched.side() == Some(Side::YouTube));
        assert!(View::Home.side() == Some(Side::Music) && View::NowPlaying.side() == Some(Side::Music) && View::YouTube.side() == Some(Side::Music));
        assert!(View::Settings.side().is_none());
    }

    #[test]
    fn details_leave_out_what_is_missing() {
        assert_eq!(dotted(&["1M views", "", "3 years ago"]), "1M views  ·  3 years ago");
        assert_eq!(dotted(&["", ""]), "");
    }
}
