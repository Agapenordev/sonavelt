// Discover's pages: your artists and ones like them, new songs picked for you, albums by the artists you
// play, and an artist's and an album's own page. Laid out for a phone; port of discover.rs's views.
package app.sonavelt

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** One artist or album on a Discover grid. */
class Group(val name: String, val meta: String, val tracks: List<Track>, val pic: Track?)

@Composable
fun DiscoverPage(app: AppState) = Page { width ->
    item {
        TabHeader(app, "Discover")
        Row(Modifier.padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for (t in DiscoverTab.entries) Chip(t.name, app.discoverTab == t) { app.discover(t) }
        }
    }
    when (app.discoverTab) {
        DiscoverTab.Artists -> artists(app, width)
        DiscoverTab.Songs -> songs(app, width)
        DiscoverTab.Albums -> albums(app, width)
    }
}

private fun LazyListScope.artists(app: AppState, width: Dp) {
    val songs = app.yourSongs()
    val known = app.knownSingers()
    // only names Deezer knows as artists: channels and uploaders aren't
    val yours = group(songs) { t -> singer(t, known).takeIf { it.isNotBlank() }?.let { artistKey(it) to it } }.mapNotNull { (name, tracks) ->
        app.artistPhoto(name)?.let { a -> Group(a.name, "", tracks, a.photoTrack()) }
    }.let { all -> if (app.lib.settings.artistsByName) all.sortedBy { it.name.lowercase() } else all }
    val ideas = app.artistIdeas.map { (a, because) -> Group(a.name, "Like $because", emptyList(), a.photoTrack()) }
    item {
        SectionTitle("Your artists", "The artists you play most")
        if (yours.size > 1) Box(Modifier.padding(bottom = 16.dp)) {
            Segmented(app.lib.settings.artistsByName, listOf(false to "Most played", true to "A to Z")) { on -> app.updateSettings { it.copy(artistsByName = on) } }
        }
    }
    when {
        yours.isEmpty() && "photos" in app.busy -> item { Loading(round = true) }
        yours.isEmpty() -> item { EmptyState(app, Ghost.Faces, "No artists", listOf(Go.Search, Go.Import)) }
        else -> groupGrid(app, yours, true, width)
    }
    if (ideas.isNotEmpty() || "ideas" in app.busy) {
        item { SectionTitle("Artists for you", "Like the ones you play") }
        if (ideas.isEmpty()) item { Loading(1, round = true) } else groupGrid(app, ideas, true, width)
    }
}

private fun LazyListScope.songs(app: AppState, width: Dp) {
    val list = app.newSongs()
    if (list.isEmpty()) {
        if ("home" in app.busy) item { Loading() }
        else item { EmptyState(app, Ghost.Notes, "No new songs", listOf(Go.Search, Go.Import)) }
        return
    }
    // covers in a grid, like the desktop's Songs page
    item { Spacer(Modifier.height(12.dp)) }
    cardGrid(app, list, View.Discover, false, width)
}

private fun LazyListScope.albums(app: AppState, width: Dp) {
    val sections = listOf(
        Triple("Album", "Albums", "Full albums by the artists you play most"),
        Triple("EP", "EPs", "Shorter releases"),
        Triple("Single", "Singles", "One song, or two or three"),
    ).map { (kind, title, sub) ->
        Triple(title, sub, app.albumPicks.filter { it.kind == kind }.map { a -> Group(a.title, if (a.year.isEmpty()) a.artist else "${a.artist} · ${a.year}", a.tracks, a.coverTrack()) })
    }.filter { it.third.isNotEmpty() }
    when {
        sections.isEmpty() && "albums" in app.busy -> item { Loading() }
        sections.isEmpty() -> item { EmptyState(app, Ghost.Vinyl, "No albums", listOf(Go.Search)) }
    }
    for ((title, sub, groups) in sections) {
        item { SectionTitle(title, sub) }
        groupGrid(app, groups, false, width)
    }
}

