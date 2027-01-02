//! The YouTube side: videos beside the music, not in it. It has its own pages, searches and player, and a sound engine
//! of its own, so the queue and the song's place are as you left them. Starting one side pauses the other.

use super::*;
use clips::{Shelf, block, clip_row, dotted, face, frame, subscribe_button, track, web};
use comments::Talk;
use egui_phosphor::fill;
use std::ops::Range;
use subtitles::{Caption, Cue};
use youtube::{Channel, Chapter, Clip, Filter, Link, Page};

#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) enum Side {
    #[default]
    Music,
    YouTube,
}

/// How tall the bar across the top is
pub(crate) const TOP: f32 = 76.0 + edge::ROOM as f32;
/// The search field's id
const FIELD: &str = "video-search";

/// A list of videos on a page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum List {
    Feed,
    Topic(&'static str),
    Search(String, Filter),
    /// A channel's videos, in one of the orders they come in
    Channel(String, usize),
    /// A channel's videos about some words
    Within(String, String),
}

pub(crate) struct Tube {
    pub(crate) side: Side,
    /// The page the other side is on, and its pages to go back and forward to
    other: (View, Vec<View>, Vec<View>),
    pub(crate) query: String,
    /// Which videos the search is for
    pub(crate) filter: Filter,
    /// Your last searches are open under the field
    suggest: bool,
    pub(crate) shelf: Shelf,
    watch: Option<Watch>,
    /// The video was started last: the player bar and media keys act on it, not on the music.
    pub(crate) lead: bool,
    full: bool,
    speed: f64,
    /// How many videos were started, to tell the desktop one from the next
    started: u64,
    /// Held while a video plays, so the screen stays on
    awake: Option<awake::Awake>,
    /// The playlist the open video is played from
    pub(crate) line: Option<lists::Line>,
    pub(crate) windows: lists::Windows,
    pub(crate) drawer: side::Drawer,
    pub(crate) past: history::Past,
}

impl Default for Tube {
    fn default() -> Self {
        Self {
            side: Side::Music,
            other: (View::Videos, vec![], vec![]),
            query: String::new(),
            filter: Filter::default(),
            suggest: false,
            shelf: Shelf::default(),
            watch: None,
            lead: false,
            full: false,
            speed: 1.0,
            started: 0,
            awake: None,
            line: None,
            windows: Default::default(),
            drawer: Default::default(),
            past: Default::default(),
        }
    }
}

/// The sound waiting for the picture, so they start together, also after a jump or when the connection was gone.
#[derive(Default)]
struct Hold {
    since: Option<Instant>,
    /// When it last went on. None when it may wait again right away.
    done: Option<Instant>,
}

impl Hold {
    /// A picture that takes longer doesn't keep the sound.
    const MOST: Duration = Duration::from_secs(10);
    /// One that's late all the time, on a slow computer, would stop the sound over and over.
    const REST: Duration = Duration::from_secs(20);

    /// Whether the sound waits now, with the picture `lost` or `ready`.
    fn holds(&mut self, lost: bool, ready: bool, now: Instant) -> bool {
        match self.since {
            Some(since) if ready || now - since > Self::MOST => (self.since, self.done) = (None, Some(now)),
            None if lost && self.done.is_none_or(|d| now - d > Self::REST) => self.since = Some(now),
            _ => {}
        }
        self.since.is_some()
    }
}

/// The open video.
struct Watch {
    clip: Clip,
    page: Option<Result<Arc<Page>, String>>,
    /// How many disliked it, once that's known
    dislikes: String,
    engine: Option<audio::Engine>,
    picture: Option<video::Video>,
    /// When the picture was last on screen: it only loads while it is.
    seen: Instant,
    hold: Hold,
    ended: bool,
    error: Option<String>,
    /// The whole description is showing
    open: bool,
    /// The page goes back up to the picture
    up: bool,
    talk: Talk,
    /// When where you stopped was last kept
    kept: Instant,
    /// When a live stream's sound began here, and where the broadcast was then
    began: Option<(Instant, f64)>,
    /// The subtitles asked for, by their language; no cues until they're here
    subtitles: Option<(String, Vec<Cue>)>,
}

impl Watch {
    fn playing(&self) -> bool {
        !self.ended && self.engine.as_ref().is_some_and(|e| e.active() && !e.paused())
    }
    fn loading(&self) -> bool {
        self.playing() && (self.hold.since.is_some() || self.engine.as_ref().is_some_and(|e| e.elapsed_audio() < 0.05))
    }
    /// The sound goes on without waiting for the picture.
    fn let_go(&mut self) {
        self.hold.since = None;
        if let Some(e) = &self.engine {
            e.hold(false);
        }
    }
    /// It's happening now: no length, and no place to go on from.
    fn live(&self) -> bool {
        // what the sound says counts: a list may be old, and a link says nothing
        self.engine.as_ref().filter(|e| e.elapsed_audio() > 0.0).map_or(self.clip.live, |e| e.live())
    }
    /// What's playing of a live stream was a while ago: it was paused.
    fn behind(&self) -> bool {
        self.live() && self.began.is_some_and(|(since, at)| since.elapsed().as_secs_f64() - (self.position() - at) > 5.0)
    }
    fn chapters(&self) -> &[Chapter] {
        self.page.as_ref().and_then(|p| p.as_ref().ok()).map_or(&[], |p| &p.chapters)
    }
    fn position(&self) -> f64 {
        self.engine.as_ref().map_or(0.0, |e| e.position())
    }
    fn duration(&self) -> f64 {
        self.engine.as_ref().and_then(|e| e.duration()).unwrap_or(self.clip.length)
    }
}

impl Tube {
    /// The open video's comments, its id, and what to ask for the first of them.
    pub(crate) fn talk(&mut self) -> Option<(String, String, &mut Talk)> {
        let w = self.watch.as_mut()?;
        let first = w.page.as_ref()?.as_ref().ok()?.comments.clone()?;
        Some((w.clip.id.clone(), first, &mut w.talk))
    }
}

