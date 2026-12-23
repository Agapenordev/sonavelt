//! The YouTube side's lists of videos: the cards they're made of, Home, search, your channels and what you kept.

use super::*;
use channels::News;
use empty::Ghost;
use std::hash::Hash;
use tube::{Do, List};
use youtube::{Channel, ChannelPage, Clip, Filter, Found};

/// A channel's picture among what a search found
const FACE: f32 = 104.0;

#[derive(Default)]
pub(crate) struct Held {
    pub(crate) found: Found,
    pub(crate) loading: bool,
    /// Why there's nothing to show
    problem: Option<String>,
}

/// The lists as they came from YouTube, and what the channels you subscribed to put out.
pub(crate) struct Shelf {
    pub(crate) lists: HashMap<List, Held>,
    /// What the home page shows
    pub(crate) home: List,
    /// Videos the feed already went on from
    from: HashSet<String>,
    /// When the feed was made. None once there's more to make it from: it's made again when you next come to it.
    pub(crate) fed: Option<Instant>,
    pages: HashMap<String, Result<Arc<ChannelPage>, String>>,
    /// The order a channel's videos are in, by its place among `ChannelPage::orders`
    order: HashMap<String, usize>,
    pub(crate) news: News,
    /// Your channels' newest videos, as the Subscriptions page shows them
    pub(crate) new: Vec<Clip>,
    /// When to ask your channels again
    pub(crate) ask_at: Instant,
    /// Channels whose name and picture were asked for
    named: HashSet<String>,
    /// Videos whose names were asked for, and when to ask for more
    pub(crate) asked: HashSet<String>,
    pub(crate) names_at: Instant,
    /// Playlists opened by their link
    pub(crate) linked: HashMap<String, Result<library::VideoList, String>>,
}

impl Default for Shelf {
    fn default() -> Self {
        Self {
            lists: HashMap::new(),
            home: List::Feed,
            from: HashSet::new(),
            fed: None,
            pages: HashMap::new(),
            order: HashMap::new(),
            news: News::load(),
            new: vec![],
            ask_at: Instant::now(),
            named: HashSet::new(),
            asked: HashSet::new(),
            names_at: Instant::now(),
            linked: HashMap::new(),
        }
    }
}

/// A video as a track, for what only knows tracks: artwork, sound addresses and the desktop.
pub(crate) fn track(c: &Clip) -> Track {
    Track { title: c.title.clone(), artist: c.channel.clone(), source: Source::YouTube(c.id.clone()), duration: Some(c.length), art: None, album: None }
}

/// A video's still, as a track the artwork cache can load: whole, where a song's cover loses its bars.
pub(crate) fn frame(c: &Clip) -> Track {
    Track { source: Source::YouTube(format!("video:{}", c.id)), ..track(c) }
}

/// A picture that isn't a video's, as a track the artwork cache can load.
pub(crate) fn picture(id: &str, url: &Option<String>) -> Option<Track> {
    let art = Some(url.clone()?);
    Some(Track { title: String::new(), artist: String::new(), source: Source::YouTube(format!("channel:{id}")), duration: None, art, album: None })
}

/// A channel's round picture, or its first letter until there is one.
pub(crate) fn face(p: &egui::Painter, art: &mut ArtCache, id: &str, name: &str, url: &Option<String>, r: Rect) {
    if let Some(who) = picture(id, url)
        && let Some(a) = art.get(&who)
    {
        return draw_art(p, a, r, (r.width() / 2.0) as u8);
    }
    p.circle_filled(r.center(), r.width() / 2.0, white(26));
    let letter = name.trim_start_matches('@').chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    p.text(r.center(), egui::Align2::CENTER_CENTER, letter, FontId::new(r.width() * 0.45, semibold()), TEXT2);
}