/** Artists (round) or albums (square) as a grid of cards; a tap opens one. */
private fun LazyListScope.groupGrid(app: AppState, groups: List<Group>, round: Boolean, width: Dp) {
    val gap = 16.dp
    val (cols, cw) = cardColumns(width, 150.dp, gap)
    items(groups.chunked(cols)) { row ->
        Row(Modifier.padding(bottom = 20.dp), horizontalArrangement = Arrangement.spacedBy(gap)) {
            row.forEach { g -> GroupCard(app, g, round, Modifier.width(cw)) }
        }
    }
}

@Composable
private fun GroupCard(app: AppState, g: Group, round: Boolean, modifier: Modifier) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    val playing = round && app.current?.let { artistKey(singer(it)) == artistKey(g.name) } == true
    Column(modifier.tap(src) { app.go(if (round) View.Artist(g.name) else View.Album(g.name)) }, horizontalAlignment = if (round) Alignment.CenterHorizontally else Alignment.Start) {
        Box(Modifier.fillMaxWidth().aspectRatio(1f).scale(1f - 0.03f * h)) {
            // the photo or cover; a song's own cover only when there is no picture to be had
            val shown = g.pic?.takeIf { g.tracks.isEmpty() || !ArtCache.failed(it) } ?: g.tracks.firstOrNull()
            shown?.let { ArtImage(it, 10, Modifier.fillMaxSize(), ArtCache.CARD, round) }
            if (h > 0f) Box(Modifier.fillMaxSize().clip(if (round) CircleShape else RoundedCornerShape(10.dp)).background(black((50 * h).toInt())))
            if (playing) Box(Modifier.fillMaxSize().border(2.dp, app.accent, CircleShape))
        }
        Spacer(Modifier.height(10.dp))
        T(g.name, 15, TEXT, SemiBold)
        if (g.meta.isNotEmpty()) T(g.meta, 13, TEXT2)
    }
}

@Composable
fun SectionTitle(title: String, sub: String? = null) = Column(Modifier.padding(top = 24.dp, bottom = 14.dp)) {
    T(title, 28, TEXT, Serif)
    sub?.let { T(it, 13, MUTED) }
}

@Composable
fun ArtistPage(app: AppState, name: String) {
    val key = artistKey(name)
    val yours = app.yourSongs()
    val known = app.knownSingers()
    // looked through again only when your library changes, not each time the page is drawn
    val owned = remember(yours, key) { yours.filter { artistKey(singer(it, known)) == key } }
    val online = app.artistTracks[key].orEmpty()
    val all = remember(owned, online) { (owned + online).distinctBy { it.key } }
    val photo = app.artistPhoto(name)
    val finding = "artist" in app.busy && online.isEmpty()
    val meta = if (finding) "Finding more" else count(all.size, "song")
    Page {
        item {
            CoverHeader(app, listOfNotNull(photo?.photoTrack()) + all.take(if (photo == null) 4 else 0), "Artist", photo?.name ?: name, meta, round = photo != null)
            if (all.isNotEmpty()) PlayButtons(app, { all })
        }
        if (all.isEmpty()) item { if (finding) LoadingRows() else EmptyState(app, Ghost.Look, "No songs found") }
        trackRows(app, all, View.Artist(name))
    }
}

@Composable
fun AlbumPage(app: AppState, name: String) {
    val release = app.albumPicks.firstOrNull { it.title == name }
    val songs = app.albumSongs(name)
    val covers = listOfNotNull(release?.coverTrack() ?: songs.firstOrNull())
    val artist = release?.artist ?: songs.firstOrNull()?.let { singer(it) }.orEmpty()
    Page {
        item {
            CoverHeader(app, covers, release?.kind ?: "Album", name, if (songs.isEmpty()) artist else "$artist · ${count(songs.size, "song")}")
            if (songs.isNotEmpty()) PlayButtons(app, { songs }) {
                if (release != null) HeartBtn(name in app.lib.playlists, 22) { app.keep(name, songs) }
                DownloadBtn(app, songs)
            }
        }
        if (songs.isEmpty() && release != null) item {
            val why = app.albumProblem?.takeIf { it.first == name }?.second
            when {
                "album $name" in app.busy -> LoadingRows()
                why != null -> Trouble(app, why) { app.findAlbumSongs(name) }
                else -> EmptyState(app, Ghost.Look, "Couldn't find this one on YouTube Music")
            }
        }
        trackRows(app, songs, View.Album(name))
    }
}
