//! A channel's page on the YouTube side: its banner and who it is, then its Home, videos, playlists and posts, and the
//! window with all it says about itself.

use super::*;
use clips::{block, clip_card, dotted, face, picture, strip, subscribe_button};
use comments::text_button;
use tube::{Do, List, linked};
use youtube::{About, Channel, ChannelPage, Post, Set, Shelf, Tab};

/// What a channel's page shows now.
#[derive(Clone, Default)]
pub(crate) struct Shown {
    tab: Tab,
    /// The order of its videos, by its place among `Found::orders`
    order: usize,
    /// The words in its search field, and those it was last asked for
    query: String,
    asked: String,
}

/// One of a channel's other parts, as far as it was read.
#[derive(Default)]
struct Part {
    shelf: Shelf,
    loading: bool,
    problem: Option<String>,
    /// It was read, and there is nothing
    none: bool,
}

#[derive(Default)]
pub(crate) struct Pages {
    pub(crate) all: HashMap<String, Result<Arc<ChannelPage>, String>>,
    shown: HashMap<String, Shown>,
    parts: HashMap<(String, Tab), Part>,
    about: HashMap<String, Result<About, String>>,
    /// The channel whose window is open
    open: Option<String>,
}

/// What was picked at the top of the page.
enum Pick {
    About,
    Tab(Tab),
    Order(usize),
}

impl App {
    pub(crate) fn channel_page(&mut self, ui: &mut Ui, id: &str) {
        let pages = &mut self.tube.shelf.pages;
        if !pages.all.contains_key(id) && !self.busy.contains("channel") {
            let id = id.to_owned();
            self.spawn("channel", move || Msg::Channel(id.clone(), youtube::channel(&id)));
        }
        let page = match self.tube.shelf.pages.all.get(id) {
            Some(Ok(page)) => page.clone(),
            Some(Err(why)) => {
                ui.add_space(48.0);
                if empty::trouble(ui, why, self.aura.accent, self.lib.settings.motion) {
                    self.tube.shelf.pages.all.remove(id);
                }
                return;
            }
            None => return ghost(ui),
        };
        let mut now = self.tube.shelf.pages.shown.get(id).cloned().unwrap_or_else(|| Shown {
            // some channels have nothing on their Home
            tab: if page.shelves.is_empty() { Tab::Videos } else { Tab::Home },
            ..Default::default()
        });
        let (mut act, mut pick) = (None, None);
        if !now.asked.is_empty() || now.tab == Tab::Videos {
            let list = if now.asked.is_empty() { List::Channel(id.to_owned(), now.order) } else { List::Within(id.to_owned(), now.asked.clone()) };
            let orders = self.tube.shelf.lists.get(&List::Channel(id.to_owned(), 0)).map(|h| h.found.orders.clone()).unwrap_or_default();
            self.list_page(ui, list, |ui, art, lib, act| top(ui, art, lib, &page, &orders, &mut now, &mut pick, act));
        } else {
            egui::ScrollArea::vertical().id_salt(List::Channel(id.to_owned(), 0)).auto_shrink(false).show(ui, |ui| {
                top(ui, &mut self.art, &self.lib, &page, &[], &mut now, &mut pick, &mut act);
                match now.tab {
                    Tab::Home => {
                        for (i, s) in page.shelves.iter().enumerate() {
                            shelf(ui, &mut self.art, &self.lib, id, s, i, &mut act);
                        }
                    }
                    tab => self.channel_part(ui, &page, tab, &mut act),
                }
                ui.add_space(24.0 + self.under_mini());
            });
        }
        match pick {
            Some(Pick::About) => {
                self.tube.shelf.pages.open = Some(id.to_owned());
                if let Some(more) = page.more.clone().filter(|_| !matches!(self.tube.shelf.pages.about.get(id), Some(Ok(_)))) {
                    let id = id.to_owned();
                    self.spawn("channel-about", move || Msg::ChannelAbout(id, youtube::about(&more)));
                }
            }
            Some(Pick::Tab(tab)) => now = Shown { tab, order: now.order, ..Default::default() },
            Some(Pick::Order(n)) => now.order = n,
            None => {}
        }
        self.tube.shelf.pages.shown.insert(id.to_owned(), now);
        if let Some(what) = act {
            self.act(what);
        }
    }