pub(crate) fn web(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

pub(crate) fn dotted(parts: &[&str]) -> String {
    parts.iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join("  ·  ")
}

/// Text on at most `rows` lines; how tall it came out.
pub(crate) fn block(p: &egui::Painter, pos: egui::Pos2, s: &str, font: FontId, color: Color32, w: f32, rows: usize) -> f32 {
    let s = if rtl::has(s) { rtl::arranged(p, s, &font, w, rows) } else { s.to_owned() };
    let mut job = egui::text::LayoutJob::single_section(s, egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping { max_width: w, max_rows: rows, ..Default::default() };
    let g = p.layout_job(job);
    let h = g.size().y;
    p.galley(pos, g, color);
    h
}

/// A video's still with its length in the corner, and how far you got.
fn still(p: &egui::Painter, art: &mut ArtCache, lib: &Library, c: &Clip, r: Rect, radius: u8) {
    art_img(p, art, &frame(c), r, radius);
    // the history's own page draws while its list is out of the library
    let seen = lib.watched.iter().find(|w| w.id == c.id).or(Some(c)).filter(|w| w.length > 0.0).map(|w| (w.stopped / w.length).clamp(0.0, 1.0) as f32);
    let mut corner = r.max - vec2(6.0, 6.0);
    if let Some(done) = seen.filter(|d| *d > 0.005) {
        let line = Rect::from_min_max(pos2(r.left() + 8.0, r.bottom() - 9.0), pos2(r.right() - 8.0, r.bottom() - 6.0));
        p.rect_filled(line.expand2(vec2(0.0, 1.0)), 2, black(120));
        p.rect_filled(line, 2, white(110));
        p.rect_filled(Rect::from_min_size(line.min, vec2(line.width() * done, line.height())), 2, VIDEO_RED);
        corner.y -= 9.0;
    }
    if c.length > 0.0 {
        let g = p.layout_no_wrap(fmt_time(c.length), FontId::new(12.0, semibold()), TEXT);
        let tag = Rect::from_min_max(corner - g.size() - vec2(12.0, 5.0), corner);
        p.rect_filled(tag, 5, black(200));
        p.galley(tag.center() - g.size() / 2.0, g, TEXT);
    }
}

/// What can be done with a video besides watching it. `from` is the list whose page it's on, to take it out of.
fn clip_menu(ui: &mut Ui, lib: &Library, c: &Clip, from: &str, act: &mut Option<Do>) {
    let mut item = |ui: &mut Ui, ic: &str, label: &str, what: Do| {
        if ui.button(format!("{ic}  {label}")).clicked() {
            *act = Some(what);
        }
    };
    if !from.is_empty() {
        item(ui, icon::TRASH, &format!("Remove from {from}"), Do::Remove(c.id.clone()));
        ui.separator();
    }
    let later = lib.watch_later.iter().any(|w| w.id == c.id);
    item(ui, icon::CLOCK, if later { "Remove from Watch later" } else { "Save to Watch later" }, Do::Later(c.clone()));
    item(ui, icon::LIST_PLUS, "Save to playlist", Do::Save(c.clone()));
    if !c.channel_id.is_empty() {
        item(ui, icon::USER, "Go to channel", Do::Channel(c.channel_id.clone()));
    }
    item(ui, icon::LINK, "Copy link", Do::Copy(c.id.clone()));
    item(ui, icon::ARROW_SQUARE_OUT, "Open on YouTube", Do::Web(web(&c.id)));
    ui.separator();
    item(ui, icon::EYE_SLASH, "Not interested", Do::Hide(c.clone()));
    if !c.channel_id.is_empty() {
        item(ui, icon::PROHIBIT, "Don't recommend this channel", Do::HideChannel(c.clone()));
    }
}

/// The button and the right click that open a video's menu. `h` is how much the pointer is on the video.
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_button(ui: &Ui, lib: &Library, c: &Clip, at: egui::Pos2, on: &egui::Response, h: f32, from: &str, act: &mut Option<Do>) {
    on.context_menu(|ui| clip_menu(ui, lib, c, from, act));
    let r = Rect::from_center_size(at, Vec2::splat(32.0));
    let resp = ui.interact(r, on.id.with("menu"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let own = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus() || open, 0.15);
    ui.painter().circle_filled(at, 16.0, white((26.0 * own) as u8));
    ui.painter().text(at, egui::Align2::CENTER_CENTER, icon::DOTS_THREE_VERTICAL, FontId::proportional(20.0), TEXT.gamma_multiply(h.max(own)));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "More"));
    egui::Popup::menu(&resp).show(|ui| clip_menu(ui, lib, c, from, act));
}

/// A video in a grid: its still, title, channel, views and age.
fn clip_card(ui: &Ui, art: &mut ArtCache, lib: &Library, c: &Clip, r: Rect, act: &mut Option<Do>) -> egui::Response {
    let resp = ui.interact(r, ui.id().with(&c.id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let inside = ui.rect_contains_pointer(r);
    let h = ui.ctx().animate_bool_with_time(resp.id, inside || resp.has_focus(), 0.15);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &c.title));
    let p = ui.painter();
    let pic = Rect::from_min_size(r.min, vec2(r.width(), r.width() * 9.0 / 16.0));
    still(p, art, lib, c, pic, 12);
    p.rect_filled(pic, 12, white((16.0 * h) as u8));
    let top = pic.left_bottom() + vec2(0.0, 12.0);
    let mut left = 0.0;
    if c.avatar.is_some() {
        let who = Rect::from_min_size(top, Vec2::splat(32.0));
        face(p, art, &c.channel_id, &c.channel, &c.avatar, who);
        left = 44.0;
        if !c.channel_id.is_empty() && ui.interact(who, resp.id.with("face"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            *act = Some(Do::Channel(c.channel_id.clone()));
        }
    }
    let w = r.width() - left - 32.0;
    let y = top.y + block(p, top + vec2(left, -1.0), &c.title, FontId::new(14.5, semibold()), TEXT, w, 2) + 4.0;
    if !c.channel.is_empty() {
        let line = Rect::from_min_size(pos2(top.x + left, y), vec2(w, 18.0));
        let name = p.layout_no_wrap(c.channel.clone(), FontId::proportional(13.0), TEXT2).size().x.min(w);
        let who = ui.interact(Rect::from_min_size(line.min, vec2(name, 18.0)), resp.id.with("channel"), Sense::click());
        let color = if who.hovered() { TEXT } else { TEXT2 };
        text(p, line.min, &c.channel, 13.0, color, w, FontFamily::Proportional);
        if !c.channel_id.is_empty() && who.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            *act = Some(Do::Channel(c.channel_id.clone()));
        }
    }
    text(p, pos2(top.x + left, y + 18.0), &dotted(&[&c.views, &c.aged(unix_now())]), 13.0, MUTED, w, FontFamily::Proportional);
    menu_button(ui, lib, c, pos2(r.right() - 12.0, top.y + 9.0), &resp, h, "", act);
    resp
}

/// A video in a narrow column: its still with the words beside it.
pub(crate) fn clip_row(ui: &mut Ui, art: &mut ArtCache, lib: &Library, c: &Clip, w: f32, from: &str, act: &mut Option<Do>) {
    let pic = vec2(w, w * 9.0 / 16.0);
    let big = w > 200.0;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), pic.y), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(r) {
        return;
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &c.title));
    let h = ui.ctx().animate_bool_with_time(resp.id, ui.rect_contains_pointer(r) || resp.has_focus(), 0.15);
    let p = ui.painter();
    p.rect_filled(r.expand(4.0), 10, white((13.0 * h) as u8));
    let pic = Rect::from_min_size(r.min, pic);
    still(p, art, lib, c, pic, 8);
    let at = pic.right_top() + vec2(if big { 16.0 } else { 12.0 }, 0.0);
    let w = r.right() - at.x - 28.0;
    let (title, small) = if big { (17.0, 13.5) } else { (13.5, 12.5) };
    let y = at.y + block(p, at, &c.title, FontId::new(title, semibold()), TEXT, w, 2) + 4.0;
    text(p, pos2(at.x, y), &c.channel, small, TEXT2, w, FontFamily::Proportional);
    text(p, pos2(at.x, y + small + 4.5), &dotted(&[&c.views, &c.aged(unix_now())]), small, MUTED, w, FontFamily::Proportional);
    menu_button(ui, lib, c, pos2(r.right() - 14.0, r.top() + 12.0), &resp, h, from, act);
    if resp.clicked() {
        *act = Some(Do::Open(c.clone()));
    }
}

