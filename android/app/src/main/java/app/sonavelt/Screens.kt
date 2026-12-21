// The pages: Home, YouTube, Radio, Library and its lists, playlists, mixes, Heard on radio and
// Settings. Same content and copy as the desktop views, laid out for a phone.
package app.sonavelt

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.view.WindowManager.LayoutParams.FLAG_SECURE
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.zIndex
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.os.PersistableBundle
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp
import com.google.zxing.BarcodeFormat
import com.google.zxing.EncodeHintType
import com.google.zxing.qrcode.QRCodeWriter
import com.google.zxing.qrcode.decoder.ErrorCorrectionLevel
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import kotlinx.coroutines.delay

@Composable
fun Spinner(size: Dp = 20.dp, color: Color = TEXT2) {
    val t by produceState(0f) { while (true) withFrameNanos { value = it / 1e9f } }
    Canvas(Modifier.size(size)) { drawArc(color, t * 300f, 270f, false, style = Stroke(2.dp.toPx())) }
}

/** A scrolling page under the status bar; `width` lets grids pick their column count. */
@Composable
fun Page(content: LazyListScope.(width: Dp) -> Unit) {
    val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val w = maxWidth - 40.dp
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = top + 20.dp, bottom = 24.dp)) { content(w) }
    }
}

/** How many cards of about `target` width fit, and their exact width. */
fun cardColumns(width: Dp, target: Dp, gap: Dp): Pair<Int, Dp> {
    val cols = ((width + gap) / (target + gap)).toInt().coerceAtLeast(1)
    return cols to (width - gap * (cols - 1)) / cols
}

fun LazyListScope.trackRows(app: AppState, list: List<Track>, view: View, removable: Boolean = false, suggested: Boolean = false) {
    val f = app.filter.lowercase()
    val idx = sortIdx(list, list.indices.filter { f.isEmpty() || "${list[it].title} ${list[it].artist}".lowercase().contains(f) }, app.sort)
    // sorted or filtered: the rows play in the order you see them
    val rows = if (app.sort != null || idx.size != list.size) idx.map(list::get) else list
    val at = if (rows === list) idx else rows.indices.toList()
    items(at, key = { "$it:${rows[it].src}" }) { i ->
        TrackRow(app, rows, i, view, app.current?.src == rows[i].src, removable, suggested)
    }
}

fun LazyListScope.cardGrid(app: AppState, list: List<Track>, view: View, wide: Boolean, width: Dp) {
    val gap = 16.dp
    val (cols, cw) = cardColumns(width, if (wide) 248.dp else 150.dp, gap)
    items(list.indices.chunked(cols)) { row ->
        Row(Modifier.padding(bottom = 20.dp), horizontalArrangement = Arrangement.spacedBy(gap)) {
            row.forEach { i -> TrackCard(app, list, i, view, wide, Modifier.width(cw)) }
        }
    }
}