/// What a click on a page asks for, done once it's drawn.
pub(crate) enum Do {
    Toggle,
    /// What's happening now in a live stream
    Live,
    Seek(f64),
    /// A time read on the page: there, with the picture in view
    Show(f64),
    Full(bool),
    Speed(f64),
    /// The language of the subtitles, empty for none
    Subtitles(String),
    /// The picture's height, 0 to fit its size on screen
    Quality(u32),
    Close,
    Open(Clip),
    Web(String),
    Copy(String),
    Channel(String),
    Subscribe(Channel),
    Like(Clip),
    Dislike(Clip),
    Later(Clip),
    /// Choose the playlists it's in
    Save(Clip),
    Go(View),
    /// Everything on a playlist's page, one after another, in order or mixed
    PlayAll(View, bool),
    /// The video before or after this one in the playlist
    Along(isize),
    LeaveLine,
    /// A name for a playlist, or for a new one
    NameList(Option<String>),
    DeleteList(String),
    /// Take a video out of the list whose page this is
    Remove(String),
    /// Open a playlist of YouTube's
    Linked(String),
    KeepLinked(String),
    Import,
    Hide(Clip),
    HideChannel(Clip),
    /// The pointer rests on it: have its sound ready
    Warm(Clip),
}

/// The chapter a moment is in.
fn chapter_at(all: &[Chapter], at: f64) -> Option<&Chapter> {
    all.iter().rev().find(|c| c.start <= at + 0.01)
}

/// The seek bar, parted by chapters, with the time under the pointer. The second to go to, when one was picked.
fn seek_bar(ui: &mut Ui, w: f32, at: f64, length: f64, chapters: &[Chapter]) -> Option<f64> {
    let (bar, jump) = slider(ui, w, (at / length.max(1.0)) as f32, false, VIDEO_RED);
    for c in chapters.iter().filter(|c| c.start > 0.0 && c.start < length) {
        let x = bar.rect.left() + bar.rect.width() * (c.start / length) as f32;
        ui.painter().rect_filled(Rect::from_center_size(pos2(x, bar.rect.center().y), vec2(2.0, 6.0)), 0, black(210));
    }
    if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|_| bar.hovered() || bar.dragged()) {
        let x = p.x.clamp(bar.rect.left(), bar.rect.right());
        let label = Rect::from_center_size(pos2(x, bar.rect.top() - 18.0), vec2(64.0, 26.0));
        let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, bar.id));
        p.rect_filled(label, 8, MENU);
        let secs = ((x - bar.rect.left()) / bar.rect.width()) as f64 * length;
        p.text(label.center(), egui::Align2::CENTER_CENTER, fmt_time(secs), FontId::proportional(13.0), TEXT);
        if let Some(c) = chapter_at(chapters, secs) {
            let w = p.layout_no_wrap(c.title.clone(), FontId::proportional(13.0), TEXT).size().x.min(320.0);
            // kept over the bar at both ends
            let mid = x.clamp((bar.rect.left() + w / 2.0).min(bar.rect.center().x), (bar.rect.right() - w / 2.0).max(bar.rect.center().x));
            let r = Rect::from_center_size(pos2(mid, label.top() - 18.0), vec2(w + 20.0, 28.0));
            p.rect_filled(r, 8, MENU);
            text(&p, pos2(r.left() + 10.0, r.center().y - 8.0), &c.title, 13.0, TEXT, w + 1.0, FontFamily::Proportional);
        }
    }
    jump.map(|f| f as f64 * length)
}