/// A choice above a list; the chosen one is lit.
pub(crate) fn topic_chip(ui: &mut Ui, label: &str, on: bool) -> bool {
    let g = ui.painter().layout_no_wrap(label.into(), FontId::new(13.5, semibold()), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(vec2(g.size().x + 26.0, 34.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let t = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.15);
    ui.painter().rect_filled(r, 9, lerp(white((22.0 + 16.0 * h) as u8), TEXT, t));
    ui.painter().galley(r.center() - g.size() / 2.0, g, lerp(TEXT, INK, t));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// One line of text around `at.x`.
fn centered(p: &egui::Painter, at: egui::Pos2, s: &str, font: FontId, color: Color32, w: f32) {
    let s = if rtl::has(s) { rtl::arranged(p, s, &font, w, 1) } else { s.to_owned() };
    let mut job = egui::text::LayoutJob::single_section(s, egui::TextFormat::simple(font, color));
    job.wrap = egui::text::TextWrapping::truncate_at_width(w);
    let g = p.layout_job(job);
    p.galley(pos2(at.x - g.size().x / 2.0, at.y), g, color);
}

/// Cards side by side on a line of its own that moves, with a button at each end there's more behind, `mid` down from the
/// top. Only those in sight are drawn.
pub(crate) fn strip(ui: &mut Ui, salt: impl Hash + std::fmt::Debug, n: usize, card: Vec2, mid: f32, mut draw: impl FnMut(&mut Ui, usize, Rect)) {
    let id = ui.id().with(salt);
    let step = card.x + 16.0;
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, card.y), Sense::hover());
    let most = (n as f32 * step - 16.0 - band.width()).max(0.0);
    let mut to = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    if ui.rect_contains_pointer(band) {
        // sideways only: the wheel goes on moving the page
        to -= ui.input(|i| i.smooth_scroll_delta().x);
    }
    let at = ui.ctx().animate_value_with_time(id.with("at"), to.clamp(0.0, most), 0.2);
    let mut line = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(band));
    line.shrink_clip_rect(band.expand2(vec2(6.0, 8.0)));
    let first = (at / step) as usize;
    for i in first..n.min(first + (band.width() / step) as usize + 2) {
        draw(&mut line, i, Rect::from_min_size(band.min + vec2(i as f32 * step - at, 0.0), card));
    }
    for (dir, ic, x, name, there) in
        [(-1.0, icon::CARET_LEFT, band.left() + 20.0, "Earlier", at > 1.0), (1.0, icon::CARET_RIGHT, band.right() - 20.0, "More", at < most - 1.0)]
    {
        if there {
            let r = Rect::from_center_size(pos2(x, band.top() + mid), Vec2::splat(40.0));
            line.painter().circle(r.center(), 20.0, MENU, Stroke::new(1.0, HAIR));
            let button = icon_btn(&mut line.new_child(egui::UiBuilder::new().id_salt(name).max_rect(r)), ic, Some(TEXT), 40.0);
            if button.on_hover_text(name).clicked() {
                to += dir * ((band.width() / step).floor() - 1.0).max(1.0) * step;
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(id, to.clamp(0.0, most)));
}

/// Subscribe, or that you are.
pub(crate) fn subscribe_button(ui: &mut Ui, lib: &Library, c: &Channel, act: &mut Option<Do>) {
    let on = lib.channels.iter().any(|s| s.id == c.id);
    let (label, fill, color) = if on { (format!("{}  Subscribed", icon::CHECK), white(30), TEXT) } else { ("Subscribe".to_owned(), TEXT, INK) };
    if !c.id.is_empty() && pill(ui, &label, fill, color).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        *act = Some(Do::Subscribe(c.clone()));
    }
}

/// Videos in a grid that scrolls together with what `head` puts above it. True once its end is near.
#[allow(clippy::too_many_arguments)]
fn grid(
    ui: &mut Ui,
    art: &mut ArtCache,
    lib: &Library,
    salt: impl Hash + std::fmt::Debug,
    clips: &[Clip],
    (waiting, more): (bool, bool),
    act: &mut Option<Do>,
    head: impl FnOnce(&mut Ui, &mut ArtCache, &mut Option<Do>),
) -> bool {
    let out = egui::ScrollArea::vertical().id_salt(salt).auto_shrink(false).show(ui, |ui| {
        head(ui, art, act);
        let gap = 16.0;
        let (cols, w) = card_columns(ui.available_width() - 12.0, 300.0, gap);
        let size = vec2(w, w * 9.0 / 16.0 + 92.0);
        ui.spacing_mut().item_spacing.y = 24.0;
        if clips.is_empty() && waiting {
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
        for row in clips.chunks(cols) {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, size.y), Sense::hover());
            if !ui.is_rect_visible(r) {
                // the next screen's pictures are ready when you get there
                if (0.0..ui.clip_rect().height()).contains(&(r.top() - ui.clip_rect().bottom())) {
                    for c in row {
                        art.soon(&frame(c));
                        picture(&c.channel_id, &c.avatar).inspect(|who| art.soon(who));
                    }
                }
                continue;
            }
            for (i, c) in row.iter().enumerate() {
                let resp = clip_card(ui, art, lib, c, Rect::from_min_size(r.min + vec2(i as f32 * (w + gap), 0.0), size), act);
                // resting on it, not passing under the pointer while the page scrolls
                if resp.hovered() && act.is_none() && ui.input(|i| i.pointer.time_since_last_movement().min(i.time_since_last_scroll())) > 0.3 {
                    *act = Some(Do::Warm(c.clone()));
                }
                if resp.clicked() {
                    *act = Some(Do::Open(c.clone()));
                }
            }
        }
        if more && !clips.is_empty() {
            ui.vertical_centered(|ui| ui.spinner());
        }
        ui.add_space(24.0);
    });
    // the next ones, a screen before the end is reached
    more && out.state.offset.y + out.inner_rect.height() * 2.0 > out.content_size.y
}

