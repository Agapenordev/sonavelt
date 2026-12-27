//! An artist's page: their photo in the page's color, a shelf of their albums, and the one that is open under it.

use super::*;
use discover::{Group, cover_track};

const COVER: f32 = 128.0;
const GAP: f32 = 28.0;

/// An artist's songs as their page shows them, kept until the library changes.
#[derive(Default)]
pub(crate) struct ArtistSongs {
    as_of: (u64, String),
    /// A to Z when you have albums of theirs, else yours first and then the best known
    all: Vec<Track>,
    /// How many are in your library
    owned: usize,
    /// Yours, then the others
    albums: Vec<Shelved>,
}

impl ArtistSongs {
    fn yours(&self) -> bool {
        self.albums.first().is_some_and(|a| a.online.is_none())
    }
}

struct Shelved {
    name: String,
    year: Option<u16>,
    songs: Vec<Track>,
    /// One you don't have; its songs are looked up when it's opened
    online: Option<sources::AlbumPick>,
}

impl Shelved {
    /// What its picture and color come from.
    fn cover(&self) -> Option<Track> {
        self.online.as_ref().and_then(cover_track).or_else(|| self.songs.first().cloned())
    }
}

/// Which album is open on an artist's page: the artist's key, the album's name (none for all songs), and since when.
#[derive(Default)]
pub(crate) struct Opened {
    artist: String,
    album: Option<String>,
    since: f64,
    /// Whether its cover has yet to be brought into view on the shelf
    seek: bool,
    /// Why it has no songs, once they were looked up
    problem: Option<String>,
}

impl Opened {
    fn new(artist: &str, album: Option<&Shelved>, since: f64) -> Opened {
        Opened { artist: artist.to_owned(), album: album.map(|a| a.name.clone()), since, seek: true, ..Default::default() }
    }

    pub(crate) fn shows(&self, artist: &str, album: &str) -> bool {
        self.artist == artist && self.album.as_deref() == Some(album)
    }

    /// The answer about an album's songs: whether there are none, or why it isn't known.
    pub(crate) fn found(&mut self, artist: &str, album: Option<&str>, none: Result<bool, &String>) {
        if self.artist == artist && self.album.as_deref() == album {
            self.problem = match none {
                Ok(false) => None,
                Ok(true) if album.is_none() => None,
                Ok(true) => Some("Couldn't find this one on YouTube Music".into()),
                Err(why) => Some(why.clone()),
            };
        }
    }
}

/// The albums `songs` are on, oldest first and those without a year last, each in the order it plays.
fn by_album(songs: &[Track], own: &[Group]) -> Vec<Shelved> {
    let mut albums: HashMap<String, Shelved> = HashMap::new();
    let mut at: HashMap<String, &Track> = songs.iter().map(|t| (t.key(), t)).collect();
    let mut put = |name: &str, year: Option<u16>, t: &Track| {
        let album = albums.entry(name.to_lowercase()).or_insert_with(|| Shelved { name: name.to_owned(), year, songs: vec![], online: None });
        album.year = album.year.or(year);
        album.songs.push(t.clone());
    };
    for a in own {
        for t in &a.tracks {
            if let Some(t) = at.remove(&t.key()) {
                put(&a.name, a.year, t);
            }
        }
    }
    for t in songs.iter().filter(|t| at.contains_key(&t.key())) {
        if let Some(name) = t.album.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
            put(name, None, t);
        }
    }
    let mut albums: Vec<Shelved> = albums.into_values().collect();
    albums.sort_by_cached_key(|a| (a.year.unwrap_or(u16::MAX), a.name.to_lowercase()));
    albums
}

/// Your albums, then the artist's others. An album you only have a song or two of from YouTube is shown whole, as theirs.
/// While `theirs` aren't known only those from your files are.
fn shelve(songs: &[Track], own: &[Group], theirs: Option<&Vec<sources::AlbumPick>>) -> Vec<Shelved> {
    let plain = |t: &str| sources::without_edition(t).chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let mut albums = by_album(songs, own);
    let filed = |a: &Shelved| a.songs.iter().any(|t| t.source.own());
    albums.retain(|a| filed(a) || a.songs.len() > 1 && theirs.is_some_and(|all| !all.iter().any(|b| plain(&b.title) == plain(&a.name))));
    let have: HashSet<String> = albums.iter().map(|a| plain(&a.name)).collect();
    let others = theirs.into_iter().flatten().filter(|a| !have.contains(&plain(&a.title)));
    albums.extend(others.map(|a| Shelved { name: a.title.clone(), year: a.year.parse().ok(), songs: a.tracks.clone(), online: Some(a.clone()) }));
    albums
}

