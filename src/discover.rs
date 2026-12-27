//! Discover: everything you listen to, as songs, artists and albums.

use super::*;
use std::collections::BTreeMap;

/// Who sings a song, without knowing your other songs.
pub(crate) fn song_artist(t: &Track) -> String {
    singer(t, &HashMap::new())
}

/// Who sings a song: in "Lady Gaga - Applause (slowed)" on someone else's channel, the side of the dash
/// that `known` names more often (so "applause - lady gaga" is Lady Gaga too), else the channel or tag
/// artist. Only the main artist of "A x B" or "A feat. B".
pub(crate) fn singer(t: &Track, known: &HashMap<String, usize>) -> String {
    let (title, artist) = shown(t);
    let seen = |name: &str| known.get(&library::artist_key(main_name(name))).copied().unwrap_or(0);
    let named = match dashed(&title) {
        // "Con Calma - Daddy Yankee & Snow": with neither side known, the side with a credit is the artists
        Some((a, b)) => Some(if seen(b) > seen(a) || (seen(b) == seen(a) && credits(b) && !credits(a)) { b } else { a }),
        // "lady gaga-applause": only when the name before the dash is one you know
        None => title.split_once('-').map(|(a, _)| a.trim()).filter(|a| seen(a) > 0),
    };
    let who = match named {
        Some(a) if matches!(t.source, Source::YouTube(_)) && !a.is_empty() && a.chars().count() <= 40 => a,
        _ => artist.trim(),
    };
    main_name(who).to_string()
}

/// How often each artist turns up in `songs`, before a title's dash or as the channel.
pub(crate) fn singers(songs: &[Track]) -> HashMap<String, usize> {
    let mut known = HashMap::new();
    for t in songs {
        let (title, artist) = shown(t);
        let before = dashed(&title).map(|(a, _)| a);
        for name in before.into_iter().chain([artist.as_str()]) {
            *known.entry(library::artist_key(main_name(name))).or_default() += 1;
        }
    }
    known
}

/// The titles that have it the other way around, "Applause - Lady Gaga" on someone else's channel: nobody goes by the
/// name before the dash, or hardly anyone does next to the one after it. Counts for `singer`, as `fans` has it.
fn turned(songs: &[Track], known: &mut HashMap<String, usize>, fans: impl Fn(&str) -> u64) {
    let channels: HashSet<String> = songs.iter().map(|t| library::artist_key(main_name(&shown(t).1))).collect();
    for t in songs {
        let title = shown(t).0;
        let Some((a, b)) = dashed(&title).map(|(a, b)| (library::artist_key(main_name(a)), library::artist_key(main_name(b)))) else { continue };
        if !channels.contains(&a) && fans(&b) > (fans(&a) * 100).max(50_000) {
            let n = known.get(&a).copied().unwrap_or(0) + 1;
            let b = known.entry(b).or_default();
            *b = n.max(*b);
        }
    }
}

/// Which of these names, in small letters with their keys, a title has in it as whole words.
fn named_in<'a>(title: &str, names: &'a [(String, String)]) -> Option<&'a str> {
    let title = title.to_lowercase();
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let has = |name: &str| title.match_indices(name).any(|(i, _)| edge(title[..i].chars().next_back()) && edge(title[i + name.len()..].chars().next()));
    names.iter().filter(|(name, _)| has(name)).max_by_key(|(name, _)| name.len()).map(|(_, key)| key.as_str())
}

/// The two sides of "A - B (extra)", B without what follows it.
fn dashed(title: &str) -> Option<(&str, &str)> {
    let (a, b) = [" - ", " – ", " — "].iter().find_map(|d| title.split_once(d))?;
    let end = [" // ", " (", " [", " {", " | ", " - ", " – ", " — ", " :"].iter().filter_map(|sep| b.find(sep)).min();
    Some((a.trim(), end.map_or(b, |i| &b[..i]).trim()))
}

/// Whether a name lists more than one artist.
fn credits(who: &str) -> bool {
    let lower = who.to_lowercase();
    [" x ", " & ", ", ", " feat. ", " feat ", " ft. ", " ft ", " vs "].iter().any(|sep| lower.contains(sep))
}

/// "A" of "A x B", "A & B", "A feat. B".
fn main_name(who: &str) -> &str {
    let lower = who.to_lowercase();
    let cut = [" x ", " & ", ", ", " feat. ", " feat ", " ft. ", " ft ", " vs "].iter().filter_map(|sep| lower.find(sep)).min();
    cut.and_then(|i| who.get(..i)).unwrap_or(who).trim()
}

/// An artist's photo as a track the artwork cache can load.
fn photo_track(a: &sources::ArtistInfo) -> Track {
    Track {
        title: a.name.clone(),
        artist: a.name.clone(),
        source: Source::YouTube(format!("artist:{}", a.id)),
        duration: None,
        art: Some(a.photo.clone()),
        album: None,
    }
}

/// A release's cover, as a track the artwork cache can load.
pub(crate) fn cover_track(a: &sources::AlbumPick) -> Option<Track> {
    let url = a.cover.clone()?;
    Some(Track {
        title: a.title.clone(),
        artist: a.artist.clone(),
        source: Source::YouTube(format!("cover:{url}")),
        duration: None,
        art: Some(url),
        album: None,
    })
}

/// One artist or album on a Discover grid.
#[derive(Clone)]
pub(crate) struct Group {
    pub(crate) name: String,
    meta: String,
    /// The year an album came out, by its files
    pub(crate) year: Option<u16>,
    pub(crate) tracks: Vec<Track>,
    /// A picture in place of the first song's cover: the artist's photo
    pic: Option<Track>,
}

#[cfg(test)]
impl Group {
    pub(crate) fn of(name: &str, year: Option<u16>, tracks: Vec<Track>) -> Group {
        Group { name: name.into(), meta: String::new(), year, tracks, pic: None }
    }
}

/// Your library by artist. The pages that show it are drawn every frame, so it is kept until the library changes.
#[derive(Default)]
pub(crate) struct Yours {
    as_of: u64,
    pub(crate) songs: Vec<Track>,
    /// Whose each of the songs is, by the artist's key
    pub(crate) by: Vec<String>,
    artists: Vec<Group>,
}

/// The search on the Artists page.
#[derive(Default)]
pub(crate) struct ArtistSearch {
    typed: String,
    since: f64,
    asked: String,
    /// The words `found` is for
    pub(crate) of: String,
    pub(crate) found: Vec<sources::ArtistInfo>,
}

impl ArtistSearch {
    fn waiting(&self) -> bool {
        self.of != self.typed
    }

    /// Whether these words are still the ones looked for.
    pub(crate) fn asked(&self, words: &str) -> bool {
        self.asked == words
    }
}