pub(crate) fn title(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).font(FontId::new(24.0, semibold())).color(TEXT));
}

/// Whether a watched video says what you like: not a Short, which you're shown and don't choose, nor one you left at once.
/// One without a length may be a Short: it doesn't count until that's known.
fn telling(c: &Clip) -> bool {
    let left = c.stopped > 0.0 && c.stopped < 30.0 && c.stopped < c.length * 0.1;
    c.length > 0.0 && !c.is_short() && !left
}

/// How much of each channel you watch, up to 1; one you subscribed to starts higher.
fn closeness(lib: &Library) -> HashMap<String, f64> {
    let mut close: HashMap<String, f64> = HashMap::new();
    let watched = lib.watched.iter().filter(|c| telling(c)).take(300).chain(&lib.liked).map(|c| (&c.channel_id, 0.15));
    for (id, much) in watched.chain(lib.channels.iter().map(|c| (&c.id, 0.4))).filter(|(id, _)| !id.is_empty()) {
        let of = close.entry(id.clone()).or_default();
        *of = (*of + much).min(1.0);
    }
    close
}

/// The videos to look around for the feed, those in `from` left out: the one you watched last, others from lately and from
/// long ago, one you liked and new ones of your channels, a different few each time.
fn seeds(lib: &Library, new: &[Clip], from: &HashSet<String>, seed: u64) -> Vec<String> {
    let watched: Vec<Clip> = lib.watched.iter().filter(|c| telling(c)).cloned().collect();
    let (lately, before) = watched.split_at(watched.len().min(15));
    // what's kept to watch later is what you're after too
    let kept: Vec<Clip> = lib.liked.iter().chain(&lib.watch_later).filter(|c| !c.is_short()).take(100).cloned().collect();
    let mut lists = [lately, before, &kept, new].map(|l| {
        let mut ids: Vec<&String> = l.iter().map(|c| &c.id).filter(|id| !from.contains(*id) && !lib.disliked.contains(id)).collect();
        let last = lately.first().map(|c| &c.id).filter(|last| ids.first() == Some(last));
        shuffle(&mut ids, seed);
        // it goes first, and what's taken comes off the end
        ids.retain(|id| Some(*id) != last);
        ids.extend(last);
        ids
    });
    let mut out: Vec<String> = vec![];
    while out.len() < 5 {
        let before = out.len();
        for i in [0, 0, 1, 2, 3] {
            if let Some(id) = lists[i].pop().filter(|id| out.len() < 5 && !out.contains(id)) {
                out.push(id.clone());
            }
        }
        if out.len() == before && lists.iter().all(Vec::is_empty) {
            break;
        }
    }
    out
}

/// The new videos of your channels for the start of the feed: the newest, those of channels you watch most sooner.
fn news_for(new: &[Clip], close: &HashMap<String, f64>, now: u64) -> Vec<Clip> {
    let days = |c: &Clip| now.saturating_sub(c.published) as f64 / 86400.0;
    let late = |c: &Clip| (days(c) + 1.0) / (0.2 + close.get(&c.channel_id).unwrap_or(&0.0));
    let mut own: Vec<Clip> = new.iter().filter(|c| !c.is_short() && days(c) < 60.0).cloned().collect();
    own.sort_by(|a, b| late(a).total_cmp(&late(b)));
    own.truncate(16);
    own
}

/// Whether a video may be offered to you.
fn wanted(lib: &Library, c: &Clip) -> bool {
    !lib.feedback.hidden_videos.contains(&c.id) && !lib.feedback.hidden_channels.contains(&c.channel_id) && !lib.disliked.contains(&c.id)
}

impl App {
    // ---------- asking ----------