/** A collection's round Play, then Shuffle, then whatever else it offers. */
@Composable
fun PlayButtons(app: AppState, list: () -> List<Track>, extra: @Composable () -> Unit = {}) {
    Row(Modifier.padding(bottom = 16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        RoundPlay(app) { app.playList(list(), 0) }
        IconBtn(Ic.SHUFFLE, null, 44.dp, 22) { app.shufflePlay(list()) }
        extra()
    }
}

@Composable
fun FilterBox(app: AppState) {
    Input(app.filter, "Filter", { app.filter = it }, Modifier.fillMaxWidth().padding(bottom = 12.dp), 15, ime = ImeAction.Done)
    // a tap sorts, a second one reverses, a third goes back to the list's own order
    Row(Modifier.padding(bottom = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        for ((by, label) in listOf(Sort.Title to "Title", Sort.Artist to "Artist", Sort.Time to "Length")) {
            val on = app.sort?.first == by
            Chip(if (on) label + if (app.sort!!.second) " ↓" else " ↑" else label, on) {
                app.sort = when {
                    !on -> by to false
                    app.sort!!.second -> null
                    else -> by to true
                }
            }
        }
    }
}

// ---------- Home ----------

@Composable
fun HomePage(app: AppState) {
    val lib = app.lib
    val home = app.home
    var shelves = home.shelves
    if (lib.recent.isNotEmpty()) {
        // live, not cached: always your latest plays, right after the top picks
        shelves = shelves.toMutableList().apply { add(minOf(1, size), Shelf("Jump back in", "What you played lately", lib.recent.take(12))) }
    }
    // feedback applies at once, before the next rebuild
    shelves = shelves.map { s -> s.copy(tracks = s.tracks.filter { !lib.dismissed(it) }) }
    val mixesAt = minOf(2, shelves.size)
    Page { width ->
        item {
            Row(verticalAlignment = Alignment.Top) {
                Box(Modifier.weight(1f)) { Header("Home") }
                if ("home" in app.busy) Box(Modifier.padding(10.dp)) { Spinner() } else IconBtn(Ic.ARROWS_CLOCKWISE) { app.refreshHome() }
                TopButtons(app)
            }
        }
        item { QuickTiles(app, width) }
        shelves.forEachIndexed { n, shelf ->
            if (n == mixesAt) item { MixShelf(app) }
            if (shelf.tracks.isNotEmpty()) item(key = "shelf$n${shelf.title}") { ShelfRow(app, shelf) }
        }
        if (mixesAt == shelves.size) item { MixShelf(app) }
        if (home.shelves.isEmpty() && "home" in app.busy) item { Loading() }
        if (home.shelves.isEmpty() && "home" !in app.busy && lib.recent.isEmpty()) item {
            EmptyState(app, Ghost.Records, "Nothing here yet", "Play a few songs and this page fills with picks made from them", listOf(Go.Search, Go.Radio))
        }
    }
}

@Composable
fun ShelfRow(app: AppState, shelf: Shelf) {
    SectionTitle(shelf.title, shelf.subtitle.ifEmpty { null })
    LazyRow(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        items(shelf.tracks.size) { i ->
            TrackCard(app, shelf.tracks, i, View.Home, false, Modifier.width(150.dp), why = app.home.why[shelf.tracks[i].key], suggested = true)
        }
    }
}

/** Playlists made for you, as cards with a cover of their first four songs; a tap opens one. */
@Composable
fun MixShelf(app: AppState) {
    val mixes = app.home.mixes
    if (mixes.isEmpty()) return
    SectionTitle("Playlists for you", "Made from what you play, to keep or play")
    LazyRow(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
        items(mixes.size) { i ->
            val mix = mixes[i]
            Column(Modifier.width(150.dp).tap { app.go(View.Mix(i)) }) {
                Collage(mix.tracks)
                Spacer(Modifier.height(10.dp))
                T(mix.title, 15, TEXT, SemiBold)
                T("${mix.tracks.size} songs", 13, TEXT2)
            }
        }
    }
}

/** A square cover of a list's first four songs; under four, the first one's cover alone. */
@Composable
fun Collage(tracks: List<Track>) = if (tracks.size < 4) ArtImage(tracks[0], 8, Modifier.fillMaxWidth().aspectRatio(1f)) else Column(Modifier.fillMaxWidth().aspectRatio(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
    for (r in 0..1) Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        for (c in 0..1) tracks.getOrNull(r * 2 + c)?.let { ArtImage(it, 8, Modifier.weight(1f).fillMaxSize()) } ?: Spacer(Modifier.weight(1f))
    }
}

/** Spotify-style quick picks: favorites, playlists and recent plays as wide tiles. */
@Composable
fun QuickTiles(app: AppState, width: Dp) {
    val lib = app.lib
    val tiles = mutableListOf<Any>()
    if (lib.favorites.isNotEmpty()) tiles += "fav"
    tiles.addAll(lib.playlists.filter { it.value.isNotEmpty() }.keys.take(3).map { View.Playlist(it) })
    tiles.addAll(lib.recent.filter { !lib.dismissed(it) }.take(6 - tiles.size))
    if (tiles.isEmpty()) return
    val gap = 10.dp
    val tw = (width - gap) / 2
    Column(Modifier.padding(bottom = 4.dp), verticalArrangement = Arrangement.spacedBy(gap)) {
        tiles.chunked(2).forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(gap)) {
                row.forEach { tile ->
                    val src = remember { MutableInteractionSource() }
                    val h = pressed(src)
                    // the play button plays; the rest of a tile opens it, like Spotify
                    val (label, play, open) = when (tile) {
                        is View.Playlist -> Triple(tile.name, { app.playList(lib.playlists[tile.name].orEmpty().toList(), 0) }, { app.go(tile) })
                        is Track -> Triple(shown(tile).first, { app.playNow(tile) }, { app.playNow(tile) })
                        else -> Triple("Favorites", { app.playList(lib.favorites.toList(), 0) }, { app.go(View.Favorites) })
                    }
                    Row(
                        Modifier.width(tw).height(56.dp).clip(RoundedCornerShape(10.dp)).background(white((18 + 14 * h).toInt())).tap(src, onClick = open),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        when (tile) {
                            is View.Playlist -> lib.playlistCovers(tile.name).firstOrNull()?.let { ArtImage(it, 0, Modifier.size(56.dp)) } ?: FallbackCover(tile.name, tile.name, 0, Modifier.size(56.dp))
                            is Track -> ArtImage(tile, 0, Modifier.size(56.dp))
                            else -> Box(Modifier.size(56.dp).background(FAVORITES_TILE), contentAlignment = Alignment.Center) { FillIcon(Ic.HEART, 22, TEXT) }
                        }
                        T(label, 14, TEXT, SemiBold, lines = 2, modifier = Modifier.weight(1f).padding(horizontal = 10.dp))
                        if (tile !is Track) Box(Modifier.padding(end = 10.dp).size(30.dp).clip(CircleShape).background(app.accent).tap(onClick = play), contentAlignment = Alignment.Center) {
                            Icon(Ic.PLAY, 14, INK)
                        }
                    }
                }
            }
        }
    }
}

// ---------- YouTube and Radio ----------