/// Group `songs` by `by`, biggest group first, keeping each group's songs in order.
fn group(songs: &[Track], by: impl Fn(&Track) -> Option<(String, String)>) -> Vec<(String, String, Vec<Track>)> {
    let mut order: Vec<String> = vec![];
    let mut groups: HashMap<String, (String, String, Vec<Track>)> = HashMap::new();
    for t in songs {
        let Some((key, name)) = by(t) else { continue };
        let g = groups.entry(key.clone()).or_insert_with(|| {
            order.push(key);
            (name, song_artist(t), vec![])
        });
        g.2.push(t.clone());
    }
    let mut out: Vec<_> = order.into_iter().filter_map(|k| groups.remove(&k)).collect();
    out.sort_by_key(|g| std::cmp::Reverse(g.2.len()));
    out
}

/// The filter beside a page's title, and the button for its order at its right; on a line of their own where the title leaves no room.
fn discover_bar<T: Copy + PartialEq>(ui: &mut Ui, top: egui::Pos2, query: &mut String, hint: &str, order: &mut T, choices: &[(T, &str)]) -> bool {
    let before = *order;
    let narrow = ui.available_width() < 340.0;
    let y = if narrow { ui.cursor().top() } else { top.y };
    let left = if narrow { top.x } else { top.x + 152.0 };
    let line = Rect::from_min_max(pos2(left, y), pos2(ui.max_rect().right() - 12.0, y + 40.0));
    let right = egui::UiBuilder::new().max_rect(line).layout(egui::Layout::right_to_left(Align::Center));
    let mut bar = ui.new_child(right);
    order_button(&mut bar, order, choices);
    let width = if narrow { bar.available_width() } else { bar.available_width().min(220.0) };
    let edited = bar.add(input(query, &format!("{}  {hint}", icon::MAGNIFYING_GLASS), width, 14.0)).changed();
    if narrow {
        ui.add_space(56.0);
    }
    edited || before != *order
}

/// An icon that opens the orders a page can have; they grow out of it.
fn order_button<T: Copy + PartialEq>(ui: &mut Ui, order: &mut T, choices: &[(T, &str)]) {
    let now = choices.iter().find(|c| c.0 == *order).map_or("", |c| c.1);
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("Sort: {now}")));
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let h = ui.ctx().animate_bool_with_time(resp.id, open || resp.hovered() || resp.has_focus(), 0.15);
    let grown = ui.ctx().animate_bool_with_time_and_easing(resp.id.with("open"), open, 0.18, egui::emath::easing::cubic_out);
    ui.painter().rect_filled(r, 8, white(16 + (18.0 * h) as u8));
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon::SORT_ASCENDING, FontId::proportional(18.0), lerp(TEXT2, TEXT, h));
    let menu = egui::Popup::menu(&resp).align(egui::RectAlign::BOTTOM_END).gap(8.0).show(|ui| {
        for &(value, name) in choices {
            if clips::ticked(ui, name, value == *order) {
                *order = value;
            }
        }
    });
    if let Some(menu) = menu {
        let corner = menu.response.rect.right_top().to_vec2();
        let k = 0.8 + 0.2 * grown;
        ui.ctx().transform_layer_shapes(menu.response.layer_id, egui::emath::TSTransform::new(corner * (1.0 - k), k));
    }
    if !open {
        resp.on_hover_text(format!("Sort: {now}"));
    }
}

#[derive(Default)]
pub(crate) struct SongPicks {
    artists: Vec<(String, String)>,
    limit: usize,
    seen: HashSet<String>,
    all: Vec<Track>,
    pub(crate) reset_scroll: bool,
}

const ARTISTS_PER_BATCH: usize = 10;

fn matches_words(words: &[&str], title: &str, artist: &str, album: &str) -> bool {
    if words.is_empty() {
        return true;
    }
    let text = format!("{title} {artist} {album}").to_lowercase();
    words.iter().all(|w| text.contains(w))
}

fn song_results(all: &[Track], filter: &str, order: library::SongOrder) -> Vec<Track> {
    use library::SongOrder;
    let query = filter.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let mut tracks: Vec<_> = all.iter().filter(|t| matches_words(&words, &t.title, &t.artist, t.album.as_deref().unwrap_or(""))).cloned().collect();
    if order != SongOrder::Picks {
        tracks.sort_by_cached_key(|t| {
            let (title, artist) = shown(t);
            let (title, artist) = (title.to_lowercase(), artist.to_lowercase());
            if order == SongOrder::Artist { (artist, title) } else { (title, artist) }
        });
    }
    tracks
}

pub(crate) struct AlbumShelves {
    local: Vec<usize>,
    sections: Vec<(&'static str, &'static str, Vec<Group>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum AlbumOrder {
    Name,
    Artist,
    Newest,
}

impl AlbumOrder {
    fn key(self, title: &str, artist: &str, year: Option<u16>) -> (std::cmp::Reverse<Option<u16>>, String, String) {
        let year = if self == Self::Newest { year } else { None };
        let by = if self == Self::Artist { library::artist_key(artist) } else { String::new() };
        (std::cmp::Reverse(year), by, title.to_lowercase())
    }
}

fn album_shelves(local: &[Group], picks: &[sources::AlbumPick], filter: &str, order: AlbumOrder) -> AlbumShelves {
    let query = filter.to_lowercase();
    let words: Vec<_> = query.split_whitespace().collect();
    let mut own: Vec<_> = (0..local.len())
        .filter(|&i| {
            let a = &local[i];
            matches_words(&words, &a.name, &a.meta, &a.year.map(|y| y.to_string()).unwrap_or_default())
        })
        .collect();
    own.sort_by_cached_key(|&i| order.key(&local[i].name, &local[i].meta, local[i].year));
    let kinds = [
        ("Album", "Albums", "Full albums by the artists you play most"),
        ("EP", "EPs", "Shorter releases"),
        ("Single", "Singles", "One song, or two or three"),
    ];
    let mut sections = Vec::new();
    for (kind, title, sub) in kinds {
        let mut releases: Vec<_> = picks.iter().filter(|a| a.kind == kind && matches_words(&words, &a.title, &a.artist, &a.year)).collect();
        if releases.is_empty() {
            continue;
        }
        releases.sort_by_cached_key(|a| order.key(&a.title, &a.artist, a.year.parse().ok()));
        let groups = releases
            .into_iter()
            .map(|a| Group {
                name: a.title.clone(),
                meta: if a.year.is_empty() { a.artist.clone() } else { format!("{} · {}", a.artist, a.year) },
                year: a.year.parse().ok(),
                tracks: a.tracks.clone(),
                pic: cover_track(a),
            })
            .collect();
        sections.push((title, sub, groups));
    }
    AlbumShelves { local: own, sections }
}

/// The one that starts with this song: two can have the same name.
pub(crate) fn own_album<'a>(albums: &'a [Group], first: &str) -> Option<&'a Group> {
    albums.iter().find(|a| a.tracks.first().is_some_and(|t| t.key() == first))
}