    /// Ask for a list, or for more of it. What's there stays until the answer comes.
    pub(crate) fn find_videos(&mut self, list: &List, more: bool) {
        let held = self.tube.shelf.lists.entry(list.clone()).or_default();
        let next = held.found.more.clone();
        if held.loading || more && next.is_none() {
            return;
        }
        (held.loading, held.problem) = (true, None);
        let shelf = &mut self.tube.shelf;
        let mut seeds: Vec<String> = vec![];
        let mut own = vec![];
        let mut close = HashMap::new();
        if *list == List::Feed {
            if !more {
                shelf.from.clear();
                // before your channels were asked for their videos, it's only good for now
                shelf.fed = shelf.news.complete(&self.lib.channels).then(Instant::now);
            }
            // the first page is made before `news_tick` got to them
            if shelf.new.is_empty() {
                shelf.new = shelf.news.list(&self.lib.channels);
            }
            let there = &shelf.lists[list].found.clips;
            seeds = self::seeds(&self.lib, &shelf.new, &shelf.from, seed());
            if more && seeds.is_empty() {
                // all of yours were used: on from some of its own
                seeds = there.iter().filter(|c| !shelf.from.contains(&c.id)).step_by(4).take(5).map(|c| c.id.clone()).collect();
            }
            let known: HashSet<&String> = there.iter().chain(&self.lib.watched).map(|c| &c.id).collect();
            let new: Vec<Clip> = shelf.new.iter().filter(|c| wanted(&self.lib, c) && !known.contains(&c.id)).cloned().collect();
            close = closeness(&self.lib);
            own = news_for(&new, &close, unix_now());
            shelf.from.extend(seeds.iter().cloned());
        }
        let (list, page) = (list.clone(), if let List::Channel(id, _) = list { shelf.pages.get(id).and_then(|p| p.as_ref().ok()).cloned() } else { None });
        self.spawn("videos", move || {
            let r = match (&list, next.filter(|_| more)) {
                (List::Feed, _) => youtube::feed(&seeds, own, &close),
                (List::Channel(..), Some(next)) => page.ok_or_else(String::new).and_then(|p| youtube::channel_more(&next, &p.channel)),
                (List::Channel(id, n), None) => match page {
                    Some(p) if *n > 0 => p.orders.get(*n).ok_or_else(String::new).and_then(|o| youtube::channel_more(&o.1, &p.channel)),
                    _ => return Msg::Channel(id.clone(), youtube::channel(id)),
                },
                (_, Some(next)) => youtube::search_more(&next, if let List::Search(_, f) = &list { *f } else { Filter::default() }),
                (List::Topic(t), None) => youtube::topic(t),
                (List::Search(q, f), None) => youtube::search(q, *f),
            };
            Msg::Videos(list, more, r)
        });
    }

    /// Home was asked for again: other picks.
    pub(crate) fn fresh_feed(&mut self) {
        let list = self.tube.shelf.home.clone();
        if let Some(held) = self.tube.shelf.lists.get_mut(&list).filter(|h| !h.loading) {
            held.found = Found::default();
            self.find_videos(&list, false);
        }
    }