    /// Its playlists or posts, read when you come to them and as you go on.
    fn channel_part(&mut self, ui: &mut Ui, page: &Arc<ChannelPage>, tab: Tab, act: &mut Option<Do>) {
        let key = (page.channel.id.clone(), tab);
        let part = self.tube.shelf.pages.parts.entry(key.clone()).or_default();
        let empty = part.shelf.sets.is_empty() && part.shelf.posts.is_empty();
        if let Some(why) = &part.problem {
            if empty::trouble(ui, why, self.aura.accent, self.lib.settings.motion) {
                *part = Part::default();
            }
            return;
        }
        if part.none {
            let (ghost, name) = if tab == Tab::Posts { (empty::Ghost::Talk, "No posts") } else { (empty::Ghost::Rows, "No playlists") };
            empty::scene(ui, ghost, name, 176.0, self.aura.accent, self.lib.settings.motion);
            return;
        }
        if tab == Tab::Playlists {
            let (cols, w) = card_columns(ui.available_width() - 12.0, 300.0, 16.0);
            let size = vec2(w, w * 9.0 / 16.0 + 52.0);
            for row in part.shelf.sets.chunks(cols) {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, size.y), Sense::hover());
                if ui.is_rect_visible(r) {
                    for (i, s) in row.iter().enumerate() {
                        set_card(ui, &mut self.art, s, Rect::from_min_size(r.min + vec2(i as f32 * (w + 16.0), 0.0), size), act);
                    }
                }
            }
        }
        for post in &part.shelf.posts {
            post_card(ui, &mut self.art, &self.lib, &page.channel, post, ui.available_width().min(760.0), act);
            ui.add_space(16.0);
        }
        if part.loading {
            ui.add_space(12.0);
            ui.spinner();
            return;
        }
        let next = if empty { page.tabs.iter().find(|t| t.0 == tab).map(|t| t.1.clone()) } else { part.shelf.more.clone() };
        // on, a screen before the end is reached
        let near = ui.cursor().top() < ui.clip_rect().bottom() + ui.clip_rect().height();
        if let Some(of) = next.filter(|_| near) {
            part.loading = true;
            let channel = page.channel.clone();
            // more than one may be on its way: each has a name of its own
            self.spawn("channel-part", move || Msg::ChannelPart(key, !empty, youtube::part_of(&channel, &of, !empty)));
        }
    }

    pub(crate) fn channel_found(&mut self, id: String, r: Result<ChannelPage, String>) {
        self.busy.remove("channel");
        if let Ok(p) = &r {
            self.named_channels(vec![p.channel.clone()]);
        }
        self.tube.shelf.pages.all.insert(id, r.map(Arc::new));
    }

    pub(crate) fn channel_part_found(&mut self, key: (String, Tab), further: bool, r: Result<Shelf, String>) {
        self.busy.remove("channel-part");
        let part = self.tube.shelf.pages.parts.entry(key.clone()).or_default();
        part.loading = false;
        match r {
            Ok(s) => {
                let before = part.shelf.sets.len() + part.shelf.posts.len();
                let new: Vec<Set> = s.sets.into_iter().filter(|s| !part.shelf.sets.iter().any(|o| o.id == s.id)).collect();
                part.shelf.sets.extend(new);
                let new: Vec<Post> = s.posts.into_iter().filter(|p| !part.shelf.posts.iter().any(|o| o.id == p.id)).collect();
                part.shelf.posts.extend(new);
                let after = part.shelf.sets.len() + part.shelf.posts.len();
                // nothing new came: that was the end
                part.shelf.more = s.more.filter(|_| after > before);
                part.none = after == 0;
            }
            Err(_) if further => part.shelf.more = None,
            Err(e) => part.problem = Some(e),
        }
    }

    pub(crate) fn channel_about_found(&mut self, id: String, r: Result<About, String>) {
        self.busy.remove("channel-about");
        self.tube.shelf.pages.about.insert(id, r);
    }

    /// All a channel says about itself.
    pub(crate) fn about_window(&mut self, ctx: &egui::Context) {
        let pages = &self.tube.shelf.pages;
        let Some((id, page)) = pages.open.as_ref().and_then(|id| Some((id.clone(), pages.all.get(id)?.as_ref().ok()?.clone()))) else { return };
        let told = pages.about.get(&id).and_then(|a| a.as_ref().ok());
        let (mut act, mut close) = (None, false);
        let shut = lists::window(ctx, "about-channel", 460.0, |ui| {
            ui.horizontal(|ui| {
                let w = ui.available_width() - 44.0;
                let (r, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
                text(ui.painter(), r.min, &page.channel.name, 22.0, TEXT, w, semibold());
                close = icon_btn(ui, icon::X, None, 32.0).on_hover_text("Close").clicked();
            });
            ui.add_space(8.0);
            let head = |ui: &mut Ui, s: &str| {
                ui.add_space(12.0);
                ui.label(RichText::new(s).font(FontId::new(16.0, semibold())).color(TEXT));
                ui.add_space(8.0);
            };
            let most = (ui.ctx().content_rect().height() - 200.0).clamp(200.0, 620.0);
            egui::ScrollArea::vertical().max_height(most).min_scrolled_height(most).show(ui, |ui| {
                ui.set_width(448.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                let words = told.map_or(&page.about, |t| &t.text);
                if !words.is_empty() {
                    head(ui, "Description");
                    linked(ui, words, &[], usize::MAX, TEXT2, &mut act);
                }
                let Some(told) = told else {
                    ui.add_space(16.0);
                    if self.busy.contains("channel-about") {
                        ui.spinner();
                    }
                    return;
                };
                if !told.links.is_empty() {
                    head(ui, "Links");
                }
                for (name, reads, to) in &told.links {
                    let (r, resp) = ui.allocate_exact_size(vec2(440.0, 48.0), Sense::click());
                    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
                    let p = ui.painter();
                    p.rect_filled(r, 10, white((13.0 * h) as u8));
                    p.text(r.left_center() + vec2(20.0, 0.0), egui::Align2::CENTER_CENTER, mark(to), FontId::proportional(20.0), TEXT2);
                    text(p, r.min + vec2(48.0, 5.0), name, 14.0, TEXT, 380.0, semibold());
                    text(p, r.min + vec2(48.0, 25.0), reads, 13.5, LINK_BLUE, 380.0, FontFamily::Proportional);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, name));
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        act = Some(Do::Web(to.clone()));
                    }
                }
                head(ui, "More info");
                let rows = [
                    (icon::GLOBE_SIMPLE, &told.address),
                    (icon::MAP_PIN, &told.country),
                    (icon::INFO, &told.joined),
                    (icon::USERS, &page.channel.subscribers),
                    (icon::MONITOR_PLAY, &page.count),
                    (icon::CHART_LINE_UP, &told.views),
                ];
                for (ic, what) in rows.into_iter().filter(|(_, what)| !what.is_empty()) {
                    let (r, _) = ui.allocate_exact_size(vec2(440.0, 32.0), Sense::hover());
                    ui.painter().text(r.left_center() + vec2(20.0, 0.0), egui::Align2::CENTER_CENTER, ic, FontId::proportional(18.0), TEXT2);
                    text(ui.painter(), r.min + vec2(48.0, 7.0), what, 14.0, TEXT, 380.0, FontFamily::Proportional);
                }
            });
        });
        if let Some(what) = act {
            self.act(what);
        }
        if shut || close || !matches!(&self.view, View::Channel(v) if *v == id) {
            self.tube.shelf.pages.open = None;
        }
    }
}