@Composable
fun YouTubePage(app: AppState) {
  val focus = androidx.compose.ui.platform.LocalFocusManager.current
  // searching puts the keyboard away, so the results show
  fun go(q: String = app.ytQuery) { focus.clearFocus(); app.search(q) }
  Page { width ->
    item { TabHeader(app, "Search") }
    item {
        Row(Modifier.mark(app, "search"), verticalAlignment = Alignment.CenterVertically) {
            Input(app.ytQuery, "Songs, stations and your files", { app.ytQuery = it }, Modifier.weight(1f), 17) { go() }
            if (listOf("yt", "import", "stations").any { it in app.busy }) Box(Modifier.padding(start = 12.dp)) { Spinner() }
        }
        // a pasted playlist link: keep it as a Sonavelt playlist
        val url = app.ytQuery.trim()
        if ((spotifyLink(url) != null || url.startsWith("http") && "list=" in url) && "import" !in app.busy) {
            Box(Modifier.padding(top = 12.dp)) { Pill("Save as playlist", white(26), TEXT, Ic.PLAYLIST) { focus.clearFocus(); app.importLink(url) } }
        }
        Spacer(Modifier.height(20.dp))
    }
    if (app.ytQuery.isBlank()) {
        searchStart(app, width) { go(it) }
        return@Page
    }
    if (spotifyLink(app.ytQuery.trim()) != null) return@Page
    item {
        Row(Modifier.padding(bottom = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((tab, label, n) in listOf(Triple(SearchTab.Songs, "Songs", app.yt.size), Triple(SearchTab.Stations, "Stations", app.stations.size), Triple(SearchTab.Library, "Your library", app.found.size))) {
                Chip(if (n > 0) "$label  $n" else label, app.searchTab == tab) { app.searchTab = tab }
            }
        }
    }
    when (app.searchTab) {
        SearchTab.Songs -> if (app.yt.isEmpty() && "yt" in app.busy) item { Loading() } else cardGrid(app, app.yt, View.YouTube, true, width)
        SearchTab.Stations -> if (app.stations.isEmpty() && "stations" !in app.busy) item { Empty("No stations match") } else cardGrid(app, app.stations, View.Radio, false, width)
        SearchTab.Library -> if (app.found.isEmpty()) item { Empty("Nothing in your library matches") } else trackRows(app, app.found, View.YouTube)
    }
  }
}

/** Search before a query: genres until your first search, then your recent searches and what you played last. */
private fun LazyListScope.searchStart(app: AppState, width: Dp, go: (String) -> Unit) {
    val searches = app.lib.searches.toList()
    if (searches.isEmpty()) {
        item { T("Browse by genre", 22, TEXT, SemiBold, modifier = Modifier.padding(bottom = 12.dp)) }
        val gap = 12.dp
        val (cols, w) = cardColumns(width, 160.dp, gap)
        items(GENRES.sortedBy { genreName(it) }.chunked(cols)) { row ->
            Row(Modifier.padding(bottom = gap), horizontalArrangement = Arrangement.spacedBy(gap)) { row.forEach { g -> GenreTile(g, Modifier.width(w)) { go(g) } } }
        }
        return
    }
    item {
        Row(Modifier.padding(bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            T("Recent searches", 18, TEXT, SemiBold, modifier = Modifier.weight(1f))
            T("Clear", 14, TEXT2, modifier = Modifier.tap { app.clearSearches() }.padding(8.dp))
        }
    }
    items(searches) { q ->
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f)) { NavItem(Ic.CLOCK_COUNTER_CLOCKWISE, q) { go(q) } }
            IconBtn(Ic.X, size = 36.dp, iconSize = 15) { app.forgetSearch(q) }
        }
    }
    val recent = app.lib.recent.filter { !it.isRadio }.take(8)
    if (recent.isNotEmpty()) {
        item { T("Recently played", 18, TEXT, SemiBold, modifier = Modifier.padding(top = 24.dp, bottom = 8.dp)) }
        items(recent.size) { i -> TrackRow(app, recent, i, View.YouTube, app.current?.src == recent[i].src, false) }
    }
}

/** A genre as a tile: its name, and its mark tilted into the corner, cut off by the edge. */
@Composable
private fun GenreTile(tag: String, modifier: Modifier, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Box(modifier.height(88.dp).clip(RoundedCornerShape(12.dp)).background(white((14 + 10 * h).toInt())).tap(src, onClick = onClick)) {
        T(genreName(tag), 17, TEXT, SemiBold, modifier = Modifier.padding(start = 14.dp, top = 12.dp))
        Icon(genreIcon(tag), 56, white((60 + 50 * h).toInt()), Modifier.align(Alignment.BottomEnd).offset(x = 8.dp, y = 10.dp).graphicsLayer { rotationZ = 17f - 8f * h })
    }
}

fun genreIcon(tag: String) = when (tag) {
    "afrobeat" -> Ic.GLOBE_HEMISPHERE_EAST
    "ambient" -> Ic.CLOUD
    "chillout" -> Ic.COFFEE
    "classical" -> Ic.PIANO_KEYS
    "hiphop" -> Ic.MICROPHONE_STAGE
    "house" -> Ic.DISCO_BALL
    "jazz" -> Ic.MUSIC_NOTES
    "kpop" -> Ic.HEART
    "lofi" -> Ic.CASSETTE_TAPE
    "metal" -> Ic.SKULL
    "reggae" -> Ic.TREE_PALM
    "rock" -> Ic.GUITAR
    "synthwave" -> Ic.SUN_HORIZON
    "techno" -> Ic.WAVEFORM
    else -> Ic.MUSIC_NOTE
}

/** The tag as people write it: "hiphop" searches, "Hip-hop" shows. */
fun genreName(g: String) = mapOf("lofi" to "Lo-fi", "hiphop" to "Hip-hop", "kpop" to "K-pop", "chillout" to "Chill-out")[g] ?: g.replaceFirstChar { it.uppercase() }