    pub(crate) fn videos_found(&mut self, list: List, more: bool, r: Result<Found, String>) {
        self.busy.remove("videos");
        let picks = matches!(list, List::Feed | List::Topic(_));
        let held = self.tube.shelf.lists.entry(list.clone()).or_default();
        held.loading = false;
        let r = r.map(|mut f| {
            if picks {
                f.clips.retain(|c| wanted(&self.lib, c));
            }
            let filter = if let List::Search(_, filter) = list { filter } else { Filter::default() };
            if list == List::Feed || filter.unwatched {
                f.clips.retain(|c| !self.lib.watched.iter().any(|w| w.id == c.id));
            }
            f
        });
        match r {
            Ok(f) if more => {
                held.found.more = f.more;
                let known: HashSet<String> = held.found.clips.iter().map(|c| c.id.clone()).collect();
                let before = held.found.clips.len();
                held.found.clips.extend(f.clips.into_iter().filter(|c| !known.contains(&c.id)));
                // nothing new came: that was the end
                if held.found.clips.len() == before {
                    held.found.more = None;
                }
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

    pub(crate) fn channel_found(&mut self, id: String, r: Result<ChannelPage, String>) {
        let list = List::Channel(id.clone(), 0);
        self.videos_found(list, false, r.as_ref().map(|p| p.found.clone()).map_err(String::clone));
        if let Ok(p) = &r {
            self.named_channels(vec![p.channel.clone()]);
        }
        self.tube.shelf.pages.insert(id, r.map(Arc::new));
    }

    /// Your channels' names and pictures as they are now.
    pub(crate) fn named_channels(&mut self, found: Vec<Channel>) {
        self.busy.remove("channel-names");
        let mut changed = false;
        for c in found {
            if let Some(own) = self.lib.channels.iter_mut().find(|o| o.id == c.id && (o.name != c.name || o.avatar != c.avatar)) {
                (own.name, own.avatar, changed) = (c.name, c.avatar, true);
            }
        }
        if changed {
            self.lib.save();
            self.tube.shelf.new = self.tube.shelf.news.list(&self.lib.channels);
        }
    }

    /// Ask your channels for new videos when it's time, and for the names and pictures an imported list came without.
    pub(crate) fn news_tick(&mut self) {
        if self.tube.side != tube::Side::YouTube || Instant::now() < self.tube.shelf.ask_at || self.busy.contains("news") {
            return;
        }
        let shelf = &mut self.tube.shelf;
        shelf.ask_at = Instant::now() + Duration::from_secs(300);
        shelf.new = shelf.news.list(&self.lib.channels);
        let due = shelf.news.due(&self.lib.channels, unix_now());
        if !due.is_empty() {
            let news = shelf.news.clone();
            self.spawn("news", move || Msg::News(news.ask(due)));
        }
        let shelf = &mut self.tube.shelf;
        let bare: Vec<Channel> = self.lib.channels.iter().filter(|c| c.avatar.is_none() && shelf.named.insert(c.id.clone())).cloned().collect();
        if !bare.is_empty() {
            self.spawn("channel-names", move || Msg::Channels(channels::details(bare)));
        }
    }

    pub(crate) fn news_found(&mut self, found: Vec<(String, Vec<Clip>)>) {
        self.busy.remove("news");
        let shelf = &mut self.tube.shelf;
        shelf.news.add(found, unix_now());
        shelf.news.save();
        shelf.new = shelf.news.list(&self.lib.channels);
        // made without them; a feed that has them stays while you look through it
        if shelf.fed.is_none() {
            self.feed_again();
        }
    }

    /// Make the feed anew when what it's made from has changed a lot, or it's from a while ago. Only on the way to it or
    /// at its start: not while you look through it.
    pub(crate) fn feed_again(&mut self) {
        let shelf = &self.tube.shelf;
        let old = shelf.fed.is_none_or(|at| at.elapsed() > Duration::from_secs(1800));
        if old && self.view == View::Videos && shelf.home == List::Feed && shelf.news.complete(&self.lib.channels) {
            self.fresh_feed();
        }
    }

    // ---------- what you keep ----------

    pub(crate) fn subscribe(&mut self, c: Channel) {
        if let Some(i) = self.lib.channels.iter().position(|s| s.id == c.id) {
            self.lib.channels.remove(i);
            self.toast(format!("Unsubscribed from {}", c.name));
        } else {
            self.toast(format!("Subscribed to {}", c.name));
            self.lib.channels.insert(0, c);
        }
        self.channels_changed();
    }

    pub(crate) fn channels_changed(&mut self) {
        self.lib.save();
        self.tube.shelf.new = self.tube.shelf.news.list(&self.lib.channels);
        (self.tube.shelf.ask_at, self.tube.shelf.fed) = (Instant::now(), None);
    }

    pub(crate) fn hide_video(&mut self, c: Clip, whole_channel: bool) {
        let fb = &mut self.lib.feedback;
        if whole_channel {
            fb.hidden_channels.insert(0, c.channel_id.clone());
            self.toast(format!("{} won't be recommended", if c.channel.is_empty() { "This channel" } else { &c.channel }));
        } else {
            fb.hidden_videos.insert(0, c.id.clone());
            fb.hidden_videos.truncate(500);
            self.toast("Video hidden");
        }
        self.lib.save();
        for (list, held) in &mut self.tube.shelf.lists {
            if matches!(list, List::Feed | List::Topic(_)) {
                held.found.clips.retain(|c| wanted(&self.lib, c));
            }
        }
    }

    // ---------- pages ----------

    /// Home: a feed, and topics to look into instead.
    pub(crate) fn videos_page(&mut self, ui: &mut Ui) {
        ui.scope(|ui| {
            // one line: the wheel moves it where it doesn't fit
            ui.style_mut().always_scroll_the_only_direction = true;
            egui::ScrollArea::horizontal().id_salt("topics").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                // in the middle of the page when they all fit
                let id = ui.id().with("wide");
                let wide = ui.data(|d| d.get_temp::<f32>(id));
                let room = ui.clip_rect().width() - 12.0 - wide.unwrap_or(f32::INFINITY);
                let line = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_space((room / 2.0).max(0.0));
                    let from = ui.cursor().left();
                    for (name, list) in std::iter::once(("All", List::Feed)).chain(youtube::TOPICS.iter().map(|t| (*t, List::Topic(t)))) {
                        if topic_chip(ui, name, self.tube.shelf.home == list) {
                            self.tube.shelf.home = list;
                        }
                    }
                    ui.min_rect().right() - from
                });
                if wide.is_none_or(|w| (w - line.inner).abs() > 1.0) {
                    ui.data_mut(|d| d.insert_temp(id, line.inner));
                    ui.ctx().request_discard("topics in the middle");
                }
            });
        });
        ui.add_space(16.0);
        self.list_page(ui, self.tube.shelf.home.clone());
    }

    /// A list that comes from YouTube, with its own head: the channels a search found, or a channel's name and picture.
    pub(crate) fn list_page(&mut self, ui: &mut Ui, list: List) {
        if !self.tube.shelf.lists.contains_key(&list) {
            self.find_videos(&list, false);
        }
        let shelf = &self.tube.shelf;
        let Some(held) = shelf.lists.get(&list) else { return };
        let page = if let List::Channel(id, _) = &list { shelf.pages.get(id).and_then(|p| p.as_ref().ok()).cloned() } else { None };
        if held.found.clips.is_empty() && page.is_none() && held.problem.is_some() {
            let why = held.problem.clone().unwrap_or_default();
            ui.label(RichText::new(why).size(16.0).color(TEXT2));
            ui.add_space(12.0);
            if pill(ui, "Try again", white(26), TEXT).clicked() {
                self.find_videos(&list, false);
            }
            return;
        }
        let mut act = None;
        let mut order = None;
        // a channel's orders share one place on the page
        let salt = if let List::Channel(id, _) = &list { List::Channel(id.clone(), 0) } else { list.clone() };
        let state = (held.loading || page.is_none(), held.found.more.is_some());
        let end = grid(ui, &mut self.art, &self.lib, &salt, &held.found.clips, state, &mut act, |ui, art, act| {
            let found = &held.found.channels;
            if !found.is_empty() {
                ui.horizontal(|ui| {
                    // a few stand in the middle
                    let room = ui.available_width() - 12.0 - (found.len() as f32 * 188.0 - 16.0);
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space((room / 2.0).max(0.0));
                    strip(ui, "channels", found.len(), vec2(172.0, 168.0), 58.0, |ui, i, r| channel_card(ui, art, &found[i], r, act));
                });
                ui.add_space(20.0);
            }
            if let (List::Channel(_, n), Some(page)) = (&list, &page) {
                channel_head(ui, art, &self.lib, page, act);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for (i, (name, _)) in page.orders.iter().enumerate() {
                        if topic_chip(ui, name, i == *n) {
                            order = Some(i);
                        }
                    }
                });
                ui.add_space(16.0);
                if held.found.clips.is_empty() && !held.loading {
                    ui.label(RichText::new("No videos here yet").size(16.0).color(TEXT2));
                }
            }
        });
        if end {
            self.find_videos(&list, true);
        }
        if let (Some(i), List::Channel(id, _)) = (order, &list) {
            self.tube.shelf.order.insert(id.clone(), i);
        }
        if let Some(what) = act {
            self.act(what);
        }
    }

    /// What a search found, under what it can be narrowed by.
    pub(crate) fn search_page(&mut self, ui: &mut Ui, q: String) {
        self.list_page(ui, List::Search(q, self.tube.filter));
    }

    pub(crate) fn channel_page(&mut self, ui: &mut Ui, id: &str) {
        let n = self.tube.shelf.order.get(id).copied().unwrap_or(0);
        self.list_page(ui, List::Channel(id.to_owned(), n));
    }

    /// What the channels you subscribed to put out, newest first.
    pub(crate) fn subscriptions_page(&mut self, ui: &mut Ui) {
        if self.lib.channels.is_empty() {
            ui.add_space(24.0);
            let words = "Subscribe to channels, or import yours";
            return self.empty_state(ui, Ghost::Faces, "Your channels' new videos", words, &[empty::Go::Bring]);
        }
        ui.horizontal(|ui| {
            title(ui, "Subscriptions");
            if self.busy.contains("news") && !self.tube.shelf.new.is_empty() {
                ui.add_space(4.0);
                ui.spinner();
            }
        });
        ui.add_space(12.0);
        let shelf = &self.tube.shelf;
        let waiting = self.busy.contains("news") || !shelf.news.complete(&self.lib.channels);
        if shelf.new.is_empty() && !waiting {
            ui.label(RichText::new("No videos found").size(16.0).color(TEXT2));
        }
        let mut act = None;
        grid(ui, &mut self.art, &self.lib, "subscriptions", &shelf.new, (waiting, false), &mut act, |_, _, _| {});
        if let Some(what) = act {
            self.act(what);
        }
    }
}