/// The sign of the place a link leads to.
fn mark(to: &str) -> &'static str {
    let host = to.split("//").nth(1).unwrap_or(to).split('/').next().unwrap_or_default().trim_start_matches("www.");
    let known = [
        ("instagram.com", icon::INSTAGRAM_LOGO),
        ("tiktok.com", icon::TIKTOK_LOGO),
        ("x.com", icon::X_LOGO),
        ("twitter.com", icon::X_LOGO),
        ("facebook.com", icon::FACEBOOK_LOGO),
        ("discord.gg", icon::DISCORD_LOGO),
        ("discord.com", icon::DISCORD_LOGO),
        ("patreon.com", icon::PATREON_LOGO),
        ("paypal.me", icon::PAYPAL_LOGO),
        ("paypal.com", icon::PAYPAL_LOGO),
        ("reddit.com", icon::REDDIT_LOGO),
        ("twitch.tv", icon::TWITCH_LOGO),
        ("open.spotify.com", icon::SPOTIFY_LOGO),
        ("soundcloud.com", icon::SOUNDCLOUD_LOGO),
        ("github.com", icon::GITHUB_LOGO),
        ("youtube.com", icon::YOUTUBE_LOGO),
        ("t.me", icon::TELEGRAM_LOGO),
        ("linkedin.com", icon::LINKEDIN_LOGO),
        ("threads.net", icon::THREADS_LOGO),
    ];
    known.iter().find(|(h, _)| host == *h).map_or(icon::GLOBE_SIMPLE, |k| k.1)
}