/// The albums among your files, by name.
pub(crate) fn own_albums(files: &[sources::Filed]) -> Vec<Group> {
    let singer = |f: &sources::Filed| library::artist_key(&song_artist(&f.track));
    let mut albums: BTreeMap<_, Vec<&sources::Filed>> = BTreeMap::new();
    for f in files {
        if let Some(name) = &f.album {
            albums.entry((name.to_lowercase(), name, f.by.as_ref().map(|b| library::artist_key(b)), &f.folder)).or_default().push(f);
        }
    }
    let mut out = vec![];
    for ((_, name, by, _), files) in albums {
        // two artists with a first song each have a "Greatest Hits" each; on a compilation every number is there once
        let mut places = HashMap::new();
        let several = by.is_none() && files.iter().any(|f| f.place.1 > 0 && *places.entry(f.place).or_insert_with(|| singer(f)) != singer(f));
        let mut parts: BTreeMap<String, Vec<&sources::Filed>> = BTreeMap::new();
        for f in files {
            parts.entry(if several { singer(f) } else { String::new() }).or_default().push(f);
        }
        for part in parts.into_values() {
            let one = part.iter().all(|f| singer(f) == singer(part[0]));
            let meta = part[0].by.clone().unwrap_or_else(|| if one { song_artist(&part[0].track) } else { "Various artists".into() });
            let year = part.iter().filter_map(|f| f.year).min();
            out.push(Group { name: name.clone(), meta, year, tracks: part.iter().map(|f| f.track.clone()).collect(), pic: None });
        }
    }
    out
}

impl App {
    /// Every song in your library, once: favorites, playlists, downloads, history and your files.
    pub(crate) fn your_songs(&self) -> Vec<Track> {
        let lib = &self.lib;
        let mut seen = HashSet::new();
        lib.favorites
            .iter()
            .chain(lib.playlists.values().flatten())
            .chain(&lib.downloads)
            .chain(&lib.recent)
            .chain(&self.local)
            .filter(|t| !t.is_radio() && seen.insert(t.key()))
            .cloned()
            .collect()
    }

    /// Everything you listened to, also what is no longer in your history: that keeps the last fifty.
    fn heard_songs(&self) -> Vec<Track> {
        let mut songs = self.your_songs();
        let seen: HashSet<String> = songs.iter().map(Track::key).collect();
        let before = self.heard.iter().filter(|(key, _)| self.lib.plays.contains_key(*key) && !seen.contains(*key));
        let mut before: Vec<&Track> = before.filter_map(|(_, t)| t.as_ref()).collect();
        before.sort_by_cached_key(|t| (std::cmp::Reverse(self.lib.plays[&t.key()]), t.key()));
        songs.extend(before.into_iter().cloned());
        songs
    }

    /// Asks what the songs were that you played before the ones in your history: of those only the ids are kept.
    pub(crate) fn find_heard(&mut self) {
        let seen: HashSet<String> = self.your_songs().iter().map(Track::key).collect();
        let mut ids: Vec<(&String, &u32)> = self.lib.plays.iter().filter(|(k, _)| k.starts_with("y:") && !seen.contains(*k)).collect();
        if self.busy.contains("heard") || ids.iter().all(|(k, _)| self.heard.contains_key(*k)) {
            return;
        }
        ids.sort_by_key(|(k, n)| (std::cmp::Reverse(**n), *k));
        let ids: Vec<String> = ids.into_iter().take(1000).map(|(k, _)| k[2..].to_owned()).collect();
        self.spawn("heard", move || Msg::PlayedBefore(sources::heard(ids)));
    }

    /// `singers`, with the titles that have the artist last.
    fn known_singers(&self, songs: &[Track]) -> HashMap<String, usize> {
        let mut known = singers(songs);
        turned(songs, &mut known, |key| self.artist_photos.get(key).and_then(|a| a.as_ref()).map_or(0, |a| a.fans));
        known
    }

    /// An artist's key by the name they go by: "LanaDelReyVEVO" is Lana Del Rey.
    pub(crate) fn proper_key(&self, name: &str) -> String {
        self.artist_photo_info(name).map_or_else(|| library::artist_key(name), |a| library::artist_key(&a.name))
    }

    /// Home's picks first, then more from artists you play and the ones Home found for you.
    pub(crate) fn find_songs(&mut self) {
        let yours = self.your_songs();
        let mut names = HashSet::new();
        let shelves = self.home.shelves.iter().chain(&self.home.mixes);
        let suggested = shelves.clone().flat_map(|s| &s.tracks).filter(|t| !t.is_radio() && !self.lib.dismissed(t)).map(song_artist);
        let artists = self
            .top_artists(&yours, 100)
            .into_iter()
            .chain(suggested)
            .filter_map(|name| {
                let key = library::artist_key(&name);
                (!key.is_empty() && names.insert(key.clone())).then_some((key, name))
            })
            .take(100)
            .collect();
        let mut seen = HashSet::new();
        for t in &yours {
            seen.insert(t.key());
            seen.insert(recommend::song(t));
        }
        let shelves: Vec<_> = shelves.map(|s| s.tracks.as_slice()).collect();
        let all = fresh(&shelves, &mut seen, &self.lib);
        let limit = self.song_picks.limit.max(ARTISTS_PER_BATCH);
        self.song_picks = SongPicks { artists, limit, seen, all, reset_scroll: true };
        self.more_songs(None);
    }

    pub(crate) fn more_songs(&mut self, arrived: Option<&str>) {
        let picks = &mut self.song_picks;
        let artists = picks.artists.iter().take(picks.limit);
        let shelves: Vec<_> =
            artists.clone().filter(|(key, _)| arrived.is_none_or(|a| a == key)).filter_map(|(key, _)| self.artist_tracks.get(key).map(Vec::as_slice)).collect();
        // Append as the answers arrive so a card never moves under the pointer in the default order.
        let before = picks.all.len();
        picks.all.extend(fresh(&shelves, &mut picks.seen, &self.lib));
        let order = self.lib.settings.song_order;
        if arrived.is_some() && order == library::SongOrder::Picks {
            self.songs.extend(song_results(&picks.all[before..], &self.filter, order));
        } else if arrived.is_none() || picks.all.len() != before {
            self.songs = song_results(&picks.all, &self.filter, order);
        }
        if self.offline || sources::refused_lately() {
            return;
        }
        let loading = artists.clone().filter(|(key, _)| self.finding.contains(key)).count();
        let next: Vec<_> = artists
            .filter(|(key, _)| !self.finding.contains(key) && !self.artist_tracks.contains_key(key))
            .take(2usize.saturating_sub(loading))
            .map(|(_, name)| name.clone())
            .collect();
        for name in next {
            self.find_artist_tracks(&name);
        }
    }