@Composable
fun RadioPage(app: AppState) = Page { width ->
    val blocked = app.lib.feedback.hiddenGenres
    val list = app.radios.filter { t -> blocked.none { inGenre(t, it) } }
    item { TabHeader(app, "Radio") }
    item {
        // one swipeable row that runs past the page margins to the screen edges
        LazyRow(
            Modifier.layout { m, c ->
                val bleed = 20.dp.roundToPx()
                val p = m.measure(c.copy(minWidth = c.maxWidth + 2 * bleed, maxWidth = c.maxWidth + 2 * bleed))
                layout(c.maxWidth, p.height) { p.place(-bleed, 0) }
            },
            contentPadding = PaddingValues(horizontal = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item { Chip("Our picks", app.radioLabel == "Our picks") { app.curated() } }
            item { Chip("Most loved", app.radioLabel == "Most loved") { app.searchRadio("", false, "Most loved") } }
            items(GENRES) { g -> Chip(genreName(g), app.radioLabel == g) { app.searchRadio(g, true, g) } }
        }
        Row(Modifier.padding(top = 12.dp, bottom = 24.dp), verticalAlignment = Alignment.CenterVertically) {
            Input(app.radioQuery, "Station", { app.radioQuery = it }, Modifier.weight(1f), 15) {
                val q = app.radioQuery.trim()
                if (q.isNotEmpty()) app.searchRadio(q, false, "“$q”")
            }
            if ("radio" in app.busy) Box(Modifier.padding(start = 12.dp)) { Spinner() }
        }
    }
    if (list.isEmpty()) item { Empty("Nothing here yet") } else cardGrid(app, list, View.Radio, false, width)
}

// ---------- Library ----------

@Composable
fun NavItem(glyph: String, label: String, count: Int? = null, dot: Color? = null, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Row(
        Modifier.fillMaxWidth().height(48.dp).clip(RoundedCornerShape(12.dp)).background(white((13 * h).toInt())).tap(src, onClick = onClick).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(glyph, 19, lerp(TEXT2, TEXT, h))
        T(label, 16, lerp(TEXT2, TEXT, h), modifier = Modifier.weight(1f).padding(start = 14.dp))
        when {
            dot != null -> Box(Modifier.size(8.dp).clip(CircleShape).background(dot))
            count != null && count > 0 -> T("$count", 11, MUTED, Mono)
        }
    }
}

@Composable
private fun Section(s: String) = T(s, 12, MUTED, modifier = Modifier.padding(top = 20.dp, bottom = 6.dp, start = 12.dp))

@Composable
fun LibraryPage(app: AppState) {
    val playlists = app.lib.playlists
    Page {
        item {
            Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(bottom = 16.dp)) {
                LogoMark(Modifier.size(32.dp))
                T("Sonavelt", 28, TEXT, SemiBold, modifier = Modifier.weight(1f).padding(start = 10.dp))
                TopButtons(app)
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) { Section("Playlists") }
                IconBtn(Ic.PLUS) { app.adding = true }
            }
            LazyRow(Modifier.padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                // an import fills in here, first, while its songs are looked up
                app.importing?.let { job -> item(key = "importing") { ImportCard(job) } }
                items(playlists.keys.toList(), key = { it }) { n ->
                    val songs = playlists[n].orEmpty()
                    val covers = app.lib.playlistCovers(n)
                    Column(Modifier.width(140.dp).tap { app.go(View.Playlist(n)) }) {
                        if (covers.isEmpty()) Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(8.dp)).background(white(13)), contentAlignment = Alignment.Center) { Icon(Ic.PLAYLIST, 32, MUTED) }
                        else Collage(covers)
                        Spacer(Modifier.height(8.dp))
                        T(n, 15, TEXT, SemiBold)
                        T(count(songs.size, "song"), 13, TEXT2)
                    }
                }
                item {
                    Column(Modifier.width(140.dp).tap { app.adding = true }) {
                        Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(8.dp)).border(1.dp, HAIR, RoundedCornerShape(8.dp)), contentAlignment = Alignment.Center) { Icon(Ic.PLUS, 36, TEXT2) }
                        Spacer(Modifier.height(8.dp))
                        T("New or import", 15, TEXT, SemiBold)
                    }
                }
            }
            Section("Library")
            NavItem(Ic.FOLDER_SIMPLE, "Your files") { app.go(View.Local) }
            NavItem(Ic.HEART, "Favorites", app.lib.favorites.size) { app.go(View.Favorites) }
            NavItem(Ic.CLOCK_COUNTER_CLOCKWISE, "Recently played") { app.go(View.Recent) }
            NavItem(Ic.BROADCAST, "Heard on radio") { app.go(View.Heard) }
            NavItem(Ic.QUEUE, "Queue", app.queue.size) { app.go(View.Queue) }
        }
    }
}

/** An import on its way: its cover once known, its name, and how many of its songs are found so far. */
@Composable
private fun ImportCard(job: Importing) {
    val done by produceState(job.done.get(), job) { while (true) { value = job.done.get(); kotlinx.coroutines.delay(200) } }
    Column(Modifier.width(140.dp)) {
        Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(8.dp)).background(white(13)), contentAlignment = Alignment.Center) {
            job.cover?.let { ArtImage(picture(it, job.name), 8, Modifier.fillMaxSize()) }
            Box(Modifier.fillMaxSize().background(black(90)))
            Spinner(28.dp, TEXT)
        }
        Spacer(Modifier.height(8.dp))
        T(job.name, 15, TEXT, SemiBold)
        T(if (job.total > 0) "Finding $done of ${job.total}" else "Reading the playlist", 13, TEXT2)
        if (job.total > 0) Box(Modifier.padding(top = 6.dp).fillMaxWidth().height(3.dp).clip(CircleShape).background(white(30))) {
            Box(Modifier.fillMaxWidth(done.toFloat() / job.total).height(3.dp).background(TEXT))
        }
    }
}

@Composable
fun LocalPage(app: AppState) {
    val ctx = LocalContext.current
    val perm = if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_AUDIO else Manifest.permission.READ_EXTERNAL_STORAGE
    var granted by remember { mutableStateOf(ContextCompat.checkSelfPermission(ctx, perm) == PackageManager.PERMISSION_GRANTED) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it; if (it) app.scan() }
    LaunchedEffect(granted) { if (granted && app.local.isEmpty()) app.scan() else if (!granted) ask.launch(perm) }
    Page {
        item {
            Header("Your files", "${app.local.size} songs")
            if (!granted) {
                Pill("Allow access to your music", app.accent, INK, Ic.FOLDER_SIMPLE) { ask.launch(perm) }
                return@item
            }
            PlayButtons(app, { app.local }) { if ("local" in app.busy) Spinner() }
            FilterBox(app)
        }
        if (granted) {
            if (app.local.isEmpty() && "local" !in app.busy) item { EmptyState(app, Ghost.Covers(Ic.FOLDER_SIMPLE), "No music on this phone yet", "Songs you copy to the phone show up here", listOf(Go.Search)) }
            trackRows(app, app.local, View.Local)
        }
    }
}