/// A picture larger than a channel's round one.
fn photo(id: &str, url: &Option<String>) -> Option<Track> {
    Some(Track { source: Source::YouTube(format!("picture:{id}")), ..picture(id, url)? })
}

/// Where the page will be, until it's there.
fn ghost(ui: &mut Ui) {
    let a = ghost_alpha(ui);
    let (r, p) = (ui.available_rect_before_wrap(), ui.painter());
    let banner = Rect::from_min_size(r.min, vec2(r.width() - 12.0, (r.width() - 12.0) / 6.2));
    p.rect_filled(banner, 14, white(a));
    let round = banner.left_bottom() + vec2(72.0, 96.0);
    p.circle_filled(round, 72.0, white(a));
    for (y, w, h) in [(-52.0, 280.0, 26.0), (-8.0, 220.0, 12.0), (16.0, 460.0, 12.0)] {
        p.rect_filled(Rect::from_min_size(round + vec2(96.0, y), vec2(w, h)), 5, white(a));
    }
}

/// The top of the page: the banner, who it is and what it says about itself, then its parts.
#[allow(clippy::too_many_arguments)]
fn top(
    ui: &mut Ui,
    art: &mut ArtCache,
    lib: &Library,
    page: &ChannelPage,
    orders: &[(String, String)],
    now: &mut Shown,
    pick: &mut Option<Pick>,
    act: &mut Option<Do>,
) {
    const SIDE: f32 = 144.0;
    let (w, c) = (ui.available_width() - 12.0, &page.channel);
    ui.spacing_mut().item_spacing.y = 0.0;
    if let Some(banner) = picture(&format!("{}-banner", c.id), &page.banner) {
        let (r, _) = ui.allocate_exact_size(vec2(w, w / 6.2), Sense::hover());
        match art.get_hi(&banner) {
            Some(a) => draw_art(ui.painter(), a, r, 14),
            None => drop(ui.painter().rect_filled(r, 14, white(12))),
        }
        ui.add_space(24.0);
    }
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = vec2(24.0, 0.0);
        let (round, _) = ui.allocate_exact_size(Vec2::splat(SIDE), Sense::hover());
        match picture(&c.id, &c.avatar).and_then(|who| art.get_hi(&who)) {
            Some(a) => draw_art(ui.painter(), a, round, (SIDE / 2.0) as u8),
            None => face(ui.painter(), art, &c.id, &c.name, &c.avatar, round),
        }
        ui.vertical(|ui| {
            // as wide as a line is easy to read
            let w = (w - SIDE - 24.0).min(720.0);
            ui.set_width(w);
            let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
            let name = FontId::new(30.0, semibold());
            let wide = ui.painter().layout_no_wrap(c.name.clone(), name.clone(), TEXT).size().x.min(w - 32.0);
            block(ui.painter(), r.min, &c.name, name, TEXT, w - 32.0, 1);
            if page.verified {
                let at = r.min + vec2(wide + 18.0, 20.0);
                ui.painter().text(at, egui::Align2::CENTER_CENTER, egui_phosphor::fill::CHECK_CIRCLE, FontId::new(18.0, filled()), TEXT2);
            }
            ui.add_space(2.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 22.0), Sense::hover());
            let handle = ui.painter().layout_no_wrap(c.handle.clone(), FontId::new(14.0, semibold()), TEXT);
            let after = if c.handle.is_empty() { 0.0 } else { handle.size().x + 10.0 };
            ui.painter().galley(r.min, handle, TEXT);
            text(ui.painter(), r.min + vec2(after, 0.0), &dotted(&[&c.subscribers, &page.count]), 14.0, TEXT2, w - after, FontFamily::Proportional);
            ui.add_space(4.0);
            said(ui, page, w, pick);
            if let Some((reads, to)) = &page.link {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.set_height(24.0);
                    let label = format!("{}  {reads}", icon::LINK);
                    if ui.link(RichText::new(label).size(14.0).color(LINK_BLUE)).clicked() {
                        *act = Some(Do::Web(to.clone()));
                    }
                    if !page.links.is_empty() && ui.link(RichText::new(&page.links).font(FontId::new(14.0, semibold())).color(TEXT)).clicked() {
                        *pick = Some(Pick::About);
                    }
                });
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| subscribe_button(ui, lib, c, act));
        });
    });
    ui.add_space(20.0);
    parts(ui, page, orders, now, pick);
    ui.add_space(20.0);
    ui.spacing_mut().item_spacing.y = 24.0;
}