    /// The artists you play most, most first.
    fn top_artists(&self, songs: &[Track], n: usize) -> Vec<String> {
        let known = self.known_singers(songs);
        let mut plays: HashMap<String, (String, usize)> = HashMap::new();
        for t in self.lib.recent.iter().chain(&self.lib.favorites).chain(self.lib.playlists.values().flatten()).filter(|t| !t.is_radio()) {
            let name = singer(t, &known);
            // a channel or uploader, as far as Deezer knows
            let not_artist = matches!(self.artist_photos.get(&library::artist_key(&name)), Some(None));
            if !name.trim().is_empty() && !not_artist {
                plays.entry(library::artist_key(&name)).or_insert((name, 0)).1 += 1;
            }
        }
        let mut list: Vec<(String, usize)> = plays.into_values().collect();
        list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        list.into_iter().take(n).map(|(name, _)| name).collect()
    }

    /// An album's songs: from your files when you have it there, else all that are on it, not only the ones you played.
    pub(crate) fn album_songs(&self, name: &str) -> Vec<Track> {
        match self.album_picks.iter().find(|a| a.title == name) {
            Some(a) => {
                let own = self.local_albums.iter().find(|o| o.name == name && library::artist_key(&o.meta) == library::artist_key(&a.artist));
                own.map_or_else(|| a.tracks.clone(), |o| o.tracks.clone())
            }
            None => self.your_songs().into_iter().filter(|t| t.album.as_deref() == Some(name)).collect(),
        }
    }

    fn loading_songs(&self) -> bool {
        self.busy.contains("home") || self.song_picks.artists.iter().take(self.song_picks.limit).any(|(key, _)| self.finding.contains(key))
    }

    pub(crate) fn next_songs(&mut self) {
        if self.song_picks.limit < self.song_picks.artists.len() && !self.loading_songs() && !self.offline && !sources::refused_lately() {
            self.song_picks.limit += ARTISTS_PER_BATCH;
            self.more_songs(None);
        }
    }

    pub(crate) fn songs_page(&mut self, ui: &mut Ui) {
        use library::SongOrder;
        ui.add_space(20.0);
        let top = ui.cursor().min;
        self.header(ui, "Songs", "");
        ui.add_space(16.0);
        let mut order = self.lib.settings.song_order;
        let choices = [(SongOrder::Picks, "For you"), (SongOrder::Title, "By title"), (SongOrder::Artist, "By artist")];
        if discover_bar(ui, top, &mut self.filter, "Filter songs", &mut order, &choices) {
            self.song_picks.reset_scroll = true;
            if order != self.lib.settings.song_order {
                self.lib.settings.song_order = order;
                self.lib.save();
            }
            self.songs = song_results(&self.song_picks.all, &self.filter, order);
        }
        if self.songs.is_empty() {
            if self.loading_songs() {
                return ghost_cards(ui, 2, false);
            }
            if !self.filter.trim().is_empty() {
                return self.empty_state(ui, empty::Ghost::Look, "No songs found", &[]);
            }
            return self.empty_state(ui, empty::Ghost::Notes, "No new songs", &[empty::Go::Search, empty::Go::Import]);
        }
        self.list(ui, View::Songs);
    }

    /// Your library by artist, as it is now.
    pub(crate) fn yours(&mut self) -> Rc<Yours> {
        if self.yours.as_of != library::changes() {
            let songs = self.heard_songs();
            let known = self.known_singers(&songs);
            // a short name is also a word in other titles
            let famous = self.artist_photos.values().flatten().filter(|a| a.fans >= 100_000 && a.name.chars().count() >= 6);
            let famous: Vec<(String, String)> = famous.map(|a| (a.name.to_lowercase(), library::artist_key(&a.name))).collect();
            let by: Vec<String> = songs
                .iter()
                .map(|t| {
                    let name = singer(t, &known);
                    // an uploader's "summertime sadness lana del rey slowed"
                    let uploader = matches!(self.artist_photos.get(&library::artist_key(&name)), Some(None));
                    let said = if uploader { named_in(&t.title, &famous) } else { None };
                    said.map_or_else(|| self.proper_key(&name), str::to_owned)
                })
                .collect();
            let whose: HashMap<String, &String> = songs.iter().map(Track::key).zip(&by).collect();
            // only names Deezer knows as artists: channels and uploaders aren't
            let artists = group(&songs, |t| Some((whose[&t.key()].clone(), whose[&t.key()].clone())))
                .into_iter()
                .filter_map(|(key, _, tracks)| {
                    let (proper, pic) = self.artist_photo(&key)?;
                    Some(Group { meta: String::new(), name: proper, year: None, tracks, pic: Some(pic) })
                })
                .collect();
            self.yours = Rc::new(Yours { as_of: library::changes(), songs, by, artists });
        }
        self.yours.clone()
    }