/// "Live", or the way back there once it was paused. True when that was clicked.
fn live_label(ui: &mut Ui, behind: bool, size: f32, color: Color32) -> bool {
    if !behind {
        ui.label(RichText::new("Live").size(size).color(color));
        // paused, nothing else brings the moment it's behind
        ui.ctx().request_repaint_after(Duration::from_secs(1));
        return false;
    }
    let label = |color| RichText::new(format!("Back to live  {}", icon::SKIP_FORWARD)).size(size).color(color);
    let hovered = ui.ctx().read_response(ui.next_auto_id()).is_some_and(|r| r.hovered());
    ui.add(egui::Label::new(label(if hovered { TEXT } else { TEXT2 })).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Where to go on with a video: from the start after a few seconds of it, or once it was nearly over.
fn resume_at(c: &Clip) -> f64 {
    if c.stopped < 10.0 || c.stopped > c.length * 0.97 || c.stopped > c.length - 15.0 { 0.0 } else { c.stopped }
}

pub(crate) fn take_out(clips: &mut Vec<Clip>, id: &str) -> bool {
    let before = clips.len();
    clips.retain(|c| c.id != id);
    clips.len() < before
}

/// Like and dislike, each with how many did where that's known. True for the first, false for the second.
fn thumbs(ui: &mut Ui, likes: &str, dislikes: &str, liked: bool, disliked: bool) -> Option<bool> {
    let words = [likes, dislikes].map(|n| ui.painter().layout_no_wrap(n.to_owned(), FontId::new(14.0, semibold()), TEXT));
    let [l, d] = words.each_ref().map(|g| if g.is_empty() { 0.0 } else { g.size().x + 8.0 });
    let (r, _) = ui.allocate_exact_size(vec2(92.0 + l + d, 36.0), Sense::hover());
    let up = Rect::from_min_max(r.min, pos2(r.left() + 46.0 + l, r.bottom()));
    let down = Rect::from_min_max(pos2(up.right(), r.top()), r.max);
    let mut hit = None;
    ui.painter().rect_filled(r, 18, white(26));
    let marks = [
        (up, if liked { fill::THUMBS_UP } else { icon::THUMBS_UP }, liked, "Like", 24.0, CornerRadius { nw: 18, sw: 18, ne: 0, se: 0 }),
        (down, if disliked { fill::THUMBS_DOWN } else { icon::THUMBS_DOWN }, disliked, "Dislike", 22.0, CornerRadius { nw: 0, sw: 0, ne: 18, se: 18 }),
    ];
    for ((part, ic, on, name, x, corners), words) in marks.into_iter().zip(words) {
        let resp = ui.interact(part, ui.id().with(name), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
        ui.painter().rect_filled(part, corners, white((20.0 * h) as u8));
        let font = FontId::new(19.0, if on { filled() } else { FontFamily::Proportional });
        ui.painter().text(pos2(part.left() + x, part.center().y), egui::Align2::CENTER_CENTER, ic, font, TEXT);
        let estimate = name == "Dislike" && !words.is_empty();
        ui.painter().galley(pos2(part.left() + x + 16.0, r.center().y - words.size().y / 2.0), words, TEXT);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, name));
        let tip = match (on, estimate) {
            (true, _) => "Take it back",
            (_, true) => "Dislike (estimated)",
            _ => name,
        };
        if resp.on_hover_text(tip).clicked() {
            hit = Some(name == "Like");
        }
    }
    ui.painter().vline(up.right(), r.shrink2(vec2(0.0, 9.0)).y_range(), Stroke::new(1.0, white(40)));
    hit
}

impl View {
    /// The side this page is on; Settings belongs to both.
    fn side(&self) -> Option<Side> {
        match self {
            View::Settings => None,
            View::Videos | View::VideoSearch(_) | View::Watched | View::Watch(_) | View::Subscriptions | View::Channel(_) => Some(Side::YouTube),
            View::Later | View::Liked | View::VideoLists | View::VideoList(_) | View::LinkedList(_) => Some(Side::YouTube),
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

    /// Before opening a page: be on its side. False when that side isn't used.
    pub(crate) fn side_of(&mut self, v: &View) -> bool {
        let Some(side) = v.side() else { return true };
        let used = self.uses(side);
        if used {
            self.set_side(side);
        }
        used
    }

    fn uses(&self, side: Side) -> bool {
        if side == Side::Music { self.lib.settings.music() } else { self.lib.settings.youtube() }
    }

    /// Off a side that isn't used (anymore), with nothing left playing there. Settings stays open.
    pub(crate) fn keep_to_sides(&mut self) {
        if self.uses(self.tube.side) {
            return;
        }
        let settings = self.view == View::Settings;
        let (home, other) = match self.tube.side {
            Side::Music => (View::Home, Side::YouTube),
            Side::YouTube => (View::Videos, Side::Music),
        };
        if other == Side::YouTube {
            if self.playing() {
                self.toggle_play();
            }
        } else {
            self.close_video();
        }
        self.view = home;
        self.back.clear();
        self.fwd.clear();
        self.set_side(other);
        if settings {
            self.set_view(View::Settings);
        }
    }

    /// The button beside the name: shows the side you're on, and pressed goes to the other.
    pub(crate) fn mode_button(&mut self, ui: &mut Ui) {
        if !(self.lib.settings.music() && self.lib.settings.youtube()) {
            return;
        }
        let video = self.tube.side == Side::YouTube;
        let (r, resp) = ui.allocate_exact_size(vec2(40.0, 32.0), Sense::click());
        self.marks.insert("sides", r);
        let t = ui.ctx().animate_bool_with_time(egui::Id::new("mode"), video, 0.25);
        let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
        let p = ui.painter();
        p.rect_filled(r, 10, white((18.0 * hov) as u8));
        // one turns into the other: the old mark shrinks away while the new one grows
        for (ic, size, color, t) in [(fill::MUSIC_NOTES, 18.0, TEXT, 1.0 - t), (fill::YOUTUBE_LOGO, 21.0, VIDEO_RED, t)] {
            if t > 0.0 {
                p.text(r.center(), egui::Align2::CENTER_CENTER, ic, FontId::new(size * (0.4 + 0.6 * t), filled()), color.gamma_multiply(t));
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
            .exact_size(TOP)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().inner_margin(Margin { left: 12, right: 32, top: 20 + edge::ROOM, bottom: 12 }))
            .show(ui, |ui| self.tube_top(ui));
        self.tube_side(ui);
        let left = if matches!(self.view, View::Watch(_)) { 32 } else { 16 };
        egui::CentralPanel::default().frame(egui::Frame::new().inner_margin(Margin { left, right: 20, top: 4, bottom: 0 })).show(ui, |ui| self.central(ui));
        self.mini_player(ui.ctx());
    }

    fn tube_top(&mut self, ui: &mut Ui) {
        let bar = ui.max_rect();
        self.brand(ui);
        let right = Rect::from_min_max(pos2(bar.right() - 112.0, bar.top() + 4.0), bar.max);
        self.top_bar(&mut ui.new_child(egui::UiBuilder::new().max_rect(right)));
        let music = !self.tube.lead && self.song().is_some() && self.engine.as_ref().is_ok_and(|e| e.active());
        let end = right.left() - 16.0 - if music { 216.0 } else { 0.0 };
        if music {
            self.music_chip(ui, Rect::from_min_size(pos2(end + 16.0, bar.top() + 2.0), vec2(200.0, 36.0)));
        }
        let fold = Rect::from_min_size(pos2(bar.left() + 200.0, bar.top()), Vec2::splat(36.0));
        self.side_button(&mut ui.new_child(egui::UiBuilder::new().max_rect(fold)));
        let start = bar.left() + 300.0;
        let searching = matches!(self.view, View::VideoSearch(_));
        let end = end - if searching { 48.0 } else { 0.0 };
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
        if searching {
            let r = Rect::from_min_size(pos2(x + w + 8.0, bar.top()), Vec2::splat(40.0));
            clips::filters(&mut ui.new_child(egui::UiBuilder::new().max_rect(r)), &mut self.tube.filter);
        }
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

    /// Room at a page's end, to scroll what's there out from under the video in the corner.
    pub(crate) fn under_mini(&self) -> f32 {
        if self.tube.lead && self.tube.watch.is_some() { 270.0 } else { 0.0 }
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
                art_img(ui.painter(), &mut self.art, &frame(&w.clip), pic, 8);
            }
            if resp.on_hover_text("Open the video").clicked() {
                act = Some(Do::Open(w.clip.clone()));
            }
            if !w.live() {
                let line = Rect::from_min_size(pic.left_bottom() + vec2(0.0, 4.0), vec2(pic.width(), 2.0));
                ui.painter().rect_filled(line, 1, white(34));
                let done = (w.position() / w.duration().max(1.0)).clamp(0.0, 1.0) as f32;
                ui.painter().rect_filled(Rect::from_min_size(line.min, vec2(line.width() * done, 2.0)), 1, VIDEO_RED);
            }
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
            _ => self.song().cloned(),
        }
    }

    /// The song that's loaded; none while the music side isn't used.
    pub(crate) fn song(&self) -> Option<&Track> {
        self.current.as_ref().filter(|_| self.lib.settings.music())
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
        self.keep_place();
        // another video was chosen than one of the playlist
        self.tube.line.take_if(|l| l.near(&clip.id, 0).is_none());
        let from = self.lib.watched.iter().find(|w| w.id == clip.id).map_or(0.0, resume_at);
        let old = self.tube.watch.take().and_then(|w| w.engine);
        let (engine, error) = match old.map_or_else(audio::Engine::new, Ok) {
            Ok(mut e) => {
                self.speed_of(&mut e, clip.live);
                e.set_volume(self.lib.volume);
                // a live stream's picture needs the sound to tell where the broadcast is
                e.hold(!clip.live);
                e.start(audio::Input::YouTube(clip.id.clone(), address), from);
                (Some(e), None)
            }
            Err(e) => (None, Some(format!("No audio output: {e}"))),
        };
        self.pause_music();
        self.tube.started += 1;
        let id = clip.id.clone();
        self.tube.watch = Some(Watch {
            hold: Hold { since: (!clip.live).then(Instant::now), done: None },
            clip,
            page: None,
            dislikes: String::new(),
            engine,
            picture: None,
            seen: Instant::now(),
            ended: false,
            error,
            open: false,
            up: false,
            talk: Talk::default(),
            kept: Instant::now(),
            began: None,
            subtitles: None,
        });
        if self.lib.settings.dislikes {
            let id = id.clone();
            self.spawn("dislikes", move || Msg::Dislikes(id.clone(), youtube::dislikes(&id)));
        }
        // without it there are no likes, comments or related videos, nor a place in your history: worth asking twice
        self.spawn("video-page", move || Msg::VideoPage(id.clone(), youtube::page(&id).or_else(|_| youtube::page(&id))));
    }

    /// Keep where the open video is, to go on from there next time.
    fn keep_place(&mut self) {
        let Some(w) = &mut self.tube.watch else { return };
        w.kept = Instant::now();
        if w.live() {
            return;
        }
        let (at, length) = (if w.ended { w.duration() } else { w.position() }, w.duration());
        if self.private || self.lib.settings.pause_history || w.engine.as_ref().is_none_or(|e| e.elapsed_audio() < 0.2) && !w.ended {
            return;
        }
        if let Some(c) = self.lib.watched.iter_mut().find(|c| c.id == w.clip.id && (c.stopped - at).abs() > 1.0) {
            c.stopped = at;
            // the sound's length is a little off the one lists show
            if c.length <= 0.0 {
                c.length = length;
            }
            self.lib.save();
        }
    }

    /// The sound of a video that's playing.
    pub(crate) fn sound(&self) -> Option<&audio::Engine> {
        self.tube.watch.as_ref().filter(|w| w.playing()).and_then(|w| w.engine.as_ref())
    }

    fn speed_of(&self, e: &mut audio::Engine, live: bool) {
        e.speed = if live { 1.0 } else { self.tube.speed };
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
        } else {
            self.keep_place();
            // so it's there when you go on with it on another device
            self.sync_due = self.sync_due.min(Instant::now() + Duration::from_secs(3));
        }
    }

    pub(crate) fn seek_video(&mut self, to: f64) {
        let Some(w) = self.tube.watch.as_mut().filter(|w| !w.live()) else { return };
        let to = to.clamp(0.0, (w.duration() - 0.5).max(0.0));
        w.ended = false;
        w.hold.done = None;
        if let Some(e) = &mut w.engine {
            e.seek(to);
        }
    }

    /// To what's happening now in a live stream.
    fn go_live(&mut self) {
        let Some(w) = &mut self.tube.watch else { return };
        (w.ended, w.began) = (false, None);
        if let Some(e) = &mut w.engine {
            e.restart(0.0);
            e.set_paused(false);
        }
        self.pause_music();
    }

    pub(crate) fn skip_video(&mut self, by: f64) {
        if let Some(w) = &self.tube.watch {
            self.seek_video(w.position() + by);
        }
    }

    /// The video `by` places along in the playlist.
    fn along(&self, by: isize) -> Option<Clip> {
        self.tube.line.as_ref()?.near(&self.tube.watch.as_ref()?.clip.id, by).cloned()
    }

    /// The next one of the playlist, or the first related video.
    pub(crate) fn next_video(&mut self) {
        let related = || self.tube.watch.as_ref().and_then(|w| w.page.as_ref()?.as_ref().ok()?.related.first().cloned());
        if let Some(next) = self.along(1).or_else(related) {
            self.go_on_with(next);
        }
    }

    /// Back to the start of the video, or to the one before it in the playlist.
    pub(crate) fn last_video(&mut self) {
        match self.along(-1).filter(|_| self.tube.watch.as_ref().is_some_and(|w| w.position() < 4.0)) {
            Some(last) => self.go_on_with(last),
            None => self.seek_video(0.0),
        }
    }

    fn go_on_with(&mut self, next: Clip) {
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
        self.keep_place();
        self.set_video_full(false);
        (self.tube.watch, self.tube.line) = (None, None);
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
        self.news_tick();
        self.names_tick();
        let Some(w) = &mut self.tube.watch else { return };
        let was_over = w.ended;
        if let Some(e) = &mut w.engine {
            e.set_volume(volume);
            w.error = e.take_error().or(w.error.take());
            w.ended = w.ended || (e.ended() && w.error.is_none() && !e.resume(false));
            if w.clip.length == 0.0 {
                w.clip.length = e.duration().unwrap_or(0.0);
            }
        }
        if w.began.is_none() && w.live() && w.engine.as_ref().is_some_and(|e| e.elapsed_audio() > 0.0) {
            w.began = Some((Instant::now(), w.position()));
        }
        if w.hold.since.is_some() && w.seen.elapsed() > Duration::from_secs(1) {
            w.let_go();
        }
        // its page is off the screen: the sound goes on alone
        if w.picture.is_some() && w.seen.elapsed() > Duration::from_secs(5) {
            w.picture = None;
        }
        let playing = w.playing();
        if !playing || w.picture.is_none() {
            self.tube.awake = None;
        } else if self.tube.awake.is_none() {
            self.tube.awake = Some(awake::Awake::hold());
        }
        if playing {
            // the picture asks for its own frames: this is for the times beside it
            self.ctx.request_repaint_after(Duration::from_millis(250));
        }
        if playing && w.kept.elapsed() > Duration::from_secs(15) || w.ended && !was_over {
            self.keep_place();
        }
        if self.tube.watch.as_ref().is_some_and(|w| w.ended)
            && !was_over
            && let Some(next) = self.along(1)
        {
            self.go_on_with(next);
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
            length: (!w.live()).then(|| w.duration()),
            volume: self.lib.volume as f64,
        };
        Some((now, if w.live() { 0.0 } else { w.position() }))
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

    pub(crate) fn act(&mut self, what: Do) {
        match what {
            Do::Toggle => self.toggle_video(),
            Do::Live => self.go_live(),
            Do::Seek(to) => self.seek_video(to),
            Do::Show(at) => {
                self.seek_video(at);
                if let Some(w) = &mut self.tube.watch {
                    w.up = true;
                }
            }
            Do::Full(on) => self.set_video_full(on),
            Do::Close => self.close_video(),
            Do::Open(clip) => self.open_clip(clip),
            Do::Web(url) => self.ctx.open_url(egui::OpenUrl::new_tab(url)),
            Do::Subtitles(lang) => {
                self.lib.video_subtitles = lang;
                self.lib.save();
            }
            Do::Quality(q) => {
                self.lib.video_quality = q;
                self.lib.save();
            }
            Do::Copy(id) => {
                self.ctx.copy_text(web(&id));
                self.toast("Link copied");
            }
            Do::Channel(id) => self.set_view(View::Channel(id)),
            Do::Subscribe(c) => self.subscribe(c),
            Do::Like(c) => {
                self.lib.disliked.retain(|id| *id != c.id);
                if !take_out(&mut self.lib.liked, &c.id) {
                    self.lib.liked.insert(0, c);
                }
                self.lib.save();
            }
            Do::Dislike(c) => {
                take_out(&mut self.lib.liked, &c.id);
                match self.lib.disliked.iter().position(|id| *id == c.id) {
                    Some(i) => drop(self.lib.disliked.remove(i)),
                    None => self.lib.disliked.insert(0, c.id),
                }
                self.lib.save();
            }
            Do::Later(c) => {
                if take_out(&mut self.lib.watch_later, &c.id) {
                    self.toast("Removed from Watch later");
                } else {
                    self.lib.watch_later.insert(0, c);
                    self.toast("Saved to Watch later");
                }
                self.lib.save();
            }
            Do::Save(c) => self.save_to_lists(c),
            Do::Go(view) => self.set_view(view),
            Do::PlayAll(view, mix) => self.play_through(&view, None, mix),
            Do::Along(by) => {
                if let Some(c) = self.along(by) {
                    self.go_on_with(c);
                }
            }
            Do::LeaveLine => self.tube.line = None,
            Do::NameList(id) => self.name_list(id),
            Do::DeleteList(id) => self.delete_list(&id),
            Do::Remove(id) => self.remove_here(&id),
            Do::Linked(id) => self.open_linked(id),
            Do::KeepLinked(id) => self.keep_linked(&id),
            Do::Import => self.open_import(Some(0)),
            Do::Hide(c) => self.hide_video(c, false),
            Do::HideChannel(c) => self.hide_video(c, true),
            Do::Warm(c) => self.warm_up([&track(&c)]),
            Do::Speed(v) => {
                self.tube.speed = v;
                if let Some(mut e) = self.tube.watch.as_mut().and_then(|w| w.engine.take()) {
                    let at = e.position();
                    self.speed_of(&mut e, false);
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
        if let Some(id) = youtube::playlist_id(&q) {
            self.tube.query.clear();
            return self.open_linked(id);
        }
        if !self.private && library::remember_search(&mut self.lib.video_searches, &q) {
            self.lib.save();
        }
        self.tube.filter = Filter::default();
        self.set_view(View::VideoSearch(q));
    }

    pub(crate) fn video_page_ready(&mut self, id: &str, r: Result<Page, String>) {
        self.busy.remove("video-page");
        let Some(w) = self.tube.watch.as_mut().filter(|w| w.clip.id == id) else { return };
        if let Ok(p) = &r {
            let c = &mut w.clip;
            if c.title.is_empty() {
                (c.title, c.channel, c.channel_id, c.avatar) = (p.title.clone(), p.channel.clone(), p.channel_id.clone(), p.avatar.clone());
            }
            // opened by a link: only its page and its sound say these
            if c.views.is_empty() {
                c.views = youtube::brief(&p.views);
            }
            c.stopped = self.lib.watched.iter().find(|old| old.id == c.id).map_or(0.0, |old| old.stopped);
            c.seen = unix_now();
            // a trace of having opened it: one left at once says nothing about what you like
            c.stopped = c.stopped.max(0.1);
            if !self.private && !self.lib.settings.pause_history {
                self.lib.watched.retain(|old| old.id != c.id);
                self.lib.watched.insert(0, c.clone());
                self.lib.watched.truncate(library::WATCHED);
                self.lib.save();
            }
        }
        w.page = Some(r.map(Arc::new));
    }

    pub(crate) fn dislikes_found(&mut self, id: &str, n: Option<String>) {
        self.busy.remove("dislikes");
        if let Some(w) = self.tube.watch.as_mut().filter(|w| w.clip.id == id) {
            w.dislikes = n.unwrap_or_default();
        }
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

    // ---------- a video's page ----------

    pub(crate) fn watch_page(&mut self, ui: &mut Ui) {
        let Some(w) = &mut self.tube.watch else { return self.set_view(View::Videos) };
        let (clip, page, up) = (w.clip.clone(), w.page.clone(), std::mem::take(&mut w.up));
        let mut act = None;
        let tall = ui.available_height();
        let mut area = egui::ScrollArea::vertical().id_salt(&clip.id).auto_shrink(false);
        if up {
            area = area.vertical_scroll_offset(0.0);
        }
        area.show(ui, |ui| {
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
                    if let Some(Ok(p)) = &page {
                        self.comments(ui, p.comments.as_deref(), &mut act);
                    }
                    ui.add_space(32.0);
                });
                ui.add_space(28.0);
                ui.vertical(|ui| {
                    ui.set_width(side);
                    ui.spacing_mut().item_spacing.y = 12.0;
                    self.line_panel(ui, &clip.id, &mut act);
                    match &page {
                        Some(Ok(p)) if !p.related.is_empty() => {
                            ui.label(RichText::new("Related").font(FontId::new(18.0, semibold())).color(TEXT));
                            for c in &p.related {
                                clip_row(ui, &mut self.art, &self.lib, c, 156.0, "", &mut act);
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
        let channel = Channel { id: id.clone(), name: channel.clone(), avatar: picture.clone(), ..Default::default() };
        let p = ui.painter().clone();
        face(&p, &mut self.art, id, &channel.name, picture, Rect::from_min_size(row.min + vec2(0.0, 2.0), Vec2::splat(40.0)));
        let x = row.left() + 52.0;
        let subscribers = page.map_or("", |p| &p.subscribers);
        let up = if subscribers.is_empty() { 12.0 } else { 3.0 };
        let w = row.width() * 0.3;
        text(&p, pos2(x, row.top() + up), &channel.name, 15.0, TEXT, w, semibold());
        text(&p, pos2(x, row.top() + 24.0), subscribers, 13.0, TEXT2, w, FontFamily::Proportional);
        let name = p.layout_no_wrap(channel.name.clone(), FontId::new(15.0, semibold()), TEXT).size().x;
        let under = p.layout_no_wrap(subscribers.to_owned(), FontId::proportional(13.0), TEXT2).size().x;
        let who = Rect::from_min_max(row.min, pos2(x + name.max(under).min(w), row.bottom()));
        if !id.is_empty() && ui.interact(who, ui.id().with("who"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            *act = Some(Do::Channel(id.clone()));
        }
        let rest = Rect::from_min_max(pos2(who.right() + 20.0, row.top()), row.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(rest).layout(egui::Layout::left_to_right(Align::Center)), |ui| {
            subscribe_button(ui, &self.lib, &channel, act)
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::right_to_left(Align::Center)), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if icon_btn(ui, icon::LINK, None, 36.0).on_hover_text("Copy link").clicked() {
                *act = Some(Do::Copy(clip.id.clone()));
            }
            let later = self.lib.watch_later.iter().any(|c| c.id == clip.id);
            let (ic, tip) = if later { (icon::CHECK, "Remove from Watch later") } else { (icon::CLOCK, "Save to Watch later") };
            if icon_btn(ui, ic, later.then_some(TEXT), 36.0).on_hover_text(tip).clicked() {
                *act = Some(Do::Later(clip.clone()));
            }
            if icon_btn(ui, icon::LIST_PLUS, None, 36.0).on_hover_text("Save to playlist").clicked() {
                *act = Some(Do::Save(clip.clone()));
            }
            let liked = self.lib.liked.iter().any(|c| c.id == clip.id);
            let disliked = self.lib.disliked.contains(&clip.id);
            let dislikes = self.tube.watch.as_ref().map_or("", |w| &w.dislikes);
            match thumbs(ui, page.map_or("", |p| &p.likes), dislikes, liked, disliked) {
                Some(true) => *act = Some(Do::Like(clip.clone())),
                Some(false) => *act = Some(Do::Dislike(clip.clone())),
                None => {}
            }
        });
        ui.add_space(16.0);
        let Some(page) = page else { return };
        let open = self.tube.watch.as_ref().is_some_and(|w| w.open);
        let mut toggle = false;
        egui::Frame::new().fill(white(12)).corner_radius(12).inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(dotted(&[&page.views, &page.date])).font(FontId::new(13.5, semibold())).color(TEXT));
            if page.description.trim().is_empty() {
                return;
            }
            ui.add_space(8.0);
            let more = linked(ui, &page.description, &page.links, if open { usize::MAX } else { 3 }, TEXT2, act);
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

    // ---------- the player ----------

    /// The picture and its controls, which show while the pointer moves or nothing plays.
    fn player(&mut self, ui: &mut Ui, area: Rect, full: bool) {
        let Some(mut w) = self.tube.watch.take() else { return };
        let mut act = None;
        let radius = if full { 0 } else { 12 };
        let resp = ui.interact(area, egui::Id::new("video"), Sense::click());
        ui.painter().rect_filled(area, radius, Color32::BLACK);
        let picture = w.error.is_none() && self.paint_video(ui, &mut w, area, radius);
        if !picture && let Some(a) = self.art.get_hi(&frame(&w.clip)) {
            draw_art(ui.painter(), a, area, radius);
            ui.painter().rect_filled(area, radius, black(90));
        }
        let (playing, loading) = (w.playing(), w.loading() || w.picture.as_ref().is_some_and(|v| v.loading()));
        let p = ui.painter().clone();
        let c = area.center();
        if let Some(why) = &w.error {
            p.rect_filled(area, radius, black(150));
            p.text(c - vec2(0.0, 12.0), egui::Align2::CENTER_CENTER, "This video can't be played here", FontId::new(17.0, semibold()), TEXT);
            let mut job = egui::text::LayoutJob::simple(why.clone(), FontId::proportional(13.0), TEXT2, area.width() - 80.0);
            (job.halign, job.wrap.max_rows) = (egui::Align::Center, 2);
            p.galley(pos2(c.x, c.y + 8.0), p.layout_job(job), TEXT2);
        } else if loading && playing {
            let t = ui.input(|i| i.time) as f32;
            let arc = (0..24).map(|i| c + Vec2::angled(t * 5.0 + i as f32 * 0.19) * 12.0).collect();
            p.circle_filled(c, 26.0, black(150));
            p.add(egui::Shape::line(arc, Stroke::new(2.5, TEXT)));
            ui.ctx().request_repaint();
        } else if !playing {
            let ic = if w.ended { icon::ARROW_CLOCKWISE } else { fill::PLAY };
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
                let (at, length, live) = (w.position().min(w.duration()), w.duration(), w.live());
                if live {
                    ui.add_space(20.0);
                } else if let Some(to) = seek_bar(ui, ui.available_width(), at, length, w.chapters()) {
                    act = Some(Do::Seek(to));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let play_tip = with_key(if playing { "Pause" } else { "Play" }, &self.lib.settings.shortcuts.label(Action::PlayPause));
                    if icon_btn(ui, if playing { icon::PAUSE } else { icon::PLAY }, Some(TEXT), 36.0).on_hover_text(play_tip).clicked() {
                        act = Some(Do::Toggle);
                    }
                    for (ic, tip, by) in [(icon::REWIND, "Back 10 seconds", -10.0), (icon::FAST_FORWARD, "Forward 10 seconds", 10.0)] {
                        if !live && icon_btn(ui, ic, None, 36.0).on_hover_text(tip).clicked() {
                            act = Some(Do::Seek(at + by));
                        }
                    }
                    if self.tube.line.is_some() {
                        for (ic, tip, by) in [(icon::SKIP_BACK, "The one before", -1), (icon::SKIP_FORWARD, "Next video", 1)] {
                            let there = self.tube.line.as_ref().is_some_and(|l| l.near(&w.clip.id, by).is_some());
                            if ui.add_enabled_ui(there, |ui| icon_btn(ui, ic, None, 36.0).on_hover_text(tip).clicked()).inner {
                                act = Some(Do::Along(by));
                            }
                        }
                    }
                    ui.add_space(8.0);
                    if live {
                        if live_label(ui, w.behind(), 13.0, TEXT) {
                            act = Some(Do::Live);
                        }
                    } else {
                        ui.label(RichText::new(format!("{}  /  {}", fmt_time(at), fmt_time(length))).size(13.0).color(TEXT));
                    }
                    let aside = chapter_at(w.chapters(), at).map(|c| &c.title).or(full.then_some(&w.clip.title));
                    if let Some(words) = aside {
                        ui.add_space(12.0);
                        // the buttons on the right need their room
                        let room = (ui.available_width() - 330.0).max(0.0);
                        let at = pos2(ui.cursor().left(), ui.max_rect().center().y - 9.0);
                        text(ui.painter(), at, words, 13.5, TEXT2, room, FontFamily::Proportional);
                    }
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let (ic, tip) = if full { (icon::ARROWS_IN, "Exit full screen  Esc") } else { (icon::ARROWS_OUT, "Full screen  F11") };
                        if icon_btn(ui, ic, None, 36.0).on_hover_text(tip).clicked() {
                            act = Some(Do::Full(!full));
                        }
                        if !live {
                            let speed = self.tube.speed;
                            let gauge = icon_btn(ui, icon::GAUGE, (speed != 1.0).then_some(self.aura.accent), 36.0).on_hover_text(format!("Speed  {speed}×"));
                            egui::Popup::menu(&gauge).show(|ui| {
                                for v in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
                                    if ui.button(if v == speed { format!("{v}×  {}", icon::CHECK) } else { format!("{v}×") }).clicked() {
                                        act = Some(Do::Speed(v));
                                    }
                                }
                            });
                        }
                        self.picture_menus(ui, &w, &mut act);
                        ui.add_space(4.0);
                        self.volume(ui);
                    });
                });
            });
        }
        if w.error.is_none() && !self.lib.video_subtitles.is_empty() {
            self.subtitles(ui, &mut w, area, shown * strip.height());
        }
        self.tube.watch = Some(w);
        if let Some(what) = act {
            self.act(what);
        }
    }

    /// The quality and the subtitles, once it's known what the video has.
    fn picture_menus(&self, ui: &mut Ui, w: &Watch, act: &mut Option<Do>) {
        let Some(v) = &w.picture else { return };
        let ticked = |on: bool, name: &str| if on { format!("{name}  {}", icon::CHECK) } else { name.to_owned() };
        let (chosen, qualities) = (self.lib.video_quality, v.qualities());
        if !qualities.is_empty() {
            // this video may have less than what you chose on another
            let on = if chosen == 0 { 0 } else { qualities.iter().copied().find(|q| *q <= chosen).unwrap_or(0) };
            let now = v.quality().map_or("Auto".into(), |q| format!("{q}p"));
            let button = icon_btn(ui, icon::GEAR_SIX, None, 36.0).on_hover_text(format!("Quality  {now}"));
            egui::Popup::menu(&button).show(|ui| {
                for q in std::iter::once(0).chain(qualities.iter().copied()) {
                    let name = if q == 0 { "Auto".into() } else { format!("{q}p") };
                    if ui.button(ticked(q == on, &name)).clicked() {
                        *act = Some(Do::Quality(q));
                    }
                }
            });
        }
        if !v.captions().is_empty() {
            let on = self.captions_of(w);
            let button = icon_btn(ui, icon::CLOSED_CAPTIONING, on.map(|_| self.aura.accent), 36.0).on_hover_text("Subtitles");
            egui::Popup::menu(&button).show(|ui| {
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    if ui.button(ticked(on.is_none(), "Off")).clicked() {
                        *act = Some(Do::Subtitles(String::new()));
                    }
                    for c in v.captions() {
                        if ui.button(ticked(on == Some(c), &c.name)).clicked() {
                            *act = Some(Do::Subtitles(c.key()));
                        }
                    }
                });
            });
        }
    }

    fn captions_of<'a>(&self, w: &'a Watch) -> Option<&'a Caption> {
        let lang = &self.lib.video_subtitles;
        w.picture.as_ref().filter(|_| !lang.is_empty()).and_then(|v| subtitles::pick(v.captions(), lang))
    }

    /// The words of this moment at the foot of the picture, `up` over the controls.
    fn subtitles(&mut self, ui: &Ui, w: &mut Watch, area: Rect, up: f32) {
        let Some((key, url)) = self.captions_of(w).map(|c| (c.key(), c.url.clone())) else { return };
        if w.subtitles.as_ref().is_none_or(|(k, _)| *k != key) {
            w.subtitles = Some((key.clone(), vec![]));
            let id = w.clip.id.clone();
            self.spawn("subtitles", move || Msg::Subtitles(id, key, subtitles::load(&url)));
        }
        let cues = w.subtitles.as_ref().map(|(_, c)| subtitles::at(c, w.position())).unwrap_or_default();
        let font = FontId::new((area.height() * 0.042).clamp(14.0, 36.0), semibold());
        let mut foot = area.bottom() - (area.height() * 0.05).max(12.0) - up;
        for line in cues.iter().rev().flat_map(|c| c.text.lines().rev()) {
            let wide = area.width() * 0.8;
            let words = if rtl::has(line) { rtl::arranged(ui.painter(), line, &font, wide, 3) } else { line.to_owned() };
            let mut job = egui::text::LayoutJob::single_section(words, egui::TextFormat::simple(font.clone(), TEXT));
            (job.wrap.max_width, job.halign) = (wide, Align::Center);
            let g = ui.painter().layout_job(job);
            let r = Rect::from_center_size(pos2(area.center().x, foot - g.size().y / 2.0), g.size() + vec2(16.0, 4.0));
            ui.painter().rect_filled(r, 4, black(185));
            ui.painter().galley(pos2(area.center().x, r.top() + 2.0), g, TEXT);
            foot = r.top() + 2.0;
        }
    }

    pub(crate) fn subtitles_ready(&mut self, id: &str, key: &str, cues: Option<Vec<Cue>>) {
        self.busy.remove("subtitles");
        let Some(w) = self.tube.watch.as_mut().filter(|w| w.clip.id == id) else { return };
        match (w.subtitles.as_mut().filter(|s| s.0 == key), cues) {
            (Some(s), Some(cues)) => s.1 = cues,
            (Some(_), None) => self.toast("Couldn't load the subtitles"),
            _ => {}
        }
    }

    /// Draw the picture as large as fits. False when there's none yet.
    fn paint_video(&mut self, ui: &Ui, w: &mut Watch, area: Rect, radius: u8) -> bool {
        // drawn once a second: the window is on another workspace, where some desktops slow it down
        let unseen = w.seen.elapsed() > Duration::from_millis(900);
        w.seen = Instant::now();
        // scrolled past: the frame it's on stays, and it catches up when it's back
        if !ui.is_rect_visible(area) {
            w.let_go();
            return true;
        }
        let at = w.engine.as_ref().map_or(0.0, |e| e.clock());
        // a live one begins where its sound is
        if w.picture.is_none() && w.live() && !w.engine.as_ref().is_some_and(|e| e.elapsed_audio() > 0.2 || e.paused()) {
            return false;
        }
        let height = match area.height() * ui.ctx().pixels_per_point() {
            // the small one in the corner stays small
            h if self.lib.video_quality > 0 && h > 300.0 => self.lib.video_quality,
            h if h <= 540.0 => 480,
            h if h <= 800.0 => 720,
            _ => 1080,
        };
        // without an end, a picture that stops has always broken off
        let length = if w.live() { f64::INFINITY } else { w.duration() };
        let v = w.picture.get_or_insert_with(|| video::Video::new(&w.clip.id, height, at));
        if v.gave_up() {
            self.toast("Couldn't load the picture");
        }
        if !unseen {
            v.show(ui.ctx(), at, length, height);
            let waits = !length.is_infinite() && w.engine.as_ref().is_some_and(|e| !e.paused() && !e.live()) && !w.ended;
            w.hold.since.take_if(|_| !waits);
            let held = waits && w.hold.holds(v.lost(at), v.ready(at), Instant::now());
            if let Some(e) = &w.engine {
                e.hold(held);
            }
        }
        if w.engine.as_ref().is_some_and(|e| e.active() && !e.paused()) && !w.ended {
            // a little early, to be there when the frame is
            let wait = v.wait(at) / self.tube.speed - 0.006;
            ui.ctx().request_repaint_after(Duration::from_secs_f64(wait.clamp(0.0, 0.25)));
        }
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
        let (live, behind) = (w.live(), w.behind());
        let mut act = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(left), |ui| {
            let r = Rect::from_center_size(pos2(left.left() + 44.0, left.center().y), vec2(88.0, 50.0));
            let resp = ui.interact(left, egui::Id::new("dock-video"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            art_img(ui.painter(), &mut self.art, &frame(&clip), r, 8);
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
                ui.add_space((ui.available_width() - if live { 44.0 } else { 132.0 }) / 2.0);
                if !live && icon_btn(ui, icon::REWIND, None, 32.0).on_hover_text("Back 10 seconds").clicked() {
                    act = Some(Do::Seek(at - 10.0));
                }
                if play_btn(ui, playing, loading).clicked() {
                    act = Some(Do::Toggle);
                }
                if !live && icon_btn(ui, icon::FAST_FORWARD, None, 32.0).on_hover_text("Forward 10 seconds").clicked() {
                    act = Some(Do::Seek(at + 10.0));
                }
            });
            if live {
                if ui.vertical_centered(|ui| live_label(ui, behind, 12.0, MUTED)).inner {
                    act = Some(Do::Live);
                }
                return;
            }
            ui.horizontal(|ui| {
                let time = |s| egui::Label::new(RichText::new(fmt_time(s)).size(12.0).color(MUTED));
                ui.add_sized([40.0, 16.0], time(at));
                if let Some(to) = seek_bar(ui, ui.available_width() - 48.0, at, length, &[]) {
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

/// A description or a comment with links that work; a time in it jumps there. True when it's cut short.
pub(crate) fn linked(ui: &mut Ui, s: &str, links: &[(Range<usize>, Link)], rows: usize, color: Color32, act: &mut Option<Do>) -> bool {
    let font = FontId::proportional(14.0);
    let chars: Vec<char> = library::plain_text(s).chars().collect();
    let piece = |a: usize, b: usize| chars[a.min(chars.len())..b.min(chars.len())].iter().collect::<String>();
    // the text as it's drawn, with the link each piece belongs to
    let mut pieces: Vec<(String, Option<usize>)> = vec![];
    let mut cut = false;
    if rtl::has(s) {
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
                    let link = words.get(i).and_then(|w| links.iter().position(|(r, _)| r.contains(&w.1)));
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
        for (n, (r, _)) in links.iter().enumerate().filter(|(_, (r, _))| r.start < r.end) {
            if r.start >= at {
                pieces.push((piece(at, r.start), None));
                pieces.push((piece(r.start, r.end), Some(n)));
                at = r.end;
            }
        }
        pieces.push((piece(at, chars.len()), None));
    }
    let mut job = egui::text::LayoutJob::default();
    let mut drawn: Vec<(Range<usize>, &Link)> = vec![];
    let mut at = 0;
    for (s, link) in &pieces {
        job.append(s, 0.0, egui::TextFormat::simple(font.clone(), if link.is_some() { LINK_BLUE } else { color }));
        let end = at + s.chars().count();
        drawn.extend(link.map(|n| (at..end, &links[n].1)));
        at = end;
    }
    job.wrap = egui::text::TextWrapping { max_width: ui.available_width(), max_rows: rows, ..Default::default() };
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(g.size(), Sense::click());
    ui.painter().galley(r.min, g.clone(), color);
    let under = resp.hover_pos().and_then(|p| {
        let on = g.cursor_from_pos(p - r.min).index;
        drawn.iter().find(|(r, _)| r.contains(&usize::from(on)))
    });
    if let Some((_, link)) = under {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            *act = Some(match link {
                Link::Time(s) => Do::Show(*s),
                Link::Video(id) => Do::Open(Clip { id: id.clone(), ..Default::default() }),
                Link::Channel(id) => Do::Channel(id.clone()),
                Link::Web(url) => Do::Web(url.clone()),
            });
        }
    }
    g.elided || cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sound_waits_for_the_picture_but_not_forever() {
        let now = Instant::now();
        let after = |s| now + Duration::from_secs(s);
        let mut h = Hold::default();
        assert!(!h.holds(false, true, now), "all is well");
        assert!(h.holds(true, false, now) && h.holds(false, false, after(3)), "until there's something to show");
        assert!(!h.holds(false, true, after(4)));
        assert!(!h.holds(true, false, after(10)), "not over and over");
        assert!(h.holds(true, false, after(30)));
        assert!(!h.holds(true, false, after(41)), "the picture doesn't come");
        h.done = None;
        assert!(h.holds(true, false, after(42)), "a jump may wait again");
    }

    #[test]
    fn every_page_is_on_one_side_and_settings_on_both() {
        let clip = Box::new(Clip::default());
        assert!(View::Watch(clip).side() == Some(Side::YouTube) && View::Watched.side() == Some(Side::YouTube));
        assert!(View::Home.side() == Some(Side::Music) && View::NowPlaying.side() == Some(Side::Music) && View::YouTube.side() == Some(Side::Music));
        assert!(View::Settings.side().is_none());
    }

    #[test]
    fn a_video_goes_on_where_it_stopped_unless_it_was_nearly_over() {
        let at = |stopped| resume_at(&Clip { length: 600.0, stopped, ..Default::default() });
        assert_eq!((at(300.0), at(3.0), at(590.0), at(600.0)), (300.0, 0.0, 0.0, 0.0));
    }
}