/// The first line of what it says about itself; all of it is a click away.
fn said(ui: &mut Ui, page: &ChannelPage, w: f32, pick: &mut Option<Pick>) {
    let about = page.about.split_whitespace().collect::<Vec<_>>().join(" ");
    if about.is_empty() && page.more.is_none() {
        return;
    }
    let (r, resp) = ui.allocate_exact_size(vec2(w, 24.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let more = ui.painter().layout_no_wrap("more".into(), FontId::new(14.0, semibold()), TEXT);
    let room = w - more.size().x - 8.0;
    let wide = ui.painter().layout_no_wrap(about.clone(), FontId::proportional(14.0), TEXT2).size().x.min(room);
    text(ui.painter(), r.min + vec2(0.0, 2.0), &about, 14.0, lerp(MUTED, TEXT2, 0.6 + 0.4 * h), room, FontFamily::Proportional);
    ui.painter().galley(r.min + vec2(if about.is_empty() { 0.0 } else { wide + 8.0 }, 2.0), more, TEXT);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "More about this channel"));
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        *pick = Some(Pick::About);
    }
}

/// Its parts in a row, and at the end of it the order of its videos and a search among them.
fn parts(ui: &mut Ui, page: &ChannelPage, orders: &[(String, String)], now: &mut Shown, pick: &mut Option<Pick>) {
    let all: Vec<Tab> = std::iter::once(Tab::Home).filter(|_| !page.shelves.is_empty()).chain(page.tabs.iter().map(|t| t.0)).collect();
    let row = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width() - 12.0, 44.0));
    ui.painter().hline(row.x_range(), row.bottom() - 0.5, Stroke::new(1.0, HAIR));
    let searching = !now.asked.is_empty();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 28.0;
        for tab in all {
            let on = tab == now.tab && !searching;
            let g = ui.painter().layout_no_wrap(format!("{tab:?}"), FontId::new(15.0, semibold()), Color32::PLACEHOLDER);
            let (r, resp) = ui.allocate_exact_size(vec2(g.size().x, 44.0), Sense::click());
            let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
            let t = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.15);
            ui.painter().galley(r.center() - g.size() / 2.0, g, lerp(TEXT2, TEXT, t.max(h)));
            let half = r.width() / 2.0 * t;
            if t > 0.0 {
                ui.painter().hline(r.center().x - half..=r.center().x + half, r.bottom() - 1.0, Stroke::new(2.0, TEXT));
            }
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, format!("{tab:?}")));
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                *pick = Some(Pick::Tab(tab));
            }
        }
    });
    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::right_to_left(Align::Center)));
    ui.spacing_mut().item_spacing.x = 16.0;
    if page.tabs.iter().any(|t| t.0 == Tab::Videos) {
        let field = ui.add(input(&mut now.query, &format!("{}  Search this channel", icon::MAGNIFYING_GLASS), 220.0, 14.0));
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) || now.query.is_empty() {
            now.asked = now.query.trim().to_owned();
        }
    }
    if now.tab == Tab::Videos && !searching && orders.len() > 1 {
        let name = orders.get(now.order).map_or("", |o| o.0.as_str());
        let resp = text_button(ui, &format!("{name}  {}", icon::CARET_DOWN), TEXT);
        egui::Popup::menu(&resp).show(|ui| {
            for (i, (name, _)) in orders.iter().enumerate() {
                if clips::ticked(ui, name, i == now.order) {
                    *pick = Some(Pick::Order(i));
                }
            }
        });
    }
}