    pub(crate) fn artists_page(&mut self, ui: &mut Ui) {
        let yours = self.yours();
        ui.add_space(20.0);
        let top = ui.cursor().min;
        self.header(ui, "Artists", "");
        let mut by_name = self.lib.settings.artists_by_name;
        discover_bar(ui, top, &mut self.filter, "Search artists", &mut by_name, &[(false, "Most songs"), (true, "A to Z")]);
        if by_name != self.lib.settings.artists_by_name {
            self.lib.settings.artists_by_name = by_name;
            self.lib.save();
        }
        let words = self.filter.trim().to_lowercase();
        self.search_artists(ui, &words);
        let fits = |g: &Group| words.is_empty() || g.name.to_lowercase().contains(&words);
        let mut yours: Vec<&Group> = yours.artists.iter().filter(|g| fits(g)).collect();
        if by_name {
            yours.sort_by_cached_key(|g| g.name.to_lowercase());
        }
        let idea = |a: &sources::ArtistInfo, meta: String| Group { name: a.name.clone(), meta, year: None, tracks: vec![], pic: Some(photo_track(a)) };
        let ideas: Vec<Group> = self.artist_ideas.iter().map(|(a, because)| idea(a, format!("Like {because}"))).filter(fits).collect();
        if !words.is_empty() {
            let have: HashSet<String> = yours.iter().copied().chain(&ideas).map(|g| library::artist_key(&g.name)).collect();
            let more = self.artist_search.found.iter().filter(|a| !have.contains(&library::artist_key(&a.name)));
            let more: Vec<Group> = more.map(|a| idea(a, String::new())).collect();
            return self.artists_found(ui, &words, &yours, &[ideas, more].concat());
        }
        let since = self.view_since;
        let open = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut open = None;
                home::section(ui, "Your artists", "From the songs you keep and play", rise(ui, since, 0));
                if yours.is_empty() && self.busy.contains("photos") {
                    ghost_cards(ui, 1, true);
                } else if yours.is_empty() {
                    self.empty_state(ui, empty::Ghost::Faces, "No artists", &[empty::Go::Search, empty::Go::Import]);
                } else {
                    open = self.group_grid(ui, &yours, true, "").map(|i| yours[i].name.clone());
                }
                if !ideas.is_empty() || self.busy.contains("ideas") {
                    ui.add_space(8.0);
                    home::section(ui, "Artists for you", "Like the ones you play", rise(ui, since, 1));
                    if ideas.is_empty() {
                        ghost_cards(ui, 1, true);
                    } else if let Some(i) = self.group_grid(ui, &ideas.iter().collect::<Vec<_>>(), true, "") {
                        open = Some(ideas[i].name.clone());
                    }
                }
                ui.add_space(24.0);
                open
            })
            .inner;
        if let Some(name) = open {
            self.set_view(View::Artist(name));
        }
    }

    /// Look up artists like yours, once the photos say which of the names you play are artists.
    pub(crate) fn find_artist_ideas(&mut self) {
        if !self.artist_ideas.is_empty() || self.busy.contains("ideas") {
            return;
        }
        let yours: Vec<(u64, String)> =
            self.top_artists(&self.your_songs(), 40).iter().filter_map(|n| self.artist_photo_info(n)).map(|a| (a.id, a.name)).collect();
        if !yours.is_empty() {
            self.spawn("ideas", move || Msg::ArtistIdeas(sources::related_artists(yours)));
        }
    }

    /// Ask for the photos of every artist on the Artists page that hasn't been looked up yet.
    pub(crate) fn find_artist_photos(&mut self, names: Vec<String>) {
        if self.busy.contains("photos") {
            return;
        }
        // each only once in a visit: one that couldn't be asked about is still missing after it
        let missing = names.into_iter().filter(|n| !self.artist_photos.contains_key(&library::artist_key(n)));
        let missing: Vec<String> = missing.filter(|n| self.photos_asked.insert(library::artist_key(n))).collect();
        if !missing.is_empty() {
            self.spawn("photos", move || {
                let (found, later) = sources::artist_photos(missing);
                Msg::ArtistPhotos(found, later)
            });
        }
    }

    /// The search on the Artists page: everyone else by that name, once you stop typing.
    fn search_artists(&mut self, ui: &Ui, words: &str) {
        let (now, s) = (ui.input(|i| i.time), &mut self.artist_search);
        if s.typed != words {
            (s.typed, s.since) = (words.to_owned(), now);
            s.found.clear();
        }
        if words.is_empty() || s.asked == words {
            return;
        }
        let left = s.since + 0.3 - now;
        if left > 0.0 {
            return ui.ctx().request_repaint_after(Duration::from_secs_f64(left));
        }
        s.asked = words.to_owned();
        let words = words.to_owned();
        self.spawn("find artists", move || {
            let found = sources::find_artists(&words);
            Msg::ArtistsFound(words, found)
        });
    }

    /// The Artists page while you search: yours, then others.
    fn artists_found(&mut self, ui: &mut Ui, words: &str, yours: &[&Group], others: &[Group]) {
        let waiting = self.artist_search.waiting();
        let open = egui::ScrollArea::vertical().id_salt("found").auto_shrink(false).show(ui, |ui| {
            let mut open = None;
            if !yours.is_empty() {
                home::section(ui, "Your artists", "", 1.0);
                open = self.group_grid(ui, yours, true, "").map(|i| yours[i].name.clone());
                ui.add_space(8.0);
            }
            if !others.is_empty() {
                if !yours.is_empty() {
                    home::section(ui, "More artists", "", 1.0);
                }
                open = self.group_grid(ui, &others.iter().collect::<Vec<_>>(), true, "").map(|i| others[i].name.clone()).or(open);
            } else if waiting {
                if !yours.is_empty() {
                    ghost_heading(ui);
                }
                ghost_cards(ui, 1, true);
            } else if yours.is_empty() {
                self.empty_state(ui, empty::Ghost::Look, &format!("No artists called {words}"), &[]);
            }
            ui.add_space(24.0);
            open
        });
        if let Some(name) = open.inner {
            let key = library::artist_key(&name);
            // so the page has the photo and the name as they write it
            if let Some(a) = self.artist_search.found.iter().find(|a| a.name == name) {
                self.artist_photos.entry(key).or_insert(None).get_or_insert_with(|| a.clone());
            }
            self.set_view(View::Artist(name));
        }
    }

    /// Everyone on the Artists page, and who else a title may name: "Applause - Lady Gaga" is no song of Applause's.
    pub(crate) fn artist_names(&self) -> Vec<String> {
        let songs = self.heard_songs();
        let known = self.known_singers(&songs);
        let mut seen = HashSet::new();
        let mut names = vec![];
        for t in &songs {
            names.push(singer(t, &known));
            let title = shown(t).0;
            // the other side is only asked for when the first is hardly known, and then outweighs it or not
            if let Some((a, b)) = dashed(&title)
                && self.artist_photos.get(&library::artist_key(main_name(a))).is_some_and(|a| a.as_ref().is_none_or(|a| a.fans < 100_000))
            {
                names.push(main_name(b).to_owned());
            }
        }
        let mut times: HashMap<String, usize> = HashMap::new();
        names.iter().for_each(|n| *times.entry(library::artist_key(n)).or_default() += 1);
        names.retain(|n| !n.trim().is_empty() && seen.insert(library::artist_key(n)));
        // in the page's order, so it fills in from the top
        names.sort_by_key(|n| std::cmp::Reverse(times[&library::artist_key(n)]));
        names
    }

    /// The artist's name as they write it and their photo, as a track the artwork cache can load.
    pub(crate) fn artist_photo(&self, name: &str) -> Option<(String, Track)> {
        let a = self.artist_photo_info(name)?;
        Some((a.name.clone(), photo_track(&a)))
    }

    pub(crate) fn artist_photo_info(&self, name: &str) -> Option<sources::ArtistInfo> {
        self.artist_photos.get(&library::artist_key(name))?.clone()
    }

    /// Looks up the songs of the release on screen, when they aren't known yet.
    pub(crate) fn find_album_songs(&mut self) {
        let View::Album(name) = &self.view else { return };
        let release = self.album_picks.iter().find(|a| &a.title == name && a.tracks.is_empty());
        if let Some(a) = release.filter(|_| self.songs.is_empty() && !self.busy.contains("album")) {
            let album = a.clone();
            self.spawn("album", move || Msg::AlbumTracks(album.title.clone(), sources::album_tracks(&album)));
        }
    }

    /// Asks for the albums of who you play, when that changed or they're a day old. What's there stays meanwhile. Until
    /// the page is opened it's only the ones you play most.
    pub(crate) fn find_albums(&mut self) {
        let artists = self.top_artists(&self.your_songs(), if matches!(self.view, View::Albums | View::Album(_)) { 100 } else { 10 });
        let known = self.albums_of.as_ref().is_some_and(|(of, at)| *of == artists && at.elapsed().as_secs() < 86_400);
        if !artists.is_empty() && !known && !self.busy.contains("albums") {
            self.spawn("albums", move || {
                let (albums, more) = sources::albums_for(&artists);
                Msg::Albums(artists, albums, more)
            });
        }
    }

    pub(crate) fn albums_page(&mut self, ui: &mut Ui) {
        ui.add_space(20.0);
        let top = ui.cursor().min;
        self.header(ui, "Albums", "");
        let settings = &mut self.lib.settings;
        let mut order = if settings.albums_newest {
            AlbumOrder::Newest
        } else if settings.albums_by_artist {
            AlbumOrder::Artist
        } else {
            AlbumOrder::Name
        };
        let before = order;
        let choices = [(AlbumOrder::Name, "By name"), (AlbumOrder::Artist, "By artist"), (AlbumOrder::Newest, "Newest")];
        let changed = discover_bar(ui, top, &mut self.filter, "Filter albums", &mut order, &choices);
        if order != before {
            settings.albums_by_artist = order == AlbumOrder::Artist;
            settings.albums_newest = order == AlbumOrder::Newest;
            self.lib.save();
        }
        let mut scroll = egui::ScrollArea::vertical().auto_shrink(false);
        if changed {
            self.album_shelves = None;
            scroll = scroll.vertical_scroll_offset(0.0);
        }
        let shelves = self.album_shelves.take().unwrap_or_else(|| album_shelves(&self.local_albums, &self.album_picks, &self.filter, order));
        let sections = &shelves.sections;
        let local = std::mem::take(&mut self.local_albums);
        let own: Vec<_> = shelves.local.iter().map(|&i| &local[i]).collect();
        let since = self.view_since;
        let open = scroll
            .show(ui, |ui| {
                let mut open = None;
                if !own.is_empty() {
                    home::section(
                        ui,
                        "Your albums",
                        if subsonic::connected() { "From your music folder and server" } else { "From your music folder" },
                        rise(ui, since, 0),
                    );
                    let picked = self.group_grid(ui, &own, false, "");
                    open = picked.and_then(|i| own[i].tracks.first()).map(|t| View::OwnAlbum(t.key()));
                    ui.add_space(8.0);
                }
                if sections.is_empty() && (self.busy.contains("albums") || own.is_empty() && self.busy.contains("local")) {
                    ghost_heading(ui);
                    ghost_cards(ui, 2, false);
                } else if sections.is_empty() && own.is_empty() {
                    if self.filter.trim().is_empty() {
                        self.empty_state(ui, empty::Ghost::Vinyl, "No albums", &[empty::Go::Search]);
                    } else {
                        self.empty_state(ui, empty::Ghost::Look, "No albums found", &[]);
                    }
                }
                for (i, (title, sub, groups)) in sections.iter().enumerate() {
                    home::section(ui, title, sub, rise(ui, since, i + !own.is_empty() as usize));
                    if let Some(i) = self.group_grid(ui, &groups.iter().collect::<Vec<_>>(), false, "") {
                        open = Some(View::Album(groups[i].name.clone()));
                    }
                    ui.add_space(8.0);
                }
                ui.add_space(24.0);
                open
            })
            .inner;
        self.local_albums = local;
        self.album_shelves = Some(shelves);
        if let Some(v) = open {
            self.set_view(v);
        }
    }

    pub(crate) fn own_album_page(&mut self, ui: &mut Ui, first: &str) {
        let Some((name, artist)) = own_album(&self.local_albums, first).map(|a| (a.name.clone(), a.meta.clone())) else { return };
        let cover: Vec<Track> = self.songs.iter().take(1).cloned().collect();
        let meta = format!("{artist} · {}", count(self.songs.len(), "song"));
        self.cover_header(ui, (icon::VINYL_RECORD, white(24)), &cover, "Album", &name, &meta);
        ui.horizontal(|ui| {
            self.play_buttons(ui, View::OwnAlbum(first.to_owned()));
            filter_box(ui, &mut self.filter);
        });
        ui.add_space(20.0);
        self.list(ui, View::OwnAlbum(first.to_owned()));
    }

    pub(crate) fn album_page(&mut self, ui: &mut Ui, name: &str) {
        let release = self.album_picks.iter().find(|a| a.title == name).cloned();
        let covers: Vec<Track> = release.as_ref().and_then(cover_track).into_iter().chain(self.songs.iter().take(1).cloned()).take(1).collect();
        let artist = release.as_ref().map(|a| a.artist.clone()).or_else(|| self.songs.first().map(song_artist)).unwrap_or_default();
        let kind = release.as_ref().map_or("Album", |a| a.kind.as_str());
        let meta = if self.songs.is_empty() { artist } else { format!("{artist} · {}", count(self.songs.len(), "song")) };
        self.cover_header(ui, (icon::VINYL_RECORD, white(24)), &covers, kind, name, &meta);
        if self.songs.is_empty() && release.is_some() {
            if self.busy.contains("album") {
                ui.add_space(64.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                ghost_rows(ui, 8);
            } else if let Some(why) = self.album_problem.clone() {
                if empty::trouble(ui, &why, self.aura.accent, self.lib.settings.motion) {
                    self.album_problem = None;
                    self.find_album_songs();
                }
            } else {
                self.empty_state(ui, empty::Ghost::Look, "Couldn't find this one on YouTube Music", &[]);
            }
            return;
        }
        ui.horizontal(|ui| {
            self.play_buttons(ui, View::Album(name.to_string()));
            if release.is_some() {
                self.keep_button(ui, name, &self.songs.clone());
            }
            filter_box(ui, &mut self.filter);
        });
        ui.add_space(20.0);
        self.list(ui, View::Album(name.to_string()));
    }

    /// Artists (round) or albums (square) as a grid of cards; returns the place of the one clicked.
    fn group_grid(&mut self, ui: &mut Ui, groups: &[&Group], round: bool, empty: &str) -> Option<usize> {
        if groups.is_empty() {
            if !empty.is_empty() {
                ui.label(RichText::new(empty).size(15.0).color(MUTED));
            }
            return None;
        }
        let mut open = None;
        let mut play = None;
        let yours = self.yours();
        let playing = match (&self.current, round) {
            (Some(c), true) => {
                let i = yours.songs.iter().position(|t| t.source == c.source);
                i.map_or_else(|| self.proper_key(&song_artist(c)), |i| yours.by[i].clone())
            }
            _ => String::new(),
        };
        {
            let gap = 20.0;
            let under = if groups.iter().all(|g| g.meta.is_empty()) { 44.0 } else { 64.0 };
            let width = ui.available_width() - 12.0;
            let (cols, cw) = card_columns(width, 168.0, gap);
            let rows = groups.len().div_ceil(cols);
            let id = ui.next_auto_id();
            let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (cw + under + gap)), Sense::hover());
            let accent = self.aura.accent;
            for (i, g) in groups.iter().enumerate() {
                let min = area.min + vec2((i % cols) as f32 * (cw + gap), (i / cols) as f32 * (cw + under + gap));
                let rect = Rect::from_min_size(min, vec2(cw, cw + under));
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let resp = ui.interact(rect, id.with(i), Sense::click());
                let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
                if round && hover >= 1.0 {
                    self.expect_artist(&g.name);
                }
                let img = Rect::from_min_size(rect.min, Vec2::splat(cw)).translate(vec2(0.0, -4.0 * hover));
                let radius = if round { (cw / 2.0).min(255.0) as u8 } else { 10 };
                // the photo once it has loaded, the first song's cover until then
                // the photo, or its place while it loads; a song's cover only when there is no photo to be had
                let Some(shown) = g.pic.as_ref().filter(|t| g.tracks.is_empty() || !self.art.failed(t)).or(g.tracks.first()) else { continue };
                let p = ui.painter();
                art_img(p, &mut self.art, shown, img, radius);
                let btn = img.right_bottom() - vec2(28.0, 28.0) + vec2(0.0, 6.0 * (1.0 - hover));
                if hover > 0.0 {
                    p.rect_filled(img, radius, black((50.0 * hover) as u8));
                }
                // suggested artists have no songs here yet: their page finds them
                if hover > 0.0 && !g.tracks.is_empty() {
                    p.circle_filled(btn, 20.0, black((150.0 * hover) as u8));
                    p.circle_stroke(btn, 20.0, Stroke::new(1.0, white((40.0 * hover) as u8)));
                    play_glyph(p, btn, 20.0, TEXT.gamma_multiply(hover), false);
                }
                let align = if round { cw / 2.0 } else { 2.0 };
                for (line, y, size, color, family) in [(&g.name, 12.0, 15.0, TEXT, semibold()), (&g.meta, 33.0, 13.0, TEXT2, FontFamily::Proportional)] {
                    let mut job = egui::text::LayoutJob::single_section(line.clone(), egui::TextFormat::simple(FontId::new(size, family), color));
                    job.wrap = egui::text::TextWrapping::truncate_at_width(cw - 4.0);
                    let galley = p.layout_job(job);
                    let x = if round { rect.left() + align - galley.size().x / 2.0 } else { rect.left() + align };
                    p.galley(pos2(x, rect.top() + cw + y), galley, color);
                }
                if round && !playing.is_empty() && playing == library::artist_key(&g.name) {
                    p.circle_stroke(img.center(), cw / 2.0 - 1.0, Stroke::new(2.0, accent));
                }
                if resp.clicked() {
                    let on_btn = ui.input(|i| i.pointer.interact_pos()).is_some_and(|q| q.distance(btn) < 22.0);
                    if on_btn && !g.tracks.is_empty() { play = Some(i) } else { open = Some(i) }
                }
            }
        }
        if let Some(i) = play {
            self.play_list(groups[i].tracks.clone(), 0);
        }
        open
    }
}