/// "52 min", "1 h 13 min".
fn long(songs: &[Track]) -> Option<String> {
    let min = (songs.iter().map(|t| t.duration).sum::<Option<f64>>()? / 60.0).round() as u64;
    Some(if min >= 60 { format!("{} h {} min", min / 60, min % 60) } else { format!("{} min", min.max(1)) })
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A picture, or plain color without one, whose color and strength change across it.
fn sheet(tex: Option<egui::TextureId>, uv: Rect, r: Rect, color: impl Fn(f32, f32) -> Color32) -> egui::Shape {
    const N: u32 = 16;
    let mut m = egui::Mesh::with_texture(tex.unwrap_or_default());
    for j in 0..=N {
        for i in 0..=N {
            let (x, y) = (i as f32 / N as f32, j as f32 / N as f32);
            let uv = if tex.is_some() { uv.lerp_inside(vec2(x, y)) } else { egui::epaint::WHITE_UV };
            m.vertices.push(egui::epaint::Vertex { pos: r.lerp_inside(vec2(x, y)), uv, color: color(x, y) });
            if i < N && j < N {
                let k = j * (N + 1) + i;
                m.add_triangle(k, k + 1, k + N + 1);
                m.add_triangle(k + 1, k + N + 1, k + N + 2);
            }
        }
    }
    egui::Shape::mesh(m)
}

/// A cover's color, deep enough for white text on it.
fn deep(accent: Color32) -> Color32 {
    let c = egui::ecolor::HsvaGamma::from(accent);
    egui::ecolor::HsvaGamma { s: (c.s * 2.2).min(0.72), v: 0.42, ..c }.into()
}

/// Where the songs will be while they are looked up.
fn ghost_lines(ui: &Ui, n: usize, row_h: f32) {
    let (a, r) = (ghost_alpha(ui), ui.max_rect());
    for i in 0..n {
        let w = [0.42, 0.3, 0.5, 0.36][i % 4] * r.width().min(720.0);
        let at = pos2(r.left() + 44.0, r.top() + (i as f32 + 0.5) * row_h - 5.0);
        ui.painter().rect_filled(Rect::from_min_size(at, vec2(w, 10.0)), 4, white(a));
    }
}

impl App {
    /// The pointer rests on an artist: their page is looked up before it's opened.
    pub(crate) fn expect_artist(&mut self, name: &str) {
        let key = library::artist_key(name);
        if !self.offline && !sources::refused_lately() && !(self.artist_tracks.contains_key(&key) && self.artist_albums.contains_key(&key)) {
            self.find_artist(name);
        }
    }

    /// The songs of an album on an artist's page.
    fn find_artist_album(&mut self, key: &str, pick: &sources::AlbumPick) {
        if pick.tracks.is_empty() && self.finding.insert(format!("{key}/{}", pick.title)) {
            let (key, pick) = (key.to_owned(), pick.clone());
            self.spawn("artist album", move || Msg::ArtistAlbum(key, pick.title.clone(), sources::album_tracks(&pick)));
        }
    }

    /// The first songs on an artist's page, once there are any.
    pub(crate) fn warm_artist(&mut self, key: &str) {
        let page = self.artist_songs(key);
        let songs = if page.yours() { &page.albums[0].songs } else { &page.all };
        self.warm_first(songs);
    }

    /// Gets the start of a list ready, which is what's played first.
    pub(crate) fn warm_first(&mut self, songs: &[Track]) {
        self.warm_up(songs.iter().take(2));
        if let Some(t) = songs.first() {
            self.prepare(t);
        }
    }

    /// Looks up an artist's songs and albums, unless they are known.
    pub(crate) fn find_artist(&mut self, name: &str) {
        self.find_artist_tracks(name);
        let key = library::artist_key(name);
        if self.artist_albums.get(&key).is_none_or(Vec::is_empty) && self.finding.insert(format!("{key}/")) {
            self.artist_albums.remove(&key);
            let name = name.to_owned();
            self.spawn("artist albums", move || Msg::ArtistAlbums(key, sources::artist_albums(&name)));
        }
    }

    pub(crate) fn find_artist_tracks(&mut self, name: &str) {
        let key = library::artist_key(name);
        if self.artist_tracks.get(&key).is_none_or(Vec::is_empty) && self.finding.insert(key.clone()) {
            self.artist_tracks.remove(&key);
            let (name, key, tx, ctx) = (name.to_owned(), key.clone(), self.tx.clone(), self.ctx.clone());
            self.spawn("artist", move || {
                let first = |songs| {
                    let _ = tx.send(Msg::ArtistTracks(key.clone(), Ok(songs), false));
                    ctx.request_repaint();
                };
                let all = sources::artist_songs(&name, first);
                Msg::ArtistTracks(key, all, true)
            });
        }
    }

    /// The songs by the artist with this key: yours, and the ones found online.
    fn artist_songs(&mut self, key: &str) -> Rc<ArtistSongs> {
        let as_of = (library::changes(), key.to_owned());
        if self.artist.as_of != as_of {
            let yours = self.yours();
            let whose = self.proper_key(key);
            let mut all: Vec<Track> = yours.songs.iter().zip(&yours.by).filter(|(_, by)| **by == whose).map(|(t, _)| t.clone()).collect();
            let owned = all.len();
            let albums = shelve(&all, &self.local_albums, self.artist_albums.get(key));
            let mut seen: HashSet<String> = all.iter().map(Track::key).collect();
            all.extend(self.artist_tracks.get(key).into_iter().flatten().filter(|t| seen.insert(t.key())).cloned());
            let mut page = ArtistSongs { as_of, all, owned, albums };
            if page.yours() {
                page.all.sort_by_cached_key(|t| shown(t).0.to_lowercase());
            }
            self.artist = Rc::new(page);
        }
        self.artist.clone()
    }

    pub(crate) fn artist_page(&mut self, ui: &mut Ui, name: &str) {
        let key = library::artist_key(name);
        let page = self.artist_songs(&key);
        let (title, photo) = match self.artist_photo(name) {
            Some((proper, pic)) => (proper, Some(pic)),
            None => (name.to_string(), None),
        };
        let (looking, coming) = (!self.artist_tracks.contains_key(&key), !self.artist_albums.contains_key(&key));
        // the album that is playing is open to begin with, else the first of yours, else their songs
        let known = |o: &Opened| o.album.as_ref().is_none_or(|n| page.albums.iter().any(|a| a.name == *n));
        if self.opened.artist != key || !known(&self.opened) {
            let playing = self.current.as_ref().and_then(|c| page.albums.iter().find(|a| a.songs.iter().any(|t| t.source == c.source)));
            self.opened = Opened::new(&key, playing.or(page.albums.first().filter(|_| page.yours())), 0.0);
        }
        let open = page.albums.iter().position(|a| self.opened.artist == key && self.opened.album.as_ref() == Some(&a.name));
        if let Some(pick) = open.and_then(|i| page.albums[i].online.as_ref()).filter(|_| self.opened.problem.is_none()) {
            self.find_artist_album(&key, pick);
        }
        let Some((slot, whole)) = self.backdrop.take() else { return };
        // the page scrolls as one, with the photo and the open album's color going to the edges behind it
        let above = ui.cursor().top() - whole.top();
        let below = whole.bottom() - ui.max_rect().bottom();
        let mut wash = vec![];
        egui::ScrollArea::vertical().id_salt(&key).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let top = ui.cursor().top() - above;
            // how far the photo reaches into the page: a third of the window, so the whole face is in it
            let hero = (whole.height() * 0.36 - above).clamp(170.0, 320.0);
            self.artist_hero(ui, &mut wash, Rect::from_x_y_ranges(whole.x_range(), top..=top + above + hero), &title, photo.as_ref());
            if page.all.is_empty() && page.albums.is_empty() && !looking && !coming && self.opened.problem.is_none() {
                return self.empty_state(ui, empty::Ghost::Look, "No songs found", &[]);
            }
            let whole = whole.translate(vec2(0.0, top - whole.top()));
            if page.albums.is_empty() && !coming {
                return self.open_album(ui, &mut wash, whole, below, &page, None);
            }
            let caret = self.album_shelf(ui, whole, &page, photo.as_ref(), open, coming);
            ui.add_space(12.0);
            let y = ui.cursor().top();
            if whole.x_range().shrink(12.0).contains(caret) {
                let color = self.album_color(open.map_or(photo.clone(), |i| page.albums[i].cover()).as_ref());
                let tip = vec![pos2(caret - 12.0, y + 0.5), pos2(caret, y - 11.0), pos2(caret + 12.0, y + 0.5)];
                wash.push(egui::Shape::convex_polygon(tip, color, Stroke::NONE));
            }
            self.open_album(ui, &mut wash, whole, below, &page, open);
        });
        ui.painter().set(slot, egui::Shape::Vec(wash));
    }

    /// The artist's name over their photo, which takes the page's color and fades into the page.
    fn artist_hero(&mut self, ui: &mut Ui, wash: &mut Vec<egui::Shape>, band: Rect, title: &str, photo: Option<&Track>) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), band.bottom() - ui.cursor().top() - 6.0), Sense::hover());
        let tint = lerp(Color32::BLACK, self.aura.accent, 0.66);
        let down = |y: f32| 1.0 - smooth((y - 0.45) / 0.55);
        let mut face = band.right();
        let shown = photo.and_then(|t| self.art.get_hi(t));
        let k = shown.as_ref().map_or(0.0, |a| ((ui.input(|i| i.time) - a.since) / 0.3).clamp(0.0, 1.0) as f32);
        // before a white wall the photo takes the page's color. Any other keeps its own, and they go on beside it: neither has edges
        let plain = shown.as_ref().is_none_or(|a| [3, 7].iter().all(|&i| a.grid[i].intensity() > 0.6));
        let own = if plain { 0.0 } else { k };
        // clear of the buttons in the corner
        let side = (band.height() * 1.16).min(band.width() * 0.6);
        let pic = Rect::from_min_size(pos2(band.right() - 100.0 - side, band.top()), vec2(side, band.height().min(side)));
        let from = (1.0 - pic.height() / side) * 0.2;
        let around = |x: f32, y: f32| {
            let Some(a) = shown.as_ref().filter(|_| !plain) else { return tint };
            let at = band.lerp_inside(vec2(x, y));
            let row = ((from + (at.y - pic.top()) / side) * 4.0 - 0.5).clamp(0.0, 3.0);
            let col = |c: usize| lerp(a.grid[row as usize * 4 + c], a.grid[(row as usize + 1).min(3) * 4 + c], row.fract());
            let c = lerp(col(0), col(3), (at.x - pic.left()) / side);
            // white text goes over it
            lerp(c, Color32::BLACK, (0.6 * c.intensity()).min(0.5))
        };
        wash.push(sheet(None, Rect::NOTHING, band, |x, y| {
            let strong = down(y) * (0.3 + 0.7 * smooth(x));
            lerp(tint.gamma_multiply(strong), around(x, y).gamma_multiply(down(y)), own)
        }));
        if let Some(a) = shown {
            if k < 1.0 {
                ui.ctx().request_repaint();
            }
            let uv = Rect::from_min_max(pos2(0.0, from), pos2(1.0, (from + pic.height() / side).min(1.0)));
            let edge = |x: f32| smooth(x / 0.42) * smooth((1.0 - x) / 0.32);
            let light = if plain { tint } else { Color32::from_gray(235) };
            wash.push(sheet(Some(a.tex.id()), uv, pic, |x, y| light.gamma_multiply(k * down(y) * edge(x))));
            face = pic.left() + side * 0.15;
        }
        // it leaves with the photo, over the top of the page
        let mut p = ui.painter().clone();
        p.set_clip_rect(ui.clip_rect().with_min_y(0.0));
        let p = &p;
        let room = (face - r.left()).clamp(240.0, r.width().max(240.0));
        let wide = |s: f32| p.layout_no_wrap(title.to_owned(), FontId::new(s, semibold()), TEXT).size().x;
        let big = [72.0, 60.0, 48.0, 40.0].into_iter().find(|&s| wide(s) <= room).unwrap_or(40.0);
        text(p, pos2(r.left() - big * 0.04, r.bottom() - 32.0 - big * 1.15), title, big, TEXT, room, semibold());
    }

    /// All songs, then the albums, in one row that slides when they don't fit; returns the middle of the open one.
    fn album_shelf(&mut self, ui: &mut Ui, whole: Rect, page: &ArtistSongs, photo: Option<&Track>, open: Option<usize>, coming: bool) -> f32 {
        let (cols, fitted) = card_columns(ui.available_width(), COVER, GAP);
        let ghosts = if coming { cols.saturating_sub(page.albums.len() + 1) } else { 0 };
        let tiles = page.albums.len() + 1 + ghosts;
        // too many for the page: the last one in sight is cut, which says there are more
        let side = if tiles > cols { COVER } else { fitted };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), side + 54.0), Sense::hover());
        let margin = r.left() - whole.left();
        let id = ui.id().with(("shelf", &page.as_of.1));
        let mut row = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_x_y_ranges(whole.x_range(), r.y_range())).id_salt(id));
        let area = egui::ScrollArea::horizontal().id_salt(id).auto_shrink(false).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
        let shelf = area.show(&mut row, |ui| {
            if let Some(by) = ui.data_mut(|d| d.remove_temp::<f32>(id)) {
                ui.scroll_with_delta(vec2(by, 0.0));
            }
            let wide = margin * 2.0 + tiles as f32 * (side + GAP) - GAP;
            let (r, _) = ui.allocate_exact_size(vec2(wide, side + 54.0), Sense::hover());
            let mut caret = 0.0;
            for i in tiles - ghosts..tiles {
                let r = Rect::from_min_size(r.min + vec2(margin + i as f32 * (side + GAP), 0.0), Vec2::splat(side));
                let a = ghost_alpha(ui);
                ui.painter().rect_filled(r, 10, white(a));
                ui.painter().rect_filled(Rect::from_min_size(r.left_bottom() + vec2(1.0, 12.0), vec2(side * 0.6, 9.0)), 4, white(a * 2 / 3));
            }
            for i in 0..tiles - ghosts {
                let tile = Rect::from_min_size(r.min + vec2(margin + i as f32 * (side + GAP), 0.0), vec2(side, side + 46.0));
                let album = i.checked_sub(1).map(|i| &page.albums[i]);
                let here = open.map_or(0, |i| i + 1) == i;
                if here {
                    caret = tile.center().x;
                    if std::mem::take(&mut self.opened.seek) {
                        ui.scroll_to_rect(tile.expand2(vec2(margin + 8.0, 0.0)), None);
                    }
                }
                let (clicked, rests) = match album {
                    Some(a) => {
                        let meta = a.year.map_or_else(|| count(a.songs.len(), "song"), |y| y.to_string());
                        self.album_tile(ui, tile, &a.name, &meta, a.cover().as_slice(), here)
                    }
                    None => {
                        let covers: Vec<Track> = photo.map_or_else(|| page.albums.iter().filter_map(Shelved::cover).collect(), |p| vec![p.clone()]);
                        let (name, meta) =
                            if page.yours() { ("All songs", "A to Z") } else { ("Songs", if page.owned > 0 { "Yours first" } else { "Popular first" }) };
                        self.album_tile(ui, tile, name, meta, &covers, here)
                    }
                };
                // the pointer rests on it, so it's likely opened next
                if let Some(pick) = album.and_then(|a| a.online.as_ref()).filter(|_| rests && !sources::refused_lately()) {
                    self.find_artist_album(&page.as_of.1, pick);
                }
                if clicked {
                    self.warm_first(album.map_or(&page.all, |a| &a.songs));
                    self.opened = Opened::new(&page.as_of.1, album, ui.input(|i| i.time));
                }
            }
            caret
        });
        let (at, view) = (shelf.state.offset.x, shelf.inner_rect.width());
        for (more, x, ic, by) in
            [(at > 1.0, whole.left() + 28.0, icon::CARET_LEFT, 1.0), (at + view < shelf.content_size.x - 1.0, whole.right() - 28.0, icon::CARET_RIGHT, -1.0)]
        {
            if more {
                let r = Rect::from_center_size(pos2(x, r.top() + side / 2.0), Vec2::splat(36.0));
                ui.painter().circle_filled(r.center(), 18.0, black(190));
                if icon_btn(&mut ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(ic)), ic, Some(TEXT), 36.0).clicked() {
                    ui.data_mut(|d| d.insert_temp(id, by * view * 0.7));
                }
            }
        }
        shelf.inner
    }

    /// A cover on the shelf: whether it is clicked, and whether the pointer rests on it.
    fn album_tile(&mut self, ui: &mut Ui, r: Rect, name: &str, meta: &str, covers: &[Track], open: bool) -> (bool, bool) {
        if !ui.is_rect_visible(r) {
            return (false, false);
        }
        let resp = ui.interact(r, ui.id().with(("tile", name)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, open, name));
        let on = ui.ctx().animate_bool_with_time(resp.id, open || resp.hovered() || resp.has_focus(), 0.15);
        let mut p = ui.painter().clone();
        p.multiply_opacity(0.6 + 0.4 * on);
        let cover = Rect::from_min_size(r.min, Vec2::splat(r.width()));
        collage_art(&p, &mut self.art, covers, cover, 10);
        text(&p, cover.left_bottom() + vec2(1.0, 8.0), name, 14.0, TEXT, r.width(), semibold());
        text(&p, cover.left_bottom() + vec2(1.0, 27.0), meta, 13.0, TEXT2, r.width(), FontFamily::Proportional);
        if resp.has_focus() {
            p.rect_stroke(cover, 10, Stroke::new(2.0, TEXT), egui::StrokeKind::Outside);
        }
        // once each time it comes to rest
        let rested = egui::Id::new("rested");
        let rests = resp.hovered() && on >= 1.0 && ui.data(|d| d.get_temp::<egui::Id>(rested)) != Some(resp.id);
        if rests {
            ui.data_mut(|d| d.insert_temp(rested, resp.id));
        }
        (resp.clicked(), rests)
    }

    /// The color behind an open album, its cover's, or behind all songs, the photo's.
    fn album_color(&mut self, cover: Option<&Track>) -> Color32 {
        let Some(a) = cover.and_then(|t| self.art.get(t)) else { return deep(self.aura.accent) };
        // a black and white picture has no color to take
        let grey = a.grid.iter().all(|c| c.r().max(c.g()).max(c.b()) - c.r().min(c.g()).min(c.b()) < 14);
        if grey { Color32::from_gray(78) } else { deep(a.accent) }
    }

    /// The songs of the open album, or all songs, on a band of its color across the page.
    fn open_album(&mut self, ui: &mut Ui, wash: &mut Vec<egui::Shape>, whole: Rect, below: f32, page: &ArtistSongs, open: Option<usize>) {
        let album = open.map(|i| &page.albums[i]);
        let songs = album.map_or(&page.all, |a| &a.songs).as_slice();
        let looking = !self.artist_tracks.contains_key(&page.as_of.1);
        let top = ui.cursor().top();
        let content = ui.available_rect_before_wrap();
        // the cover beside the songs, where there is room for both
        let art_side = album.map(|_| (whole.width() * 0.32).min(380.0)).filter(|s| whole.width() - s >= 480.0);
        let width = art_side.map_or(content.width(), |s| whole.right() - s - 56.0 - content.left());
        let row_h = if album.is_some() { COMPACT_H } else { ROW_H };
        let cols = if album.is_some() && songs.len() > 6 && width >= 560.0 { 2 } else { 1 };
        let cover = album.and_then(Shelved::cover);
        // their places while they are looked up
        let ghosts = looking && songs.is_empty() || album.is_some() && songs.is_empty() && self.opened.problem.is_none();
        let lines = if ghosts { 8 } else { songs.len().div_ceil(cols) };
        let head = 84.0;
        // to the bottom of the window at least
        let height = (head + lines as f32 * row_h + 24.0).max(whole.bottom() - below - top);
        let band = Rect::from_x_y_ranges(whole.x_range(), top..=top + height + below);
        let photo = self.artist_photo(&page.as_of.1).map(|(_, pic)| pic);
        let color = self.album_color(cover.as_ref().or(photo.as_ref()));
        // the color is strongest at the top; under a long list it settles before the first screen ends
        let (dark, turn) = (lerp(Color32::BLACK, color, 0.4), band.top() + band.height().min(520.0));
        wash.push(sheet(None, Rect::NOTHING, band.with_max_y(turn), |_, y| lerp(color, dark, y)));
        wash.push(egui::Shape::rect_filled(band.with_min_y(turn), 0, dark));
        if let (Some(side), Some(a)) = (art_side, cover.as_ref().and_then(|t| self.art.get_hi(t))) {
            let side = side.min(band.height());
            let r = Rect::from_min_size(pos2(band.right() - side, top), Vec2::splat(side));
            // it melts downwards too, unless it reaches the end of the band
            let ends = side >= band.height() - 1.0;
            let down = |y: f32| if ends { 1.0 } else { 1.0 - smooth((y - 0.6) / 0.4) };
            wash.push(sheet(Some(a.tex.id()), art::cover_uv(a.aspect, r), r, |x, y| Color32::WHITE.gamma_multiply(smooth(x / 0.7) * down(y))));
        }
        let (r, _) = ui.allocate_exact_size(vec2(content.width(), height), Sense::hover());
        let k = rise(ui, self.opened.since, 0);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(r).id_salt(("open", album.map(|a| &a.name))));
        ui.set_opacity(k);

        // its name, and the button that plays just these songs
        let here = !songs.is_empty()
            && self.queue.first().map(|t| &t.source) == songs.first().map(|t| &t.source)
            && self.current.as_ref().is_some_and(|c| songs.iter().any(|t| t.source == c.source));
        let btn = Rect::from_min_size(r.min + vec2(0.0, 20.0), Vec2::splat(48.0));
        let sense = if songs.is_empty() { Sense::hover() } else { Sense::click() };
        let play = ui.interact(btn, ui.id().with("play"), sense).on_hover_cursor(egui::CursorIcon::PointingHand);
        let play = play.on_hover_text(if here { "Play or pause" } else { "Play" });
        let hover = ui.ctx().animate_bool_with_time(play.id, play.hovered() || play.has_focus(), 0.15);
        let p = ui.painter();
        p.circle_filled(
            btn.center(),
            if play.is_pointer_button_down_on() { 23.0 } else { 24.0 + 1.5 * hover },
            if songs.is_empty() { white(90) } else { TEXT },
        );
        play_glyph(p, btn.center(), 18.0, INK, here && self.playing());
        let name = album.map_or(if page.yours() { "All songs" } else { "Songs" }, |a| &a.name);
        let about = album.and_then(|a| a.year).map(|y| y.to_string()).into_iter().chain((!songs.is_empty()).then(|| count(songs.len(), "song")));
        let about = about.chain(long(songs).filter(|_| !songs.is_empty() && album.is_some()));
        let at = btn.right_top() + vec2(14.0, -3.0);
        text(p, at, name, 28.0, TEXT, width - 72.0, semibold());
        text(p, at + vec2(1.0, 35.0), &about.collect::<Vec<_>>().join(" · "), 13.0, TEXT2, width - 72.0, FontFamily::Proportional);
        if play.clicked() {
            if here { self.toggle_play() } else { self.play_list(songs.to_vec(), 0) }
        }

        if songs.is_empty() {
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(r.min + vec2(0.0, head), pos2(r.left() + width, r.bottom()))));
            if ghosts {
                return ghost_lines(&ui, lines, row_h);
            }
            let why = self.opened.problem.clone().unwrap_or_else(|| "No songs found".into());
            if why.starts_with("Couldn't find") || why.starts_with("No songs") {
                return self.empty_state(&mut ui, empty::Ghost::Look, &why, &[]);
            }
            if empty::trouble(&mut ui, &why, self.aura.accent, self.lib.settings.motion) {
                self.opened.problem = None;
                if album.is_none() {
                    self.find_artist(&page.as_of.1);
                }
            }
            return;
        }

        let names = self.lib.playlist_names();
        let none = HashSet::new();
        let by = self.proper_key(&self.artist.as_of.1);
        let row = RowCtx {
            lib: &self.lib,
            current: self.current.as_ref(),
            playing_idx: None,
            names: &names,
            removable: false,
            suggested: false,
            why: None,
            playing: self.playing(),
            level: self.level,
            accent: self.aura.accent,
            selected: &none,
            reorderable: false,
            offline: self.offline,
            by: Some(&by),
            compact: album.is_some(),
        };
        let mut act = None;
        // only the lines on screen are drawn
        let clip = ui.clip_rect();
        let first = ((clip.top() - r.top() - head) / row_h).floor().max(0.0) as usize;
        let end = (((clip.bottom() - r.top() - head) / row_h).ceil().max(0.0) as usize).min(lines);
        let col_w = (width - 24.0 * (cols - 1) as f32) / cols as f32;
        for (line, col) in (first..end).flat_map(|l| (0..cols).map(move |c| (l, c))) {
            let i = col * lines + line;
            if i >= songs.len() {
                continue;
            }
            let at = pos2(r.left() + col as f32 * (col_w + 24.0), r.top() + head + line as f32 * row_h);
            let mut cell = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(at, vec2(col_w, row_h))).id_salt(i));
            act = track_row(&mut cell, songs, i, i + 1, &row, &mut self.art, &mut None).or(act);
        }
        if let Some(act) = act {
            self.apply(act, songs);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_artists_songs_go_album_by_album() {
        let song = |title: &str, album: Option<&str>| Track {
            title: title.into(),
            artist: "Ana".into(),
            source: Source::YouTube(title.into()),
            duration: None,
            art: None,
            album: album.map(Into::into),
        };
        let own = |name: &str, year, tracks: &[&str]| Group::of(name, year, tracks.iter().map(|t| song(t, None)).collect());
        let made = |songs: &[Track], own: &[Group]| -> Vec<(String, Option<u16>, String)> {
            let titles = |a: &Shelved| a.songs.iter().map(|t| t.title.clone()).collect::<Vec<_>>().join(" ");
            by_album(songs, own).iter().map(|a| (a.name.clone(), a.year, titles(a))).collect()
        };
        let is = |name: &str, year, songs: &str| (name.to_string(), year, songs.to_string());
        assert_eq!(made(&[song("b", None), song("a", None)], &[own("Other", None, &["x"])]), []);
        // your albums in the order they play, others by the name the song gives; a loose song is on none
        let have = [song("loose", None), song("z2", None), song("m", Some("Moon")), song("z1", None), song("e", None)];
        let albums = [own("Zoo", Some(1999), &["z1", "guest", "z2"]), own("Early", Some(1990), &["e"])];
        assert_eq!(made(&have, &albums), [is("Early", Some(1990), "e"), is("Zoo", Some(1999), "z1 z2"), is("Moon", None, "m")]);
    }

    #[test]
    fn your_albums_come_before_the_others_and_none_is_there_twice() {
        let on = |title: &str, album: &str, source| Track {
            title: title.into(),
            artist: "Ana".into(),
            source,
            duration: None,
            art: None,
            album: Some(album.into()),
        };
        let file = |title: &str, album: &str| on(title, album, Source::Local(title.into()));
        let tube = |title: &str, album: &str| on(title, album, Source::YouTube(title.into()));
        let pick = |title: &str, year: &str| sources::AlbumPick {
            title: title.into(),
            artist: "Ana".into(),
            tracks: vec![],
            kind: "Album".into(),
            cover: None,
            year: year.into(),
            id: 0,
        };
        let songs = [file("a", "Zoo"), tube("b", "Early"), tube("c", "Early"), tube("d", "Live"), tube("e", "Live"), tube("f", "Rare")];
        let names = |theirs: Option<&Vec<sources::AlbumPick>>| -> Vec<(String, bool)> {
            shelve(&songs, &[], theirs).iter().map(|a| (a.name.clone(), a.online.is_some())).collect()
        };
        let is = |name: &str, online| (name.to_string(), online);
        assert_eq!(names(None), [is("Zoo", false)]);
        // the whole of Early in place of the two songs heard from it; one song is no album
        let theirs = vec![pick("Early", "1990"), pick("ZOO (Deluxe)", "1999"), pick("New", "2020")];
        assert_eq!(names(Some(&theirs)), [is("Live", false), is("Zoo", false), is("Early", true), is("New", true)]);
    }

    #[test]
    fn an_albums_length_in_words() {
        let t = |d| Track { title: String::new(), artist: String::new(), source: Source::YouTube("x".into()), duration: d, art: None, album: None };
        assert_eq!(long(&[t(Some(3000.0)), t(Some(1380.0))]).as_deref(), Some("1 h 13 min"));
        assert_eq!(long(&[t(Some(20.0))]).as_deref(), Some("1 min"));
        assert_eq!(long(&[t(Some(20.0)), t(None)]), None);
    }
}