/// A line of its Home.
fn shelf(ui: &mut Ui, art: &mut ArtCache, lib: &Library, of: &str, s: &Shelf, i: usize, act: &mut Option<Do>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 12.0, 26.0), Sense::hover());
    text(ui.painter(), r.min, &s.title, 19.0, TEXT, r.width(), semibold());
    ui.add_space(14.0);
    let (_, w) = card_columns(ui.available_width() - 12.0, 300.0, 16.0);
    let still = w * 9.0 / 16.0;
    if !s.clips.is_empty() {
        strip(ui, ("clips", i), s.clips.len(), vec2(w, still + 76.0), still / 2.0, |ui, n, r| {
            let c = &s.clips[n];
            if clip_card(ui, art, lib, c, of, r, act).clicked() {
                *act = Some(Do::Open(c.clone()));
            }
        });
        ui.add_space(16.0);
    }
    if !s.sets.is_empty() {
        strip(ui, ("sets", i), s.sets.len(), vec2(w, still + 56.0), still / 2.0, |ui, n, r| set_card(ui, art, &s.sets[n], r, act));
        ui.add_space(16.0);
    }
    if !s.posts.is_empty() {
        strip(ui, ("posts", i), s.posts.len(), vec2(w.max(340.0), 148.0), 74.0, |ui, n, r| small_post(ui, art, &s.posts[n], r, act));
        ui.add_space(24.0);
    }
}

/// A playlist: its first video's still, how many there are, and its name.
fn set_card(ui: &mut Ui, art: &mut ArtCache, s: &Set, r: Rect, act: &mut Option<Do>) {
    let resp = ui.interact(r, ui.id().with(&s.id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let p = ui.painter();
    let pic = Rect::from_min_size(r.min, vec2(r.width(), r.width() * 9.0 / 16.0));
    p.rect_filled(pic, 12, MENU);
    if let Some(a) = photo(&format!("{}-cover", s.id), &s.cover).and_then(|t| art.get(&t)) {
        draw_art(p, a, pic, 12);
    }
    p.rect_filled(pic, 12, white((16.0 * h) as u8));
    let g = p.layout_no_wrap(format!("{}  {}", icon::QUEUE, s.count), FontId::new(12.0, semibold()), TEXT);
    let tag = Rect::from_min_max(pic.max - vec2(6.0, 6.0) - g.size() - vec2(14.0, 8.0), pic.max - vec2(6.0, 6.0));
    p.rect_filled(tag, 6, black(200));
    p.galley(tag.center() - g.size() / 2.0, g, TEXT);
    block(p, pic.left_bottom() + vec2(0.0, 12.0), &s.name, FontId::new(14.5, semibold()), TEXT, r.width() - 8.0, 2);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &s.name));
    if resp.clicked() {
        *act = Some(Do::Linked(s.id.clone()));
    }
}

/// A post on the channel's Home: when it was, how it starts, and its first picture.
fn small_post(ui: &mut Ui, art: &mut ArtCache, post: &Post, r: Rect, act: &mut Option<Do>) {
    let resp = ui.interact(r, ui.id().with(&post.id), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || resp.has_focus(), 0.15);
    let p = ui.painter();
    p.rect_filled(r, 12, white((12.0 + 10.0 * h) as u8));
    let mut w = r.width() - 32.0;
    let shot = post.pictures.first().map(|(url, _)| photo(&format!("{}-0", post.id), &Some(url.clone())));
    if let Some(t) = shot.flatten().or_else(|| post.clip.as_ref().map(clips::frame)) {
        let pic = Rect::from_min_size(pos2(r.right() - 116.0, r.top() + 16.0), Vec2::splat(100.0));
        art_img(p, art, &t, pic, 8);
        w -= 116.0;
    }
    let at = r.min + vec2(16.0, 14.0);
    text(p, at, &post.age, 12.5, MUTED, w, FontFamily::Proportional);
    block(p, at + vec2(0.0, 22.0), &post.text, FontId::proportional(14.0), TEXT, w, 4);
    if !post.likes.is_empty() {
        text(p, pos2(at.x, r.bottom() - 28.0), &format!("{}  {}", icon::THUMBS_UP, post.likes), 12.5, TEXT2, w, FontFamily::Proportional);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &post.text));
    if resp.clicked() {
        *act = Some(Do::Web(format!("https://www.youtube.com/post/{}", post.id)));
    }
}