/// A channel a search found: its picture, round and large, over its name.
fn channel_card(ui: &mut Ui, art: &mut ArtCache, c: &Channel, r: Rect, act: &mut Option<Do>) {
    let resp = ui.interact(r, ui.id().with(&c.id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = ui.ctx().animate_bool_with_time(resp.id, ui.rect_contains_pointer(r) || resp.has_focus(), 0.15);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &c.name));
    let p = ui.painter();
    let round = Rect::from_center_size(pos2(r.center().x, r.top() + 58.0), Vec2::splat(FACE));
    p.circle_stroke(round.center(), FACE / 2.0 + 4.0, Stroke::new(2.0, TEXT.gamma_multiply(h)));
    match picture(&c.id, &c.avatar).and_then(|who| art.get_hi(&who)) {
        Some(a) => draw_art(p, a, round, (FACE / 2.0) as u8),
        None => face(p, art, &c.id, &c.name, &c.avatar, round),
    }
    centered(p, pos2(r.center().x, round.bottom() + 14.0), &c.name, FontId::new(15.0, semibold()), TEXT, r.width() - 8.0);
    centered(p, pos2(r.center().x, round.bottom() + 35.0), &c.subscribers, FontId::proportional(12.5), TEXT2, r.width() - 8.0);
    if resp.clicked() {
        *act = Some(Do::Channel(c.id.clone()));
    }
}

/// What a search can be narrowed to, behind one icon: it's lit while something is.
pub(crate) fn filters(ui: &mut Ui, f: &mut Filter) {
    let on = *f != Filter::default();
    let resp = icon_btn(ui, icon::SLIDERS_HORIZONTAL, on.then_some(TEXT), 40.0).on_hover_text("Filters");
    if on {
        ui.painter().circle_filled(resp.rect.center() + vec2(11.0, -10.0), 3.5, LINK_BLUE);
    }
    let of = |ui: &mut Ui, name: &str, rows: &mut dyn FnMut(&mut Ui)| {
        ui.vertical(|ui| {
            ui.set_width(152.0);
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(RichText::new(name).font(FontId::new(14.0, semibold())).color(TEXT));
            ui.add_space(4.0);
            rows(ui);
        });
    };
    let choice = |ui: &mut Ui, all: &[&str], at: &mut usize| {
        for (i, label) in all.iter().enumerate() {
            if ticked(ui, label, i == *at) {
                *at = i;
            }
        }
    };
    egui::Popup::menu(&resp).gap(8.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        egui::Frame::new().inner_margin(12.0).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                of(ui, "Upload date", &mut |ui| choice(ui, &youtube::DATES, &mut f.date));
                of(ui, "Length", &mut |ui| choice(ui, &youtube::LENGTHS, &mut f.length));
                of(ui, "Features", &mut |ui| {
                    for (i, (name, _)) in youtube::FEATURES.iter().enumerate() {
                        if ticked(ui, name, f.features >> i & 1 == 1) {
                            f.features ^= 1 << i;
                        }
                    }
                });
                of(ui, "Show", &mut |ui| {
                    f.popular ^= ticked(ui, "Most viewed", f.popular);
                    f.unwatched ^= ticked(ui, "Not watched yet", f.unwatched);
                    ui.add_space(12.0);
                    if ui.add_enabled(*f != Filter::default(), egui::Button::new(format!("{}  Clear filters", icon::X))).clicked() {
                        *f = Filter::default();
                    }
                });
            });
        });
    });
}

