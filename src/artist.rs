//! An artist's page: their photo in the page's color, a shelf of their albums, and the one that is open under it.

use super::*;
use discover::{Group, singer};

/// How far the photo reaches below where the page begins.
const HERO: f32 = 146.0;
const COVER: f32 = 128.0;
const GAP: f32 = 28.0;

/// An artist's songs as their page shows them, kept until the library changes.
#[derive(Default)]
pub(crate) struct ArtistSongs {
    as_of: (u64, String),
    /// A to Z when some are on albums, else yours first
    all: Vec<Track>,
    /// How many are in your library
    owned: usize,
    albums: Vec<Shelved>,
}

#[derive(Debug, PartialEq)]
struct Shelved {
    name: String,
    year: Option<u16>,
    songs: Vec<Track>,
}

/// Which album is open on an artist's page: the artist's key, the album's name (none for all songs), and since when.
#[derive(Default)]
pub(crate) struct Opened {
    artist: String,
    album: Option<String>,
    since: f64,
    /// Whether its cover has yet to be brought into view on the shelf
    seek: bool,
}

/// The albums `songs` are on, oldest first and those without a year last, each in the order it plays.
fn by_album(songs: &[Track], own: &[Group]) -> Vec<Shelved> {
    let mut albums: HashMap<String, Shelved> = HashMap::new();
    let mut at: HashMap<String, &Track> = songs.iter().map(|t| (t.key(), t)).collect();
    let mut put = |name: &str, year: Option<u16>, t: &Track| {
        let album = albums.entry(name.to_lowercase()).or_insert_with(|| Shelved { name: name.to_owned(), year, songs: vec![] });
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

impl App {
    /// The songs by the artist with this key: yours, and the ones found online.
    fn artist_songs(&mut self, key: &str) -> Rc<ArtistSongs> {
        let as_of = (library::changes(), key.to_owned());
        if self.artist.as_of != as_of {
            let yours = self.yours();
            let mut all: Vec<Track> = yours.songs.iter().filter(|t| library::artist_key(&singer(t, &yours.known)) == key).cloned().collect();
            let owned = all.len();
            let mut seen: HashSet<String> = all.iter().map(Track::key).collect();
            all.extend(self.artist_tracks.get(key).into_iter().flatten().filter(|t| seen.insert(t.key())).cloned());
            let albums = by_album(&all, &self.local_albums);
            if !albums.is_empty() {
                all.sort_by_cached_key(|t| shown(t).0.to_lowercase());
            }
            self.artist = Rc::new(ArtistSongs { as_of, all, owned, albums });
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
        // the album that is playing is open to begin with, else the first
        let known = |o: &Opened| o.album.as_ref().is_none_or(|n| page.albums.iter().any(|a| a.name == *n));
        if !page.albums.is_empty() && (self.opened.artist != key || !known(&self.opened)) {
            let playing = self.current.as_ref().and_then(|c| page.albums.iter().find(|a| a.songs.iter().any(|t| t.source == c.source)));
            self.opened = Opened { artist: key.clone(), album: Some(playing.unwrap_or(&page.albums[0]).name.clone()), since: 0.0, seek: true };
        }
        let open = page.albums.iter().position(|a| self.opened.artist == key && self.opened.album.as_ref() == Some(&a.name));
        let mut meta = count(page.all.len(), "song");
        if !page.albums.is_empty() {
            meta = format!("{} · {meta}", count(page.albums.len(), "album"));
        }
        if self.busy.contains("artist") && page.all.len() == page.owned {
            meta += " · Finding more…";
        }
        let Some((slot, whole)) = self.backdrop.take() else { return };
        // the page scrolls as one, with the photo and the open album's color going to the edges behind it
        let above = ui.cursor().top() - whole.top();
        let below = whole.bottom() - ui.max_rect().bottom();
        let mut wash = vec![];
        egui::ScrollArea::vertical().id_salt(&key).auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let top = ui.cursor().top() - above;
            self.artist_hero(ui, &mut wash, Rect::from_x_y_ranges(whole.x_range(), top..=top + above + HERO), &title, &meta, photo.as_ref());
            if page.all.is_empty() {
                if self.busy.contains("artist") {
                    self.searching(ui);
                } else {
                    self.empty_state(ui, empty::Ghost::Look, "No songs found", &[]);
                }
                return;
            }
            let whole = whole.translate(vec2(0.0, top - whole.top()));
            if page.albums.is_empty() {
                return self.open_album(ui, &mut wash, whole, below, &page.all, None);
            }
            let caret = self.album_shelf(ui, whole, &page, photo.as_ref(), open);
            ui.add_space(12.0);
            let y = ui.cursor().top();
            if whole.x_range().shrink(12.0).contains(caret) {
                let color = self.album_color(open.map(|i| &page.albums[i].songs[0]));
                let tip = vec![pos2(caret - 12.0, y + 0.5), pos2(caret, y - 11.0), pos2(caret + 12.0, y + 0.5)];
                wash.push(egui::Shape::convex_polygon(tip, color, Stroke::NONE));
            }
            match open {
                Some(i) => self.open_album(ui, &mut wash, whole, below, &page.albums[i].songs, Some(&page.albums[i])),
                None => self.open_album(ui, &mut wash, whole, below, &page.all, None),
            }
        });
        ui.painter().set(slot, egui::Shape::Vec(wash));
    }

    /// The artist's name over their photo, which takes the page's color and fades into the page.
    fn artist_hero(&mut self, ui: &mut Ui, wash: &mut Vec<egui::Shape>, band: Rect, title: &str, meta: &str, photo: Option<&Track>) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), HERO - 6.0), Sense::hover());
        let tint = lerp(Color32::BLACK, self.aura.accent, 0.66);
        let down = |y: f32| 1.0 - smooth((y - 0.3) / 0.7);
        wash.push(sheet(None, Rect::NOTHING, band, |x, y| tint.gamma_multiply(down(y) * (0.3 + 0.7 * smooth(x)))));
        let mut face = band.right();
        if let Some(a) = photo.and_then(|t| self.art.get_hi(t)) {
            let k = ((ui.input(|i| i.time) - a.since) / 0.3).clamp(0.0, 1.0) as f32;
            if k < 1.0 {
                ui.ctx().request_repaint();
            }
            // before a white wall the photo takes the page's color and has no edges: clear of the buttons in the corner.
            // Any other runs to the edge of the page
            let plain = [3, 7].iter().all(|&i| a.grid[i].intensity() > 0.6);
            let side = (band.width() * 0.44).clamp(280.0, 460.0);
            let right = band.right() - if plain { 100.0 } else { 0.0 };
            let pic = Rect::from_min_size(pos2(right - side, band.top()), vec2(side, band.height().min(side)));
            let from = if plain { 0.03 } else { (1.0 - pic.height() / side) * 0.25 };
            let uv = Rect::from_min_max(pos2(0.0, from), pos2(1.0, (from + pic.height() / side).min(1.0)));
            let edge = |x: f32| smooth(x / if plain { 0.25 } else { 0.6 }) * if plain { smooth((1.0 - x) / 0.25) } else { 1.0 };
            // a photo with a place in it keeps more of its own light, but for the top, where the buttons are
            let light = |y: f32| if plain { tint } else { lerp(lerp(Color32::BLACK, tint, 0.7), lerp(tint, Color32::WHITE, 0.4), y / 0.45) };
            wash.push(sheet(Some(a.tex.id()), uv, pic, |x, y| light(y).gamma_multiply(k * down(y) * edge(x))));
            face = pic.left() + side * if plain { 0.15 } else { 0.25 };
        }
        // it leaves with the photo, over the top of the page
        let mut p = ui.painter().clone();
        p.set_clip_rect(ui.clip_rect().with_min_y(0.0));
        let p = &p;
        let room = (face - r.left()).clamp(240.0, r.width().max(240.0));
        let wide = |s: f32| p.layout_no_wrap(title.to_owned(), FontId::new(s, semibold()), TEXT).size().x;
        let big = [72.0, 60.0, 48.0, 40.0].into_iter().find(|&s| wide(s) <= room).unwrap_or(40.0);
        text(p, pos2(r.left() - big * 0.04, r.top() + 82.0 - big * 1.15), title, big, TEXT, room, semibold());
        text(p, pos2(r.left() + 1.0, r.top() + 84.0), meta, 15.0, white(205), room, FontFamily::Proportional);
    }

    /// All songs, then the albums, in one row that slides when they don't fit; returns the middle of the open one.
    fn album_shelf(&mut self, ui: &mut Ui, whole: Rect, page: &ArtistSongs, photo: Option<&Track>, open: Option<usize>) -> f32 {
        let (cols, fitted) = card_columns(ui.available_width(), COVER, GAP);
        let tiles = page.albums.len() + 1;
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
            for i in 0..tiles {
                let tile = Rect::from_min_size(r.min + vec2(margin + i as f32 * (side + GAP), 0.0), vec2(side, side + 46.0));
                let album = i.checked_sub(1).map(|i| &page.albums[i]);
                let here = open.map_or(0, |i| i + 1) == i;
                if here {
                    caret = tile.center().x;
                    if std::mem::take(&mut self.opened.seek) {
                        ui.scroll_to_rect(tile.expand2(vec2(margin + 8.0, 0.0)), None);
                    }
                }
                let clicked = match album {
                    Some(a) => {
                        let meta = a.year.map_or_else(|| count(a.songs.len(), "song"), |y| y.to_string());
                        self.album_tile(ui, tile, &a.name, &meta, &a.songs[..1], here)
                    }
                    None => {
                        let covers: Vec<Track> = photo.map_or_else(|| page.albums.iter().map(|a| a.songs[0].clone()).collect(), |p| vec![p.clone()]);
                        self.album_tile(ui, tile, "All songs", "A to Z", &covers, here)
                    }
                };
                if clicked {
                    self.opened = Opened { artist: page.as_of.1.clone(), album: album.map(|a| a.name.clone()), since: ui.input(|i| i.time), seek: true };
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

    /// A cover on the shelf; true when it is clicked.
    fn album_tile(&mut self, ui: &mut Ui, r: Rect, name: &str, meta: &str, covers: &[Track], open: bool) -> bool {
        if !ui.is_rect_visible(r) {
            return false;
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
        resp.clicked()
    }

    /// The color behind an open album: its cover's, or the page's for all songs.
    fn album_color(&mut self, cover: Option<&Track>) -> Color32 {
        deep(cover.and_then(|t| self.art.get(t)).map_or(self.aura.accent, |a| a.accent))
    }

    /// The songs of the open album, or all songs, on a band of its color across the page.
    fn open_album(&mut self, ui: &mut Ui, wash: &mut Vec<egui::Shape>, whole: Rect, below: f32, songs: &[Track], album: Option<&Shelved>) {
        let top = ui.cursor().top();
        let content = ui.available_rect_before_wrap();
        // the cover beside the songs, where there is room for both
        let art_side = album.map(|_| (whole.width() * 0.32).min(380.0)).filter(|s| whole.width() - s >= 480.0);
        let width = art_side.map_or(content.width(), |s| whole.right() - s - 56.0 - content.left());
        let row_h = if album.is_some() { COMPACT_H } else { ROW_H };
        let cols = if album.is_some() && songs.len() > 6 && width >= 560.0 { 2 } else { 1 };
        let lines = songs.len().div_ceil(cols);
        let head = 84.0;
        // to the bottom of the window at least
        let height = (head + lines as f32 * row_h + 24.0).max(whole.bottom() - below - top);
        let band = Rect::from_x_y_ranges(whole.x_range(), top..=top + height + below);
        let color = self.album_color(album.map(|_| &songs[0]));
        // the color is strongest at the top; under a long list it settles before the first screen ends
        let (dark, turn) = (lerp(Color32::BLACK, color, 0.4), band.top() + band.height().min(520.0));
        wash.push(sheet(None, Rect::NOTHING, band.with_max_y(turn), |_, y| lerp(color, dark, y)));
        wash.push(egui::Shape::rect_filled(band.with_min_y(turn), 0, dark));
        if let (Some(side), Some(a)) = (art_side, self.art.get_hi(&songs[0]).filter(|_| album.is_some())) {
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
        let here = self.queue.first().map(|t| &t.source) == songs.first().map(|t| &t.source)
            && self.current.as_ref().is_some_and(|c| songs.iter().any(|t| t.source == c.source));
        let btn = Rect::from_min_size(r.min + vec2(0.0, 20.0), Vec2::splat(48.0));
        let play = ui.interact(btn, ui.id().with("play"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let play = play.on_hover_text(if here { "Play or pause" } else { "Play" });
        let hover = ui.ctx().animate_bool_with_time(play.id, play.hovered() || play.has_focus(), 0.15);
        let p = ui.painter();
        p.circle_filled(btn.center(), if play.is_pointer_button_down_on() { 23.0 } else { 24.0 + 1.5 * hover }, TEXT);
        play_glyph(p, btn.center(), 18.0, INK, here && self.playing());
        let name = album.map_or("All songs", |a| &a.name);
        let about = album.and_then(|a| a.year).map(|y| y.to_string()).into_iter().chain([count(songs.len(), "song")]).chain(long(songs));
        let at = btn.right_top() + vec2(14.0, -3.0);
        text(p, at, name, 28.0, TEXT, width - 72.0, semibold());
        text(p, at + vec2(1.0, 35.0), &about.collect::<Vec<_>>().join(" · "), 13.0, TEXT2, width - 72.0, FontFamily::Proportional);
        if play.clicked() {
            if here { self.toggle_play() } else { self.play_list(songs.to_vec(), 0) }
        }

        let names = self.lib.playlist_names();
        let none = HashSet::new();
        let by = self.artist.as_of.1.clone();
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
    fn an_albums_length_in_words() {
        let t = |d| Track { title: String::new(), artist: String::new(), source: Source::YouTube("x".into()), duration: d, art: None, album: None };
        assert_eq!(long(&[t(Some(3000.0)), t(Some(1380.0))]).as_deref(), Some("1 h 13 min"));
        assert_eq!(long(&[t(Some(20.0))]).as_deref(), Some("1 min"));
        assert_eq!(long(&[t(Some(20.0)), t(None)]), None);
    }
}