@Composable
fun ListPage(app: AppState, view: View) {
    val lib = app.lib
    when (view) {
        View.Favorites -> Page {
            item { Header("Favorites", "${lib.favorites.size} songs"); PlayButtons(app, { lib.favorites.toList() }); FilterBox(app) }
            if (lib.favorites.isEmpty()) item { EmptyState(app, Ghost.Covers(Ic.HEART), "No favorites yet", "Tap the heart on any song to keep it here", listOf(Go.Search)) }
            trackRows(app, lib.favorites.toList(), view, removable = true)
        }
        View.Recent -> Page {
            item { Header("Recently played") }
            if (lib.recent.isEmpty()) item { EmptyState(app, Ghost.Records, "Nothing played yet", "Every song you play lands here, ready to pick up again", listOf(Go.Search, Go.Radio)) }
            trackRows(app, lib.recent.toList(), view, removable = true)
        }
        View.Queue -> Page {
            item {
                Header("Queue", if (app.shuffle) "${app.queue.size} songs · shuffle on" else "${app.queue.size} songs")
                if (app.queue.size > 1) T("Hold a song and drag it to move it", 13, MUTED, modifier = Modifier.padding(bottom = 12.dp))
            if (app.queue.size > app.qpos + 1) Box(Modifier.padding(bottom = 16.dp)) {
                    Pill("Clear upcoming", white(26), TEXT) { app.player.removeMediaItems(app.qpos + 1, app.player.mediaItemCount) }
                }
            }
            if (app.queue.isEmpty()) item { EmptyState(app, Ghost.Records, "The queue is empty", "Play a song or a playlist and what comes next shows up here", listOf(Go.Search)) }
            queueRows(app)
        }
        else -> {}
    }
}

@Composable
fun PlaylistPage(app: AppState, name: String) {
    val list = app.lib.playlists[name]?.toList().orEmpty()
    val ctx = LocalContext.current
    val export = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("audio/x-mpegurl")) { uri ->
        if (uri != null) runCatching { ctx.contentResolver.openOutputStream(uri)!!.use { it.write(toM3u(list).toByteArray()) } }
            .onSuccess { app.toast("Exported $name") }.onFailure { app.toast("Couldn't export: ${it.message}") }
    }
    Page {
        item {
            CoverHeader(app, app.lib.playlistCovers(name), "Playlist", name, count(list.size, "song"))
            PlayButtons(app, { list }) {
                Pill("Add songs", white(26), TEXT, Ic.PLUS) { app.picker = name }
                // characters file systems don't allow in names, not only path separators
                if (list.isNotEmpty()) IconBtn(Ic.EXPORT) { export.launch(name.replace(Regex("[/\\\\:*?\"<>|]"), "-") + ".m3u") }
                IconBtn(Ic.TRASH) { app.deletePlaylist(name) }
            }
            if (list.size > 8) FilterBox(app)
        }
        if (list.isEmpty()) item { EmptyState(app, Ghost.Covers(Ic.PLAYLIST), "An empty playlist", "Use Add songs, or long-press any song elsewhere") }
        trackRows(app, list, View.Playlist(name), removable = true)
    }
}

@Composable
fun MixPage(app: AppState, i: Int) {
    val mix = app.home.mixes.getOrNull(i)
    if (mix == null) { LaunchedEffect(Unit) { app.back() }; return }
    Page {
        item {
            CoverHeader(app, mix.tracks.take(4), "Made for you", mix.title, count(mix.tracks.size, "song"))
            PlayButtons(app, { mix.tracks }) {
                if (mix.title in app.lib.playlists) Pill("In your playlists", white(26), TEXT, Ic.CHECK) { app.go(View.Playlist(mix.title)) }
                else Pill("Save", white(26), TEXT, Ic.PLUS) { app.savePlaylistOf(mix.title, mix.tracks) }
            }
        }
        trackRows(app, mix.tracks, View.Mix(i), suggested = true)
    }
}

/** Songs your stations played while you listened, ready to play or keep from YouTube. */
@Composable
fun HeardPage(app: AppState) {
    val lib = app.lib
    val names = (lib.recent + lib.favorites).filter { it.isRadio }.associate { it.key to it.title }
    val seen = HashSet<String>()
    val songs = lib.radioSongs.filter { seen.add(it.second.lowercase()) }
    Page {
        item {
            Header("Heard on radio", "${songs.size} songs")
            if ("heard" in app.busy) Box(Modifier.padding(bottom = 8.dp)) { Spinner() }
        }
        if (songs.isEmpty()) item { EmptyState(app, Ghost.Covers(Ic.BROADCAST), "Nothing heard yet", "Play a station and the songs it plays show up here", listOf(Go.Radio)) }
        items(songs) { (station, song) ->
            Row(Modifier.fillMaxWidth().height(ROW_H.dp).tap { app.heard(song, false) }, verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.width(36.dp), contentAlignment = Alignment.Center) { Icon(Ic.BROADCAST, 16, MUTED) }
                Column(Modifier.weight(1f).padding(horizontal = 8.dp)) {
                    T(song, 15, TEXT, SemiBold)
                    T(names[station]?.let { "On $it" } ?: "A station you played", 13, TEXT2)
                }
                IconBtn(Ic.HEART, size = 36.dp, iconSize = 17) { app.heard(song, true) }
                IconBtn(Ic.MAGNIFYING_GLASS, size = 36.dp, iconSize = 17) { app.searchTab = SearchTab.Songs; app.search(song) }
            }
        }
    }
}

// ---------- Settings ----------

@Composable
private fun Group(title: String) = T(title, 22, TEXT, SemiBold, modifier = Modifier.padding(top = 28.dp, bottom = 4.dp))