/// A post in full.
fn post_card(ui: &mut Ui, art: &mut ArtCache, lib: &Library, c: &Channel, post: &Post, w: f32, act: &mut Option<Do>) {
    egui::Frame::new().fill(white(12)).corner_radius(14).inner_margin(20).show(ui, |ui| {
        ui.set_width(w - 40.0);
        let w = w - 40.0;
        ui.spacing_mut().item_spacing.y = 0.0;
        let (r, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
        face(ui.painter(), art, &c.id, &c.name, &c.avatar, Rect::from_min_size(r.min, Vec2::splat(36.0)));
        text(ui.painter(), r.min + vec2(48.0, 0.0), &c.name, 14.0, TEXT, w - 100.0, semibold());
        text(ui.painter(), r.min + vec2(48.0, 19.0), &post.age, 12.5, MUTED, w - 100.0, FontFamily::Proportional);
        let button = Rect::from_min_size(pos2(r.right() - 36.0, r.top()), Vec2::splat(36.0));
        let web = &mut ui.new_child(egui::UiBuilder::new().id_salt(&post.id).max_rect(button));
        if icon_btn(web, icon::ARROW_SQUARE_OUT, None, 36.0).on_hover_text("Open on YouTube").clicked() {
            *act = Some(Do::Web(format!("https://www.youtube.com/post/{}", post.id)));
        }
        ui.add_space(12.0);
        if !post.text.is_empty() {
            linked(ui, &post.text, &post.links, usize::MAX, TEXT, act);
            ui.add_space(12.0);
        }
        for choice in &post.choices {
            let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
            ui.painter().rect_stroke(r, 10, Stroke::new(1.0, HAIR), egui::StrokeKind::Inside);
            text(ui.painter(), r.min + vec2(14.0, 11.0), choice, 14.0, TEXT, w - 28.0, FontFamily::Proportional);
            ui.add_space(8.0);
        }
        if let [(url, wide)] = &post.pictures[..] {
            let h = (w / wide).min(480.0);
            shot(ui, art, post, 0, url, vec2(h * wide, h));
        } else if !post.pictures.is_empty() {
            let side = 260.0;
            strip(ui, ("pictures", &post.id), post.pictures.len(), Vec2::splat(side), side / 2.0, |ui, i, r| {
                let ui = &mut ui.new_child(egui::UiBuilder::new().id_salt(i).max_rect(r));
                shot(ui, art, post, i, &post.pictures[i].0, r.size());
            });
        }
        if let Some(clip) = &post.clip {
            clips::clip_row(ui, art, lib, clip, 220.0, "", act);
        }
        if !post.likes.is_empty() {
            ui.add_space(12.0);
            ui.label(RichText::new(format!("{}  {}", icon::THUMBS_UP, post.likes)).size(13.0).color(TEXT2));
        }
    });
}

fn shot(ui: &mut Ui, art: &mut ArtCache, post: &Post, i: usize, url: &str, size: Vec2) {
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    match photo(&format!("{}-{i}", post.id), &Some(url.to_owned())).and_then(|t| art.get_hi(&t)) {
        Some(a) => draw_art(ui.painter(), a, r, 12),
        None => drop(ui.painter().rect_filled(r, 12, white(12))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_have_the_sign_of_where_they_lead() {
        assert_eq!(mark("https://www.instagram.com/someone"), icon::INSTAGRAM_LOGO);
        assert_eq!(mark("https://x.com/someone"), icon::X_LOGO);
        assert_eq!(mark("https://netflix.com/x.com"), icon::GLOBE_SIMPLE);
    }
}