/// Each shelf's first song, then each one's second, and so on, without the ones in `have` or twice,
/// nor long chart compilations, which are videos, not songs.
fn fresh(shelves: &[&[Track]], have: &mut HashSet<String>, lib: &Library) -> Vec<Track> {
    let longest = shelves.iter().map(|s| s.len()).max().unwrap_or(0);
    (0..longest)
        .flat_map(|i| shelves.iter().filter_map(move |s| s.get(i)))
        .filter(|t| !t.is_radio() && t.duration.is_none_or(|d| d < 480.0) && have.insert(t.key()) && !lib.dismissed(t) && have.insert(recommend::song(t)))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn your_files_make_albums() {
        let f = |artist: &str, album: &str, n: u32| sources::Filed {
            track: Track {
                title: n.to_string(),
                artist: artist.into(),
                source: Source::Local(format!("{artist}{album}{n}").into()),
                duration: None,
                art: None,
                album: None,
            },
            album: Some(album.into()),
            by: None,
            folder: None,
            place: (0, n),
            year: None,
        };
        let made = |files: &[sources::Filed]| own_albums(files).into_iter().map(|g| (g.name, g.meta, g.tracks.len())).collect::<Vec<_>>();
        let is = |name: &str, meta: &str, n: usize| (name.to_owned(), meta.to_owned(), n);
        // by name, a compilation as one, and none for a song that is on no album
        let loose = sources::Filed { album: None, ..f("Bo", "", 1) };
        let files = [f("Ana", "blue", 1), f("Ana", "blue", 2), f("Ana", "Air", 1), f("Bo", "Air", 2), loose];
        assert_eq!(made(&files), [is("Air", "Various artists", 2), is("blue", "Ana", 2)]);
        // the same name twice
        let hits = [f("Ana", "Hits", 1), f("Bo", "Hits", 1), f("Ana feat. Bo", "Hits", 2), f("Bo", "Hits", 2)];
        assert_eq!(made(&hits), [is("Hits", "Ana", 2), is("Hits", "Bo", 2)]);
        // the file says whose it is
        let by = |by: &str, f| sources::Filed { by: Some(by.into()), ..f };
        let said = [by("DJ Cy", f("Ana", "Mix", 1)), by("DJ Cy", f("Bo", "Mix", 1)), by("Dee", f("Dee", "Mix", 0))];
        assert_eq!(made(&said), [is("Mix", "Dee", 1), is("Mix", "DJ Cy", 2)]);
        // folders of the same name
        let folder = |at: &str, f| sources::Filed { folder: Some(at.into()), ..f };
        let live = [folder("/a/Live", f("Ana", "Live", 0)), folder("/b/Live", f("Bo", "Live", 0))];
        assert_eq!(made(&live), [is("Live", "Ana", 1), is("Live", "Bo", 1)]);
    }

    #[test]
    fn a_title_with_the_artist_last_is_theirs() {
        let yt = |title: &str, by: &str| Track {
            title: title.into(),
            artist: by.into(),
            source: Source::YouTube(title.into()),
            duration: None,
            art: None,
            album: None,
        };
        let songs = [yt("Applause - Lady Gaga (slowed)", "uploads"), yt("Timecop1983 - Cruise", "retro"), yt("Lana Del Rey - Radio", "LanaDelReyVEVO")];
        let mut known = singers(&songs);
        turned(&songs, &mut known, |key| match key {
            "lady gaga" => 9_000_000,
            "applause" | "timecop1983" | "cruise" => 9_000,
            "radio" => 90_000,
            "lana del rey" => 5_000_000,
            _ => 0,
        });
        let whose: Vec<String> = songs.iter().map(|t| singer(t, &known)).collect();
        assert_eq!(whose, ["Lady Gaga", "Timecop1983", "Lana Del Rey"]);
    }

    #[test]
    fn an_artist_named_in_a_title() {
        let names = [("lana del rey", "lana del rey"), ("del rey", "del rey")].map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(named_in("Summertime sadness LANA DEL REY slowed", &names), Some("lana del rey"));
        assert_eq!(named_in("Lana Del Reys", &names), None);
    }

    #[test]
    fn songs_filter_across_fields_and_sort_by_the_names_on_the_cards() {
        use library::SongOrder;
        let track = |title: &str, artist: &str| Track {
            title: title.into(),
            artist: artist.into(),
            source: Source::YouTube(title.into()),
            duration: None,
            art: None,
            album: Some("Ocean".into()),
        };
        let songs = [track("Rain", "Blue"), track("Zed - Air (Official Video)", "ZedVEVO"), track("Day", "Amber")];
        let titles = |q, by| song_results(&songs, q, by).into_iter().map(|t| t.title).collect::<Vec<_>>();
        assert_eq!(titles("  BLUE  ocean ", SongOrder::Picks), ["Rain"]);
        assert_eq!(titles("", SongOrder::Title), ["Zed - Air (Official Video)", "Day", "Rain"]);
        assert_eq!(titles("", SongOrder::Artist), ["Day", "Rain", "Zed - Air (Official Video)"]);
        assert_eq!(titles("", SongOrder::Picks), ["Rain", "Zed - Air (Official Video)", "Day"]);
        assert!(titles("missing", SongOrder::Picks).is_empty());
    }

    #[test]
    fn albums_filter_each_section_and_keep_the_right_local_album() {
        let local = [Group::of("Zinc", Some(2018), vec![]), Group::of("Air", None, vec![]), Group::of("Ash", Some(2021), vec![])];
        let release = |kind: &str, title: &str, artist: &str, year: &str| sources::AlbumPick {
            kind: kind.into(),
            title: title.into(),
            artist: artist.into(),
            year: year.into(),
            tracks: vec![],
            cover: None,
            id: 0,
        };
        let online = [
            release("Album", "Amber", "Zed", "2016"),
            release("Album", "Snow", "Birch", "2024"),
            release("EP", "Tea", "Birch", "2023"),
            release("Single", "Rose", "Birch", "2024"),
        ];
        let shelves = |query, order| album_shelves(&local, &online, query, order);
        assert_eq!(shelves("", AlbumOrder::Newest).local, [2, 0, 1]);
        assert_eq!(shelves("ash 2021", AlbumOrder::Name).local, [2]);
        assert_eq!(shelves("", AlbumOrder::Name).sections[0].2[0].name, "Amber");
        for by in [AlbumOrder::Newest, AlbumOrder::Artist] {
            assert_eq!(shelves("", by).sections[0].2[0].name, "Snow");
        }
        let found = shelves("2024 birCH", AlbumOrder::Name);
        assert!(found.local.is_empty());
        assert_eq!(found.sections.iter().map(|s| s.0).collect::<Vec<_>>(), ["Albums", "Singles"]);
        assert_eq!(found.sections[0].2.len(), 1);
        assert!(shelves("missing", AlbumOrder::Name).sections.is_empty());
    }

    #[test]
    fn new_songs_take_turns_and_skip_what_you_have() {
        let t = |id: &str| Track { title: id.into(), artist: "x".into(), source: Source::YouTube(id.into()), duration: None, art: None, album: None };
        let mix = Track { duration: Some(547.0), ..t("Top 40 this week") };
        let (a, b) = ([t("a1"), t("a2"), t("a3")], [t("b1"), t("a1"), mix, t("b2")]);
        let mut have = HashSet::from([t("a2").key()]);
        let titles: Vec<String> = fresh(&[&a, &b], &mut have, &Library::default()).into_iter().map(|t| t.title).collect();
        assert_eq!(titles, ["a1", "b1", "a3", "b2"]);
        let mut lib = Library::default();
        lib.hide(&t("hidden"));
        let more = [Track { title: "a1 (Official Audio)".into(), ..t("other") }, t("hidden"), t("b3")];
        assert_eq!(fresh(&[&more], &mut have, &lib), [t("b3")]);
    }

    #[test]
    fn groups_keep_song_order_and_put_the_biggest_first() {
        let t = |title: &str, artist: &str| Track {
            title: title.into(),
            artist: artist.into(),
            source: Source::YouTube(title.into()),
            duration: None,
            art: None,
            album: None,
        };
        let songs = [t("a", "One"), t("b", "Two"), t("c", "Two"), t("d", "")];
        let g = group(&songs, |t| (!t.artist.is_empty()).then(|| (t.artist.to_lowercase(), t.artist.clone())));
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].0, "Two");
        assert_eq!(g[0].2.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(g[1].0, "One");
    }

    #[test]
    fn the_singer_comes_before_the_dash_even_on_someone_elses_channel() {
        let yt = |title: &str, channel: &str| Track {
            title: title.into(),
            artist: channel.into(),
            source: Source::YouTube("x".into()),
            duration: None,
            art: None,
            album: None,
        };
        assert_eq!(song_artist(&yt("Lady Gaga - Applause (slowed + reverb)", "veil")), "Lady Gaga");
        assert_eq!(song_artist(&yt("Daft Punk - Get Lucky ft. Pharrell Williams", "Daft Punk")), "Daft Punk");
        assert_eq!(song_artist(&yt("Kordhell x Scarlxrd - Live Another Day", "Kordhell")), "Kordhell");
        assert_eq!(song_artist(&yt("Midnight City", "M83VEVO")), "M83VEVO");
        assert_eq!(song_artist(&yt("Runaway", "AURORA - Topic")), "AURORA");
    }

    #[test]
    fn the_singer_is_the_side_of_the_dash_you_know() {
        let yt = |title: &str, channel: &str| Track {
            title: title.into(),
            artist: channel.into(),
            source: Source::YouTube("x".into()),
            duration: None,
            art: None,
            album: None,
        };
        let songs = [
            yt("Lady Gaga - Applause (slowed + reverb)", "veil"),
            yt("lady gaga - applause // slowed + reverb", "darkedxz"),
            yt("poker face - lady gaga ( slowed + reverb )", "v e i l"),
            yt("lady gaga-applause (slowed +reverb)", "aqua.noir7"),
            yt("Timecop1983 - On the Run", "Timecop1983"),
            yt("Ocean Drive - Night Ride", "someone"),
        ];
        let known = singers(&songs);
        let names: Vec<String> = songs.iter().map(|t| singer(t, &known).to_lowercase()).collect();
        assert_eq!(names, ["lady gaga", "lady gaga", "lady gaga", "lady gaga", "timecop1983", "ocean drive"]);
        assert_eq!(singer(&yt("Jay-Z Empire State", "JAY-Z"), &known), "JAY-Z");
        assert_eq!(singer(&yt("Con Calma - Daddy Yankee & Snow (Lyrics)", "Musical Reality"), &known), "Daddy Yankee");
    }
}