/** One settings line: title and description, the control on the right, or under them when wide. */
@Composable
private fun SettingRow(title: String, desc: String, below: Boolean = false, control: @Composable () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(vertical = 10.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(end = 12.dp)) {
                T(title, 15, TEXT, SemiBold)
                T(desc, 13, TEXT2, lines = 3)
            }
            if (!below) control()
        }
        if (below) Box(Modifier.padding(top = 10.dp)) { control() }
        Box(Modifier.fillMaxWidth().padding(top = 10.dp).height(1.dp).background(HAIR))
    }
}

private val CATEGORIES = listOf(
    Triple(Category.Profile, Ic.USER, "Your picture, name and sync"),
    Triple(Category.Appearance, Ic.PALETTE, "Background and colors"),
    Triple(Category.Playback, Ic.WAVEFORM, "Sound, speed and skipping"),
    Triple(Category.Recommendations, Ic.SPARKLE, "What you've hidden and blocked genres"),
    Triple(Category.App, Ic.DEVICE_MOBILE, "Updates, storage and the tour"),
)

@Composable
fun SettingsPage(app: AppState) = Page {
    item {
        Header("Settings")
        for ((cat, glyph, sub) in CATEGORIES) {
            val src = remember { MutableInteractionSource() }
            val h = pressed(src)
            Row(
                Modifier.fillMaxWidth().height(68.dp).clip(RoundedCornerShape(12.dp)).background(white((13 * h).toInt())).tap(src) { app.go(View.SettingsCat(cat)) }.padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)).background(white(16)), contentAlignment = Alignment.Center) { Icon(glyph, 19, TEXT) }
                Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                    T(cat.name, 16, TEXT, SemiBold)
                    T(sub, 13, TEXT2)
                }
                if (cat == Category.App && app.update is Update.Available) Box(Modifier.padding(end = 8.dp).size(8.dp).clip(CircleShape).background(app.accent))
                Icon(Ic.CARET_RIGHT, 16, MUTED)
            }
        }
        T("Sonavelt $VERSION", 12, MUTED, Mono, modifier = Modifier.padding(top = 24.dp, start = 12.dp))
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsCatPage(app: AppState, cat: Category) {
    val s = app.lib.settings
    fun set(f: (Settings) -> Settings) = app.updateSettings(f)
    var genre by remember { mutableStateOf("") }
    LaunchedEffect(cat) { if (cat == Category.App) app.measureCache() }
    Page {
        item {
            Header(cat.name)
            when (cat) {
                Category.Profile -> {
                    ProfileSettings(app)
                    SyncSettings(app)
                }
                Category.Appearance -> {
                    SettingRow("Background", "What fills the screen behind everything", below = true) {
                        Segmented(s.background, listOf(Background.Aura to "Aura", Background.BlurredCover to "Blurred cover", Background.Solid to "Solid")) { v -> set { it.copy(background = v) } }
                    }
                    SettingRow("Colors", "Follow each song's artwork, or keep one mood", below = true) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Palette.entries.forEach { p ->
                                Swatch(p.name, if (p == Palette.Artwork) app.accent else palette(p).second, s.palette == p) { set { it.copy(palette = p) } }
                            }
                        }
                    }
                    SettingRow("Brightness", "How strongly the background glows", below = true) {
                        Slider((s.brightness - 0.2f) / 0.8f, app.accent, live = true) { v -> set { it.copy(brightness = 0.2f + v * 0.8f) } }
                    }
                    SettingRow("Moving background", "Let the colors drift slowly") { Toggle(s.motion) { set { it.copy(motion = !it.motion) } } }
                    SettingRow("React to the beat", "Background and cover pulse with the music") { Toggle(s.beat) { set { it.copy(beat = !it.beat) } } }
                    SettingRow("Interface size", "Scale everything up or down", below = true) {
                        Segmented(s.uiScale, listOf(0.9f to "90%", 1f to "100%", 1.1f to "110%", 1.25f to "125%")) { v -> set { it.copy(uiScale = v) } }
                    }
                }
                Category.Playback -> {
                    SettingRow("Even out loudness", "Loud and quiet songs play at a similar level") { Toggle(s.level) { set { it.copy(level = !it.level) } } }
                    SettingRow("Equalizer", "Shape the sound", below = true) {
                        Segmented(s.eq, listOf(Eq.Off to "Off", Eq.Bass to "Bass", Eq.Vocal to "Vocal", Eq.Bright to "Bright")) { v -> set { it.copy(eq = v) } }
                    }
                    SettingRow("Skip parts without music", "Intros, skits and outros in music videos, as marked on SponsorBlock") {
                        Toggle(s.skipOfftopic) { set { it.copy(skipOfftopic = !it.skipOfftopic) } }
                    }
                    SettingRow("Playback speed", "For songs, with the pitch kept. Stations always play live", below = true) { SpeedPicker(app) }
                }
                Category.Recommendations -> {
                    val fb = app.lib.feedback
                    SettingRow("What you've hidden", "${fb.hidden.size} songs and ${fb.hiddenArtists.size} artists hidden from Home, ${fb.unliked.size} songs un-hearted") {
                        Pill("Reset", white(26), TEXT) { app.resetFeedback() }
                    }
                    SettingRow("Blocked genres", "Never recommended, and hidden from radio lists", below = true) {
                        Column {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                fb.hiddenGenres.forEach { g -> Chip(genreName(g), false, Ic.X) { app.setGenres(fb.hiddenGenres - g) } }
                            }
                            Input(genre, "Block a genre", { genre = it }, Modifier.fillMaxWidth().padding(top = 8.dp), 14, Ic.PROHIBIT, ImeAction.Done) {
                                val g = genre.trim().lowercase()
                                if (g.length >= 2 && g !in fb.hiddenGenres) app.setGenres(fb.hiddenGenres + g)
                                genre = ""
                            }
                        }
                    }
                }
                Category.App -> {
                    val u = app.update
                    SettingRow(
                        "Sonavelt $VERSION",
                        when (u) {
                            Update.Idle -> "Updates come from the project's GitHub releases"
                            Update.Checking -> "Checking GitHub for a new release"
                            Update.UpToDate -> "You're on the latest version"
                            is Update.Available -> "${u.release.version} is out"
                            is Update.Installing -> "Downloading ${u.version}"
                            is Update.Failed -> u.message
                        },
                    ) {
                        when (u) {
                            Update.Checking, is Update.Installing -> Spinner()
                            is Update.Available -> Pill("Update", app.accent, INK) { app.installUpdate() }
                            else -> Pill("Check", white(26), TEXT) { app.checkUpdate(quiet = false) }
                        }
                    }
                    SettingRow("What's new", "What changed in the version you're on") { Pill("Show", white(26), TEXT) { app.openNotices() } }
                    SettingRow("YouTube downloads", "${"%.0f".format((app.cacheBytes ?: 0L) / 1e6)} MB of songs saved for instant replay") {
                        Pill("Clear", white(26), TEXT) { app.clearCache() }
                    }
                    SettingRow("Tour", "A short look around the app, as on the first day") { Pill("Start", white(26), TEXT) { app.startTour() } }
                }
            }
            Spacer(Modifier.height(40.dp))
        }
    }
}