fn ticked(ui: &mut Ui, label: &str, on: bool) -> bool {
    let mark = RichText::new(icon::CHECK).color(if on { TEXT } else { Color32::TRANSPARENT });
    let resp = ui.add(egui::Button::new((mark, RichText::new(label).color(if on { TEXT } else { TEXT2 }))).min_size(vec2(152.0, 30.0)));
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, on, label));
    resp.clicked()
}

/// The top of a channel's page: its banner, who it is, and what it says about itself.
fn channel_head(ui: &mut Ui, art: &mut ArtCache, lib: &Library, page: &ChannelPage, act: &mut Option<Do>) {
    let (w, c) = (ui.available_width() - 12.0, &page.channel);
    if let Some(banner) = picture(&format!("{}-banner", c.id), &page.banner) {
        let (r, _) = ui.allocate_exact_size(vec2(w, w / 6.2), Sense::hover());
        match art.get_hi(&banner) {
            Some(a) => draw_art(ui.painter(), a, r, 14),
            None => drop(ui.painter().rect_filled(r, 14, white(12))),
        }
        ui.add_space(20.0);
    }
    let (r, _) = ui.allocate_exact_size(vec2(w, 104.0), Sense::hover());
    let round = Rect::from_min_size(r.min, Vec2::splat(104.0));
    match picture(&c.id, &c.avatar).and_then(|who| art.get_hi(&who)) {
        Some(a) => draw_art(ui.painter(), a, round, 52),
        None => face(ui.painter(), art, &c.id, &c.name, &c.avatar, round),
    }
    let (x, w) = (r.left() + 128.0, w - 128.0 - 150.0);
    let p = ui.painter();
    text(p, pos2(x, r.top() + 4.0), &c.name, 28.0, TEXT, w, semibold());
    text(p, pos2(x, r.top() + 42.0), &dotted(&[&c.handle, &c.subscribers, &page.count]), 14.0, TEXT2, w, FontFamily::Proportional);
    block(p, pos2(x, r.top() + 66.0), &page.about.split_whitespace().collect::<Vec<_>>().join(" "), FontId::proportional(13.5), MUTED, w, 2);
    ui.scope_builder(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::right_to_left(Align::Center)), |ui| subscribe_button(ui, lib, c, act));
    ui.add_space(20.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_leave_out_what_is_missing() {
        assert_eq!(dotted(&["1M views", "", "3 years ago"]), "1M views  ·  3 years ago");
        assert_eq!(dotted(&["", ""]), "");
    }

    #[test]
    fn the_feed_starts_from_your_history_likes_and_channels() {
        let clip = |id: String| Clip { id, length: 600.0, ..Default::default() };
        let mut lib = Library { watched: (0..40).map(|i| clip(format!("w{i}"))).collect(), liked: vec![clip("l".into())], ..Default::default() };
        let new = [clip("n".into())];
        let first = seeds(&lib, &new, &HashSet::new(), 7);
        assert!(first.len() == 5 && first[0] == "w0" && first.contains(&"l".into()) && first.contains(&"n".into()), "{first:?}");
        let next = seeds(&lib, &new, &first.iter().cloned().collect(), 7);
        assert!(next.len() == 5 && next.iter().all(|id| !first.contains(id)), "{next:?}");
        // Shorts, what you left at once, and what may be either say nothing
        lib.watched = vec![
            Clip { short: true, length: 170.0, ..clip("s".into()) },
            Clip { length: 45.0, ..clip("t".into()) },
            Clip { length: 0.0, ..clip("u".into()) },
            Clip { stopped: 8.0, ..clip("v".into()) },
            clip("w".into()),
        ];
        assert_eq!((seeds(&lib, &[], &HashSet::new(), 7), closeness(&lib).len()), (vec!["w".to_owned(), "l".to_owned()], 0));
        // with nothing watched yet your channels do
        (lib.watched, lib.liked) = (vec![], vec![]);
        assert_eq!(seeds(&lib, &new, &HashSet::new(), 7), ["n"]);
        assert!(seeds(&lib, &[], &HashSet::new(), 7).is_empty());
    }

    #[test]
    fn new_videos_of_channels_you_watch_come_sooner() {
        let day = 86400;
        let clip = |id: &str, of: &str, age: u64| Clip { id: id.into(), channel_id: of.into(), published: 100 * day - age * day, ..Default::default() };
        let new = [clip("a", "A", 1), clip("b", "B", 3), clip("old", "B", 70), Clip { short: true, ..clip("s", "B", 0) }];
        let own = news_for(&new, &HashMap::from([("B".into(), 1.0), ("A".into(), 0.1)]), 100 * day);
        assert_eq!(own.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
    }

    #[test]
    fn hidden_and_disliked_videos_are_not_offered() {
        let mut lib = Library::default();
        let c = Clip { id: "a".into(), channel_id: "c".into(), ..Default::default() };
        assert!(wanted(&lib, &c));
        lib.disliked.push("a".into());
        assert!(!wanted(&lib, &c));
        lib.disliked.clear();
        lib.feedback.hidden_channels.push("c".into());
        assert!(!wanted(&lib, &c));
    }
}
