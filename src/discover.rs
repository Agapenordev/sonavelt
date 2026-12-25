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
fn cover_track(a: &sources::AlbumPick) -> Option<Track> {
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
pub(crate) struct Group {
    name: String,
    meta: String,
    pub(crate) tracks: Vec<Track>,
    /// A picture in place of the first song's cover: the artist's photo
    pic: Option<Track>,
}

/// Your library by artist. The pages that show it are drawn every frame, so it is kept until the library changes.
#[derive(Default)]
pub(crate) struct Yours {
    as_of: u64,
    songs: Vec<Track>,
    /// How often each name turns up, for `singer`
    known: HashMap<String, usize>,
    artists: Vec<Group>,
}

/// An artist's songs as their page lists them, kept the same way.
#[derive(Default)]
pub(crate) struct ArtistSongs {
    as_of: (u64, String, bool),
    songs: Vec<Track>,
    /// How many are in your library
    owned: usize,
    lines: Vec<Line>,
    /// Whether any are on an album
    albums: bool,
}

/// A line of an artist's page.
#[derive(Debug, PartialEq)]
enum Line {
    /// An album's name, how many songs follow, and the first song of it when it is one of your albums
    Album(String, usize, Option<String>),
    /// A song by its place in the list, and its number
    Song(usize, usize),
}

/// Songs album by album, A to Z, each in the order it plays, then those on none; and the lines that show them.
fn by_album(songs: Vec<Track>, own: &[Group]) -> (Vec<Track>, Vec<Line>) {
    let mut albums: BTreeMap<String, (String, Option<String>, Vec<Track>)> = BTreeMap::new();
    let mut at: HashMap<String, usize> = songs.iter().enumerate().map(|(i, t)| (t.key(), i)).collect();
    let mut taken = HashSet::new();
    for a in own {
        for t in a.tracks.iter().filter(|t| at.remove(&t.key()).is_some_and(|i| taken.insert(i))) {
            let first = a.tracks.first().map(Track::key);
            albums.entry(a.name.to_lowercase()).or_insert_with(|| (a.name.clone(), first, vec![])).2.push(t.clone());
        }
    }
    let mut songs: Vec<Track> = songs.into_iter().enumerate().filter(|(i, _)| !taken.contains(i)).map(|(_, t)| t).collect();
    for t in songs.extract_if(.., |t| t.album.as_ref().is_some_and(|a| !a.trim().is_empty())) {
        let name = t.album.clone().unwrap_or_default();
        albums.entry(name.to_lowercase()).or_insert_with(|| (name, None, vec![])).2.push(t);
    }
    if albums.is_empty() {
        let lines = (0..songs.len()).map(|i| Line::Song(i, i + 1)).collect();
        return (songs, lines);
    }
    let rest = (!songs.is_empty()).then_some(("Other songs".to_owned(), None, songs));
    let (mut all, mut lines) = (vec![], vec![]);
    for (name, first, tracks) in albums.into_values().chain(rest) {
        lines.push(Line::Album(name, tracks.len(), first));
        lines.extend((0..tracks.len()).map(|n| Line::Song(all.len() + n, n + 1)));
        all.extend(tracks);
    }
    (all, lines)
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
            out.push(Group { name: name.clone(), meta, tracks: part.iter().map(|f| f.track.clone()).collect(), pic: None });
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

    /// Songs you haven't got yet, from the picks made for you: a song from each shelf in turn, so no one seed fills the top.
    pub(crate) fn new_songs(&self) -> Vec<Track> {
        let shelves: Vec<&[Track]> = self.home.shelves.iter().chain(&self.home.mixes).map(|s| s.tracks.as_slice()).collect();
        fresh(&shelves, self.your_songs().iter().map(Track::key).collect())
    }

    /// The artists you play most, most first.
    pub(crate) fn top_artists(&self, n: usize) -> Vec<String> {
        let known = singers(&self.your_songs());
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

    pub(crate) fn songs_page(&mut self, ui: &mut Ui) {
        if self.songs.is_empty() {
            self.header(ui, "Songs", "");
            if self.busy.contains("home") {
                ui.add_space(76.0);
                return ghost_cards(ui, 2, false);
            }
            return self.empty_state(ui, empty::Ghost::Notes, "No new songs", &[empty::Go::Search, empty::Go::Import]);
        }
        let from = if self.home.seeded { "picked from what you play" } else { "popular right now" };
        let top = ui.cursor().min;
        self.header(ui, "Songs", &format!("{} new to you, {from}", count(self.songs.len(), "song")));
        // play at the right end of the title's line, so the songs start right under it
        let right = Rect::from_min_max(top, pos2(ui.max_rect().right() - 12.0, ui.cursor().top() - 24.0));
        self.play_buttons(&mut ui.new_child(egui::UiBuilder::new().max_rect(right).layout(egui::Layout::right_to_left(Align::Center))), View::Songs);
        self.list(ui, View::Songs);
    }

    /// Your library by artist, as it is now.
    fn yours(&mut self) -> Rc<Yours> {
        if self.yours.as_of != library::changes() {
            let songs = self.your_songs();
            let known = singers(&songs);
            // only names Deezer knows as artists: channels and uploaders aren't
            let artists = group(&songs, |t| {
                let name = singer(t, &known);
                (!name.trim().is_empty()).then(|| (library::artist_key(&name), name))
            })
            .into_iter()
            .filter_map(|(name, _, tracks)| {
                let (proper, pic) = self.artist_photo(&name)?;
                Some(Group { meta: count(tracks.len(), "song"), name: proper, tracks, pic: Some(pic) })
            })
            .collect();
            self.yours = Rc::new(Yours { as_of: library::changes(), songs, known, artists });
        }
        self.yours.clone()
    }

    /// The songs by the artist with this key: yours first, then the ones found online.
    fn artist_songs(&mut self, key: &str) -> Rc<ArtistSongs> {
        let as_of = (library::changes(), key.to_owned(), self.lib.settings.artist_by_title);
        if self.artist.as_of != as_of {
            let yours = self.yours();
            let mut songs: Vec<Track> = yours.songs.iter().filter(|t| library::artist_key(&singer(t, &yours.known)) == key).cloned().collect();
            let owned = songs.len();
            let mut seen: HashSet<String> = songs.iter().map(Track::key).collect();
            songs.extend(self.artist_tracks.get(key).into_iter().flatten().filter(|t| seen.insert(t.key())).cloned());
            let (mut songs, mut lines) = by_album(songs, &self.local_albums);
            let albums = matches!(lines.first(), Some(Line::Album(..)));
            if albums && as_of.2 {
                songs.sort_by_cached_key(|t| shown(t).0.to_lowercase());
                lines = (0..songs.len()).map(|i| Line::Song(i, i + 1)).collect();
            }
            self.artist = Rc::new(ArtistSongs { as_of, songs, owned, lines, albums });
        }
        self.artist.clone()
    }

    pub(crate) fn artist_page(&mut self, ui: &mut Ui, name: &str) {
        let key = library::artist_key(name);
        let page = self.artist_songs(&key);
        let all = &page.songs;
        let (title, photo) = match self.artist_photo(name) {
            Some((proper, pic)) => (proper, Some(pic)),
            None => (name.to_string(), None),
        };
        // the photo once it has loaded; a letter tile in the meantime would look like a missing picture
        let photo = photo.filter(|p| self.art.get(p).is_some());
        let covers: Vec<Track> = photo.into_iter().chain(all.iter().take(4).cloned()).collect();
        let meta = if self.busy.contains("artist") && all.len() == page.owned {
            format!("{} in your library · Finding more…", page.owned)
        } else {
            count(all.len(), "song")
        };
        self.cover_header(ui, (icon::USER, white(24)), &covers, "Artist", &title, &meta);
        if !all.is_empty() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                if round_play(ui, self.aura.accent, false).on_hover_text("Play").clicked() {
                    self.play_list(all.clone(), 0);
                }
                let mut by_title = self.lib.settings.artist_by_title;
                if page.albums {
                    segmented(ui, &mut by_title, &[(false, "Albums"), (true, "A to Z")]);
                }
                if by_title != self.lib.settings.artist_by_title {
                    self.lib.settings.artist_by_title = by_title;
                    self.lib.save();
                }
            });
        }
        ui.add_space(16.0);
        if all.is_empty() {
            if self.busy.contains("artist") {
                self.searching(ui);
            } else {
                self.empty_state(ui, empty::Ghost::Look, "No songs found", &[]);
            }
            return;
        }
        let names = self.lib.playlist_names();
        let empty_sel = HashSet::new();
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
            selected: &empty_sel,
            reorderable: false,
            offline: self.offline,
        };
        let (mut act, mut open) = (None, None);
        // every line is as high as a song's, so only those on screen are drawn; each artist and order scrolls on its own
        let list = egui::ScrollArea::vertical().id_salt((&page.as_of.1, page.as_of.2)).auto_shrink([false, true]);
        list.show_rows(ui, ROW_H, page.lines.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for line in &page.lines[range] {
                match line {
                    Line::Song(i, n) => act = track_row(ui, all, *i, *n, &row, &mut self.art, &mut None).or(act.take()),
                    Line::Album(name, songs, first) => {
                        if album_line(ui, name, *songs, first.is_some()) {
                            open = first.clone();
                        }
                    }
                }
            }
        });
        if let Some(act) = act {
            self.apply(act, all);
        }
        if let Some(first) = open {
            self.set_view(View::OwnAlbum(first));
        }
    }

    pub(crate) fn artists_page(&mut self, ui: &mut Ui) {
        let yours = self.yours();
        let yours = &yours.artists;
        let ideas: Vec<Group> = self
            .artist_ideas
            .iter()
            .map(|(a, because)| Group { name: a.name.clone(), meta: format!("Like {because}"), tracks: vec![], pic: Some(photo_track(a)) })
            .collect();
        self.header(ui, "Artists", "");
        let since = self.view_since;
        let open = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut open = None;
                home::section(ui, "Your artists", "The artists you play most", rise(ui, since, 0));
                if yours.is_empty() && self.busy.contains("photos") {
                    ghost_cards(ui, 1, true);
                } else if yours.is_empty() {
                    self.empty_state(ui, empty::Ghost::Faces, "No artists", &[empty::Go::Search, empty::Go::Import]);
                } else {
                    open = self.group_grid(ui, yours, true, "").map(|i| yours[i].name.clone());
                }
                if !ideas.is_empty() || self.busy.contains("ideas") {
                    ui.add_space(8.0);
                    home::section(ui, "Artists for you", "Like the ones you play", rise(ui, since, 1));
                    if ideas.is_empty() {
                        ghost_cards(ui, 1, true);
                    } else if let Some(i) = self.group_grid(ui, &ideas, true, "") {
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
        if !self.artist_ideas.is_empty() || self.busy.contains("ideas") || self.busy.contains("photos") {
            return;
        }
        let yours: Vec<(u64, String)> = self.top_artists(40).iter().filter_map(|n| self.artist_photo_info(n)).map(|a| (a.id, a.name)).collect();
        if !yours.is_empty() {
            self.spawn("ideas", move || Msg::ArtistIdeas(sources::related_artists(yours)));
        }
    }

    /// Ask for the photos of every artist on the Artists page that hasn't been looked up yet.
    pub(crate) fn find_artist_photos(&mut self, names: Vec<String>) {
        let missing: Vec<String> = names.into_iter().filter(|n| !self.artist_photos.contains_key(&library::artist_key(n))).collect();
        if !missing.is_empty() && !self.busy.contains("photos") {
            self.spawn("photos", move || Msg::ArtistPhotos(sources::artist_photos(missing)));
        }
    }

    /// Everyone on the Artists page.
    pub(crate) fn artist_names(&self) -> Vec<String> {
        let songs = self.your_songs();
        let known = singers(&songs);
        let mut seen = HashSet::new();
        songs.iter().map(|t| singer(t, &known)).filter(|n| !n.trim().is_empty() && seen.insert(library::artist_key(n))).collect()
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

    /// Asks for the albums of who you play most, when that changed or they're a day old. What's there stays meanwhile.
    pub(crate) fn find_albums(&mut self) {
        let artists = self.top_artists(10);
        let known = self.albums_of.as_ref().is_some_and(|(of, at)| *of == artists && at.elapsed().as_secs() < 86_400);
        if !artists.is_empty() && !known && !self.busy.contains("albums") {
            self.spawn("albums", move || {
                let albums = sources::albums_for(&artists);
                Msg::Albums(artists, albums)
            });
        }
    }

    pub(crate) fn albums_page(&mut self, ui: &mut Ui) {
        let kinds = [
            ("Album", "Albums", "Full albums by the artists you play most"),
            ("EP", "EPs", "Shorter releases"),
            ("Single", "Singles", "One song, or two or three"),
        ];
        let sections: Vec<(&str, &str, Vec<Group>)> = kinds
            .iter()
            .map(|(kind, title, sub)| {
                let groups = self
                    .album_picks
                    .iter()
                    .filter(|a| a.kind == *kind)
                    .map(|a| Group {
                        name: a.title.clone(),
                        meta: if a.year.is_empty() { a.artist.clone() } else { format!("{} · {}", a.artist, a.year) },
                        tracks: a.tracks.clone(),
                        pic: cover_track(a),
                    })
                    .collect();
                (*title, *sub, groups)
            })
            .filter(|(_, _, g): &(&str, &str, Vec<Group>)| !g.is_empty())
            .collect();
        // taken for this frame: the grid needs the rest of the app
        let own = std::mem::take(&mut self.local_albums);
        let all = own.len() + self.album_picks.len();
        let mut by_artist = self.lib.settings.albums_by_artist;
        self.header(ui, "Albums", &if all == 0 { String::new() } else { count(all, "release") });
        let since = self.view_since;
        let open = egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                let mut open = None;
                if !own.is_empty() {
                    let top = ui.cursor().top() + 28.0;
                    home::section(ui, "Your albums", "From your music folder", rise(ui, since, 0));
                    if own.len() > 1 {
                        let line = Rect::from_min_max(pos2(ui.max_rect().left(), top), pos2(ui.max_rect().right() - 12.0, top + 40.0));
                        let right = egui::UiBuilder::new().max_rect(line).layout(egui::Layout::right_to_left(Align::Center));
                        segmented(&mut ui.new_child(right), &mut by_artist, &[(false, "By name"), (true, "By artist")]);
                    }
                    let picked = self.group_grid(ui, &own, false, "");
                    open = picked.and_then(|i| own[i].tracks.first()).map(|t| View::OwnAlbum(t.key()));
                    ui.add_space(8.0);
                }
                if sections.is_empty() && (self.busy.contains("albums") || own.is_empty() && self.busy.contains("local")) {
                    ghost_heading(ui);
                    ghost_cards(ui, 2, false);
                } else if sections.is_empty() && own.is_empty() {
                    self.empty_state(ui, empty::Ghost::Vinyl, "No albums", &[empty::Go::Search]);
                }
                for (i, (title, sub, groups)) in sections.iter().enumerate() {
                    home::section(ui, title, sub, rise(ui, since, i + !own.is_empty() as usize));
                    if let Some(i) = self.group_grid(ui, groups, false, "") {
                        open = Some(View::Album(groups[i].name.clone()));
                    }
                    ui.add_space(8.0);
                }
                ui.add_space(24.0);
                open
            })
            .inner;
        self.local_albums = own;
        if by_artist != self.lib.settings.albums_by_artist {
            self.lib.settings.albums_by_artist = by_artist;
            self.lib.save();
            self.sort_own_albums();
        }
        if let Some(v) = open {
            self.set_view(v);
        }
    }

    /// Your albums A to Z, or by artist and then A to Z.
    pub(crate) fn sort_own_albums(&mut self) {
        let by_artist = self.lib.settings.albums_by_artist;
        self.local_albums.sort_by_cached_key(|a| (if by_artist { library::artist_key(&a.meta) } else { String::new() }, a.name.to_lowercase()));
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
    fn group_grid(&mut self, ui: &mut Ui, groups: &[Group], round: bool, empty: &str) -> Option<usize> {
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
            (Some(c), true) => library::artist_key(&singer(c, &yours.known)),
            _ => String::new(),
        };
        {
            let gap = 20.0;
            let width = ui.available_width() - 12.0;
            let (cols, cw) = card_columns(width, 168.0, gap);
            let rows = groups.len().div_ceil(cols);
            let id = ui.next_auto_id();
            let (area, _) = ui.allocate_exact_size(vec2(width, rows as f32 * (cw + 64.0 + gap)), Sense::hover());
            let accent = self.aura.accent;
            for (i, g) in groups.iter().enumerate() {
                let min = area.min + vec2((i % cols) as f32 * (cw + gap), (i / cols) as f32 * (cw + 64.0 + gap));
                let rect = Rect::from_min_size(min, vec2(cw, cw + 64.0));
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let resp = ui.interact(rect, id.with(i), Sense::click());
                let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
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

/// An album's name above its songs; true when it is clicked to open it.
fn album_line(ui: &mut Ui, name: &str, songs: usize, opens: bool) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), if opens { Sense::click() } else { Sense::hover() });
    let hover = ui.ctx().animate_bool_with_time(resp.id, opens && resp.hovered(), 0.15);
    let p = ui.painter();
    let line = r.bottom() - 18.0;
    p.text(pos2(r.right() - 44.0, line), egui::Align2::RIGHT_CENTER, count(songs, "song"), FontId::proportional(13.0), MUTED);
    let at = pos2(r.left() + 12.0, line - 10.0);
    text(p, at, name, 17.0, TEXT, r.width() - 160.0, semibold());
    if opens {
        p.text(pos2(r.right() - 24.0, line), egui::Align2::CENTER_CENTER, icon::CARET_RIGHT, FontId::proportional(16.0), lerp(MUTED, TEXT, hover));
    }
    opens && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

/// Each shelf's first song, then each one's second, and so on, without the ones in `have` or twice,
/// nor long chart compilations, which are videos, not songs.
fn fresh(shelves: &[&[Track]], mut have: HashSet<String>) -> Vec<Track> {
    let longest = shelves.iter().map(|s| s.len()).max().unwrap_or(0);
    (0..longest)
        .flat_map(|i| shelves.iter().filter_map(move |s| s.get(i)))
        .filter(|t| !t.is_radio() && t.duration.is_none_or(|d| d < 480.0) && have.insert(t.key()))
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
    fn an_artists_songs_go_album_by_album() {
        let song = |title: &str, album: Option<&str>| Track {
            title: title.into(),
            artist: "Ana".into(),
            source: Source::YouTube(title.into()),
            duration: None,
            art: None,
            album: album.map(Into::into),
        };
        let own =
            |name: &str, tracks: &[&str]| Group { name: name.into(), meta: "Ana".into(), tracks: tracks.iter().map(|t| song(t, None)).collect(), pic: None };
        let titles = |v: &[Track]| v.iter().map(|t| t.title.clone()).collect::<Vec<_>>().join(" ");
        // on none: as they come, without a heading
        let (songs, lines) = by_album(vec![song("b", None), song("a", None)], &[own("Other", &["x"])]);
        assert_eq!((titles(&songs).as_str(), lines), ("b a", vec![Line::Song(0, 1), Line::Song(1, 2)]));
        // your albums in the order they play, others by the name the song gives, then the rest
        let have = vec![song("loose", None), song("z2", None), song("m", Some("Moon")), song("z1", None)];
        let (songs, lines) = by_album(have, &[own("Zoo", &["z1", "guest", "z2"])]);
        assert_eq!(titles(&songs), "m z1 z2 loose");
        let head = |name: &str, n, first: Option<&str>| Line::Album(name.into(), n, first.map(|t| song(t, None).key()));
        let want = [
            head("Moon", 1, None),
            Line::Song(0, 1),
            head("Zoo", 2, Some("z1")),
            Line::Song(1, 1),
            Line::Song(2, 2),
            head("Other songs", 1, None),
            Line::Song(3, 1),
        ];
        assert_eq!(lines, want);
    }

    #[test]
    fn new_songs_take_turns_and_skip_what_you_have() {
        let t = |id: &str| Track { title: id.into(), artist: "x".into(), source: Source::YouTube(id.into()), duration: None, art: None, album: None };
        let mix = Track { duration: Some(547.0), ..t("Top 40 this week") };
        let (a, b) = ([t("a1"), t("a2"), t("a3")], [t("b1"), t("a1"), mix, t("b2")]);
        let have = HashSet::from([t("a2").key()]);
        let titles: Vec<String> = fresh(&[&a, &b], have).into_iter().map(|t| t.title).collect();
        assert_eq!(titles, ["a1", "b1", "a3", "b2"]);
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