private const val SYNC_ABOUT = "Keep your profile, liked songs and playlists the same on all your devices. Encrypted, no account"

/** Your picture and name, at the top of Settings > Profile. */
@Composable
private fun ProfileSettings(app: AppState) {
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri -> uri?.let(app::setAvatar) }
    fun choose() = pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
    val p = app.lib.profile
    Row(Modifier.padding(bottom = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Avatar(app, 80.dp) { choose() }
        Column(Modifier.weight(1f).padding(start = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Input(p.name, "Your name", { app.setProfile(p.copy(name = it.take(40))) }, Modifier.fillMaxWidth(), 16, null, ImeAction.Done)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill(if (p.picture.isEmpty()) "Choose a picture" else "Change picture", white(26), TEXT, Ic.IMAGE) { choose() }
                if (p.picture.isNotEmpty()) IconBtn(Ic.TRASH) { app.setProfile(p.copy(picture = "")) }
            }
        }
    }
}

/** Joining another device's sync: its code through the camera, or its link. While sync is on, this swaps the key for that one. */
@Composable
private fun JoinSync(app: AppState, title: String, desc: String) {
    val ctx = LocalContext.current
    var link by remember { mutableStateOf("") }
    var note by remember { mutableStateOf<String?>(null) }
    // a sync still on its way back belongs to the key before, so a new key waits for it
    val settling = "sync" in app.busy || "sync-key" in app.busy
    fun join(text: String) { if (!settling) app.joinSync(text) { n -> note = n; if (n == null) link = "" } }
    val scan = rememberLauncherForActivityResult(ScanContract()) { r -> r.contents?.let { text -> app.joinSync(text) { note = it } } }
    fun startScan() = scan.launch(
        ScanOptions().setDesiredBarcodeFormats(ScanOptions.QR_CODE).setPrompt("Scan the code from Add a device").setBeepEnabled(false).setOrientationLocked(false),
    )
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok ->
        if (ok) startScan() else note = "Allow the camera in Android's settings, or paste the link instead"
    }
    SettingRow(title, desc, below = true) {
        Column {
            Pill("Scan code", if (app.sync == null) app.accent else white(26), if (app.sync == null) INK else TEXT, Ic.QR_CODE) {
                if (settling) return@Pill
                if (ContextCompat.checkSelfPermission(ctx, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) startScan()
                else camera.launch(Manifest.permission.CAMERA)
            }
            Row(Modifier.padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Input(link, "Or paste the sync link", { link = it; note = null }, Modifier.weight(1f), 15, Ic.LINK, ImeAction.Go, secret = true) { if (link.isNotBlank()) join(link) }
                Box(Modifier.padding(start = 8.dp)) {
                    if (link.isBlank()) Pill("Paste", white(26), TEXT) {
                        val clip = ctx.getSystemService(ClipboardManager::class.java).primaryClip
                        val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(ctx)?.toString().orEmpty()
                        if (text.isBlank()) note = "Nothing copied yet" else { link = text; join(text) }
                    } else Pill("Join", if (settling) white(26) else app.accent, if (settling) TEXT2 else INK) { join(link) }
                }
            }
            note?.let { T(it, 13, TEXT2, lines = 2, modifier = Modifier.padding(top = 4.dp)) }
        }
    }
}

/** Turn sync on or join; once on, how it's going, pairing another device, the relays, turning it off. */
@Composable
private fun SyncSettings(app: AppState) {
    val ctx = LocalContext.current
    val settling = "sync" in app.busy || "sync-key" in app.busy
    val st = app.sync
    if (st == null) {
        JoinSync(app, "Sync with your computer or another phone", "In Sonavelt there, click your picture, turn on sync and choose Add a device. Then scan its code or paste its link")
        SettingRow("Or start here", SYNC_ABOUT, below = true) {
            if (settling) Spinner() else Pill("Turn on sync", white(26), TEXT) { app.turnOnSync() }
        }
        return
    }
    var pair by remember { mutableStateOf(false) }
    if (pair) {
        val window = LocalActivity.current?.window
        DisposableEffect(window) {
            val protect = window != null && window.attributes.flags and FLAG_SECURE == 0
            if (protect) window.addFlags(FLAG_SECURE)
            onDispose { if (protect) window.clearFlags(FLAG_SECURE) }
        }
    }
    var relays by remember(st) { mutableStateOf(st.relays.joinToString("\n")) }
    var relaysNote by remember(st) { mutableStateOf<String?>(null) }
    // "Synced 2 min ago" moves on while the page is open
    val now by produceState(unixNow()) { while (true) { delay(15_000); value = unixNow() } }
    SettingRow("Sync", SYNC_ABOUT, below = true) {
        if ("sync-key" in app.busy) Spinner() else Pill("Turn off sync", white(26), TEXT) { app.stopSync() }
    }
    SettingRow("Status", syncLine(app.syncStatus, st, app.syncAsk != null, now)) { if (app.syncStatus.running) Spinner() }
    val uri = st.pairUri()
    SettingRow(
        "Add a device",
        if (pair) "Anyone with this code can read your library. Only scan it with your own devices" else "Show a code to scan on another device, or a link to paste on a computer",
        below = true,
    ) {
        if (!pair) return@SettingRow Pill("Add a device", app.accent, INK) { pair = true }
        Column {
            Qr(uri, 240.dp)
            Row(Modifier.padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill("Copy link", white(26), TEXT, Ic.COPY) { copySecret(ctx, uri); app.toast("Sync link copied") }
                Pill("Hide", white(26), TEXT) { pair = false }
            }
        }
    }
    JoinSync(app, "Join another device instead", "Scan or paste its code to sync with that device. Your songs here are added to its library")
    SettingRow("Relays", "Public Nostr relays that keep your encrypted library. One address per line", below = true) {
        Column {
            BasicTextField(
                relays, { relays = it; relaysNote = null }, Modifier.fillMaxWidth(),
                textStyle = TextStyle(fontFamily = Mono, fontSize = 13.sp, color = TEXT, lineHeight = 18.sp),
                cursorBrush = SolidColor(TEXT), minLines = 3,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
                decorationBox = { inner -> Box(Modifier.clip(RoundedCornerShape(10.dp)).background(white(16)).padding(horizontal = 14.dp, vertical = 10.dp)) { inner() } },
            )
            Box(Modifier.padding(top = 8.dp)) {
                Pill("Save relays", white(26), TEXT) { app.saveRelays(relays) { note, kept -> relaysNote = note; kept?.let { relays = it } } }
            }
            relaysNote?.let { T(it, 13, TEXT2, lines = 2, modifier = Modifier.padding(top = 4.dp)) }
        }
    }
}

/** The pairing link on the clipboard, marked sensitive so Android doesn't show it in its copied preview. */
private fun copySecret(ctx: Context, text: String) {
    val clip = ClipData.newPlainText("Sonavelt sync link", text)
    clip.description.extras = PersistableBundle().apply { putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true) }
    ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
}

/** A QR code of `text`: dark modules on a light tile, about `size` square, with a 4-module quiet zone. */
@Composable
private fun Qr(text: String, size: Dp) {
    val code = remember(text) {
        runCatching { QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 0, 0, mapOf(EncodeHintType.ERROR_CORRECTION to ErrorCorrectionLevel.M, EncodeHintType.MARGIN to 0)) }.getOrNull()
    } ?: return
    val n = code.width
    Canvas(Modifier.size(size)) {
        // whole pixels per module, so no module blurs into the next
        val m = maxOf(2f, kotlin.math.floor(this.size.minDimension / (n + 8)))
        val side = m * (n + 8)
        drawRoundRect(TEXT, size = Size(side, side), cornerRadius = CornerRadius(8.dp.toPx()))
        for (y in 0 until n) {
            // one rect per run of dark modules, so no seams show between them
            var x = 0
            while (x < n) {
                if (!code[x, y]) { x++; continue }
                val start = x
                while (x < n && code[x, y]) x++
                drawRect(INK, Offset((start + 4) * m, (y + 4) * m), Size((x - start) * m, m))
            }
        }
    }
}

@Composable
fun SpeedPicker(app: AppState) =
    Segmented(app.lib.settings.speed, SPEEDS.map { it to speedLabel(it) }) { v -> app.updateSettings { it.copy(speed = v) } }

val SPEEDS = listOf(0.75f, 1f, 1.25f, 1.5f)
fun speedLabel(v: Float) = "%s×".format(v.toString().removeSuffix(".0"))

/** The queue: hold a song, then drag it to its new place. Rows are all ROW_H tall, so the place is the distance in rows. */
fun LazyListScope.queueRows(app: AppState) {
    items(app.queue.size, key = { "$it:${app.queue[it].src}" }) { i ->
        val rowPx = with(androidx.compose.ui.platform.LocalDensity.current) { ROW_H.dp.toPx() }
        val drag = app.queueDrag
        val last = app.queue.lastIndex
        val target = drag?.let { (from, dy) -> (from + kotlin.math.round(dy / rowPx).toInt()).coerceIn(0, last) }
        val shift = when {
            drag == null || target == null -> 0f
            i == drag.first -> drag.second
            i in (drag.first + 1)..target -> -rowPx
            i in target until drag.first -> rowPx
            else -> 0f
        }
        Box(
            Modifier.zIndex(if (drag?.first == i) 1f else 0f).graphicsLayer { translationY = shift }
                .pointerInput(i, last) {
                    detectDragGesturesAfterLongPress(
                        onDragStart = { app.queueDrag = i to 0f },
                        onDragEnd = { app.queueDrag?.let { (from, dy) -> app.moveQueue(from, (from + kotlin.math.round(dy / rowPx).toInt()).coerceIn(0, last)) }; app.queueDrag = null },
                        onDragCancel = { app.queueDrag = null },
                        onDrag = { c, o -> c.consume(); app.queueDrag = app.queueDrag?.let { it.first to it.second + o.y } },
                    )
                },
        ) {
            TrackRow(app, app.queue, i, View.Queue, i == app.qpos && app.current != null, removable = true, longMenu = false)
        }
    }
}
