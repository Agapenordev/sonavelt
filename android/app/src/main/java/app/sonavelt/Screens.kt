// The pages: Home, YouTube, Radio, Library and its lists, playlists, mixes, Heard on radio and
// Settings. Same content and copy as the desktop views, laid out for a phone.
package app.sonavelt

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.view.WindowManager.LayoutParams.FLAG_SECURE
import androidx.activity.compose.BackHandler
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
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.draw.scale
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
fun Page(state: LazyListState = rememberLazyListState(), content: LazyListScope.(width: Dp) -> Unit) {
    val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val w = maxWidth - 40.dp
        LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(start = 20.dp, end = 20.dp, top = top + 20.dp, bottom = 24.dp)) { content(w) }
    }
}

/** How many cards of about `target` width fit, and their exact width. */
fun cardColumns(width: Dp, target: Dp, gap: Dp): Pair<Int, Dp> {
    val cols = ((width + gap) / (target + gap)).toInt().coerceAtLeast(1)
    return cols to (width - gap * (cols - 1)) / cols
}

fun LazyListScope.trackRows(app: AppState, list: List<Track>, view: View, removable: Boolean = false, suggested: Boolean = false) {
    val f = app.filter.lowercase()
    // filtered: what you see is what plays
    val rows = if (f.isEmpty()) list else list.filter { "${it.title} ${it.artist}".lowercase().contains(f) }
    items(rows.size, key = { "$it:${rows[it].src}" }) { i ->
        TrackRow(app, rows, i, view, app.current?.src == rows[i].src, removable, suggested)
    }
}

/** `since`: when this list arrived; its cards fade and rise in, row by row. */
fun LazyListScope.cardGrid(app: AppState, list: List<Track>, view: View, wide: Boolean, width: Dp, since: Long = 0) {
    val gap = 16.dp
    val (cols, cw) = cardColumns(width, if (wide) 248.dp else 150.dp, gap)
    items(list.indices.chunked(cols)) { row ->
        Row(Modifier.padding(bottom = 20.dp), horizontalArrangement = Arrangement.spacedBy(gap)) {
            row.forEach { i -> TrackCard(app, list, i, view, wide, Modifier.width(cw).rise(since, i)) }
        }
    }
}

/** A collection's round Play, then Shuffle, then whatever else it offers. */
@Composable
fun PlayButtons(app: AppState, list: () -> List<Track>, extra: @Composable () -> Unit = {}) {
    Row(Modifier.padding(bottom = 16.dp), horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
        RoundPlay(app.accent) { app.playList(list(), 0) }
        IconBtn(Ic.SHUFFLE, null, 44.dp, 22) { app.shufflePlay(list()) }
        extra()
    }
}

/** Narrows a list worth searching to what you type. */
@Composable
fun FilterBox(app: AppState, songs: Int) {
    if (songs > 8) Input(app.filter, "Filter", { app.filter = it }, Modifier.fillMaxWidth().padding(bottom = 12.dp), 15, ime = ImeAction.Done)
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
    Page {
        item { TabHeader(app, "Home") }
        item { ElsewhereRow(app) }
        shelves.forEachIndexed { n, shelf ->
            if (n == mixesAt) item { MixShelf(app) }
            if (shelf.tracks.isNotEmpty()) item(key = "shelf$n${shelf.title}") { ShelfRow(app, shelf) }
        }
        if (mixesAt == shelves.size) item { MixShelf(app) }
        if (home.shelves.isEmpty() && "home" in app.busy) item { Loading() }
        if (home.shelves.isEmpty() && "home" !in app.busy && lib.recent.isEmpty()) item {
            EmptyState(app, Ghost.Records, "Nothing played", listOf(Go.Search, Go.Radio))
        }
    }
}

/** Cards side by side, sliding under the page's margins to the edges of the screen. */
@Composable
fun Shelf(modifier: Modifier = Modifier, cards: LazyListScope.() -> Unit) =
    LazyRow(modifier.bleed(20.dp), contentPadding = PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(14.dp), content = cards)

@Composable
fun ShelfRow(app: AppState, shelf: Shelf) {
    SectionTitle(shelf.title, shelf.subtitle.ifEmpty { null })
    Shelf {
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
    Shelf {
        items(mixes.size) { i ->
            val mix = mixes[i]
            Column(Modifier.width(150.dp).tap { app.go(View.Mix(i)) }) {
                Collage(mix.tracks)
                Spacer(Modifier.height(10.dp))
                T(mix.title, 15, TEXT, SemiBold)
                T(count(mix.tracks.size, "song"), 13, TEXT2)
            }
        }
    }
}

/** A square cover of a list's first four songs; under four, the first one's cover alone. */
@Composable
fun Collage(tracks: List<Track>) = if (tracks.size < 4) ArtImage(tracks[0], 8, Modifier.fillMaxWidth().aspectRatio(1f), ArtCache.CARD) else Column(Modifier.fillMaxWidth().aspectRatio(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
    for (r in 0..1) Row(Modifier.weight(1f), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        for (c in 0..1) tracks.getOrNull(r * 2 + c)?.let { ArtImage(it, 8, Modifier.weight(1f).fillMaxSize()) } ?: Spacer(Modifier.weight(1f))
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
        Box(Modifier.mark(app, "search")) { SearchField(app) { go() } }
        // a pasted playlist link: keep it as a Sonavelt playlist
        val url = app.ytQuery.trim()
        if ((spotifyLink(url) != null || url.startsWith("http") && "list=" in url) && "import" !in app.busy) {
            Box(Modifier.fillMaxWidth().padding(top = 8.dp), contentAlignment = Alignment.CenterEnd) { HeartBtn(false, 22) { focus.clearFocus(); app.importLink(url) } }
        }
        Spacer(Modifier.height(20.dp))
    }
    if (app.ytQuery.isBlank()) {
        searchStart(app, width) { go(it) }
        return@Page
    }
    if (spotifyLink(app.ytQuery.trim()) != null) { if ("import" in app.busy) item { Searching(app.accent) }; return@Page }
    item {
        Row(Modifier.padding(bottom = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            for ((tab, label, n) in listOf(Triple(SearchTab.Songs, "Songs", app.yt.size), Triple(SearchTab.Stations, "Stations", app.stations.size), Triple(SearchTab.Library, "Your library", app.found.size))) {
                Chip(if (n > 0) "$label  $n" else label, app.searchTab == tab) { app.searchTab = tab }
            }
        }
    }
    when (app.searchTab) {
        SearchTab.Songs -> when {
            "yt" in app.busy -> item { Searching(app.accent) }
            app.yt.isEmpty() -> item { EmptyState(app, Ghost.Look, "No songs found") }
            else -> cardGrid(app, app.yt, View.YouTube, true, width, app.ytAt)
        }
        SearchTab.Stations -> when {
            "stations" in app.busy -> item { Searching(app.accent) }
            app.stations.isEmpty() -> item { EmptyState(app, Ghost.Look, "No stations found") }
            else -> cardGrid(app, app.stations, View.Radio, false, width, app.stationsAt)
        }
        SearchTab.Library -> if (app.found.isEmpty()) item { EmptyState(app, Ghost.Look, "No songs found") } else trackRows(app, app.found, View.YouTube)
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
            Row(Modifier.padding(bottom = gap), horizontalArrangement = Arrangement.spacedBy(gap)) { row.forEach { g -> IconTile(genreName(g), genreIcon(g), Modifier.width(w)) { go(g) } } }
        }
        return
    }
    recentSearches(searches, { q -> if (q == null) app.clearSearches() else app.forgetSearch(q) }, go)
    val recent = app.lib.recent.filter { !it.isRadio }.take(8)
    if (recent.isNotEmpty()) {
        item { T("Recently played", 18, TEXT, SemiBold, modifier = Modifier.padding(top = 24.dp, bottom = 8.dp)) }
        items(recent.size) { i -> TrackRow(app, recent, i, View.YouTube, app.current?.src == recent[i].src, false) }
    }
}

/** Searches to repeat or forget: one, or all of them (null). */
fun LazyListScope.recentSearches(searches: List<String>, forget: (String?) -> Unit, go: (String) -> Unit) {
    if (searches.isEmpty()) return
    item {
        Row(Modifier.padding(bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            T("Recent searches", 18, TEXT, SemiBold, modifier = Modifier.weight(1f))
            T("Clear", 14, TEXT2, modifier = Modifier.tap { forget(null) }.padding(8.dp))
        }
    }
    items(searches) { q ->
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.weight(1f)) { NavItem(Ic.CLOCK_COUNTER_CLOCKWISE, q) { go(q) } }
            IconBtn(Ic.X, size = 36.dp, iconSize = 15) { forget(q) }
        }
    }
}

/** A place or a genre as a tile: its name, and its mark tilted into the corner, cut off by the edge. */
@Composable
private fun IconTile(label: String, glyph: String, modifier: Modifier, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Box(modifier.height(88.dp).clip(RoundedCornerShape(12.dp)).background(white((14 + 10 * h).toInt())).tap(src, onClick = onClick)) {
        T(label, 17, TEXT, SemiBold, modifier = Modifier.padding(start = 14.dp, top = 12.dp))
        Icon(glyph, 56, white((60 + 50 * h).toInt()), Modifier.align(Alignment.BottomEnd).offset(x = 8.dp, y = 10.dp).graphicsLayer { rotationZ = 17f - 8f * h })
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
            Modifier.bleed(20.dp),
            contentPadding = PaddingValues(horizontal = 20.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item { Chip("Our picks", app.radioLabel == "Our picks") { app.curated() } }
            item { Chip("Most loved", app.radioLabel == "Most loved") { app.searchRadio("", false, "Most loved") } }
            items(GENRES) { g -> Chip(genreName(g), app.radioLabel == g) { app.searchRadio(g, true, g) } }
        }
        Input(app.radioQuery, "Station", { app.radioQuery = it }, Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 24.dp), 15) {
            val q = app.radioQuery.trim()
            if (q.isNotEmpty()) app.searchRadio(q, false, "“$q”")
        }
    }
    when {
        list.isNotEmpty() -> cardGrid(app, list, View.Radio, false, width, app.radiosAt)
        "radio" in app.busy -> item { Loading() }
        else -> item { EmptyState(app, Ghost.Look, "No stations found") }
    }
}

// ---------- Library ----------

@Composable
fun NavItem(glyph: String, label: String, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Row(
        Modifier.fillMaxWidth().height(48.dp).clip(RoundedCornerShape(12.dp)).background(white((13 * h).toInt())).tap(src, onClick = onClick).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(glyph, 19, lerp(TEXT2, TEXT, h))
        T(label, 16, lerp(TEXT2, TEXT, h), modifier = Modifier.weight(1f).padding(start = 14.dp))
    }
}

/** What you played and heard, then your playlists as covers, Favorites first. Holding one opens its options. */
@Composable
fun LibraryPage(app: AppState) {
    val lib = app.lib
    // copied: the library changes its lists in place, which rows holding on to them would never notice
    val playlists = lib.playlists.map { (name, songs) -> name to songs.size }
    val liked = lib.favorites.size
    val importing = app.importing
    Page { width ->
        val gap = 16.dp
        val (cols, cw) = cardColumns(width, 150.dp, gap)
        item {
            TabHeader(app, "Library")
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                IconTile("Recently played", Ic.CLOCK_COUNTER_CLOCKWISE, Modifier.weight(1f)) { app.go(View.Recent) }
                IconTile("Heard on radio", Ic.BROADCAST, Modifier.weight(1f)) { app.go(View.Heard) }
            }
            IconTile("Downloads", Ic.ARROW_CIRCLE_DOWN, Modifier.padding(top = 12.dp).fillMaxWidth()) { app.go(View.Downloads) }
            T("Playlists", 22, TEXT, SemiBold, modifier = Modifier.padding(top = 28.dp, bottom = 14.dp))
        }
        val cards = buildList<@Composable () -> Unit> {
            add { ListCard("Favorites", count(liked, "song"), View.Favorites, app) { FavoritesCover(10, 52, Modifier.fillMaxSize()) } }
            // an import fills in here while its songs are looked up
            if (importing != null) add { ImportCard(importing) }
            for ((name, n) in playlists) add {
                val covers = app.lib.playlistCovers(name)
                ListCard(name, count(n, "song"), View.Playlist(name), app) {
                    if (covers.isNotEmpty()) Collage(covers)
                    else Box(Modifier.fillMaxSize().clip(RoundedCornerShape(10.dp)).background(white(13)), contentAlignment = Alignment.Center) { Icon(Ic.PLAYLIST, 36, MUTED) }
                }
            }
            add {
                NewCard { app.adding = true }
            }
        }
        items(cards.chunked(cols)) { row ->
            Row(Modifier.padding(bottom = 20.dp), horizontalArrangement = Arrangement.spacedBy(gap)) { row.forEach { card -> Box(Modifier.width(cw)) { card() } } }
        }
    }
}

/** The last card: a new playlist, or one imported from a link or a file. */
@Composable
private fun NewCard(onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Column(Modifier.tap(src, onClick = onClick)) {
        Box(Modifier.fillMaxWidth().aspectRatio(1f).scale(1f - 0.03f * h).clip(RoundedCornerShape(10.dp)).background(white((16 + 10 * h).toInt())), contentAlignment = Alignment.Center) {
            Icon(Ic.PLUS, 44, lerp(TEXT2, TEXT, h))
        }
        T("New playlist", 15, TEXT, SemiBold, modifier = Modifier.padding(top = 10.dp))
        T("Or import one", 13, TEXT2)
    }
}

/** A playlist in Library: its cover, name and size. */
@Composable
private fun ListCard(name: String, meta: String, view: View, app: AppState, cover: @Composable () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Column(Modifier.tap(src, onLong = { app.listMenu = view }) { app.go(view) }) {
        Box(Modifier.fillMaxWidth().aspectRatio(1f).scale(1f - 0.03f * h)) { cover() }
        T(name, 15, TEXT, SemiBold, modifier = Modifier.padding(top = 10.dp))
        T(meta, 13, TEXT2)
    }
}

/** An import on its way: its cover once known, its name, and how many of its songs are found so far. */
@Composable
private fun ImportCard(job: Importing) {
    val done by produceState(job.done.get(), job) { while (true) { value = job.done.get(); kotlinx.coroutines.delay(200) } }
    Column {
        Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(8.dp)).background(white(13)), contentAlignment = Alignment.Center) {
            job.cover?.let { ArtImage(picture(it, job.name), 8, Modifier.fillMaxSize(), ArtCache.CARD) }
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
    var granted by remember { mutableStateOf(ContextCompat.checkSelfPermission(ctx, FILES) == PackageManager.PERMISSION_GRANTED) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted = it; if (it) app.scan() }
    val served = app.server.now != null
    LaunchedEffect(granted) { if ((granted || served) && app.local.isEmpty()) app.scan() else if (!granted && !served) ask.launch(FILES) }
    Page {
        item {
            Header("Your files", count(app.local.size, "song"))
            if (!granted) {
                Pill("Allow access to your music", app.accent, INK, Ic.FOLDER_SIMPLE) { ask.launch(FILES) }
                if (!served) return@item
            }
            if (app.local.isNotEmpty()) PlayButtons(app, { app.local })
            FilterBox(app, app.local.size)
        }
        if (granted || served) {
            if (app.local.isEmpty() && "local" in app.busy) item { LoadingRows() }
            if (app.local.isEmpty() && "local" !in app.busy) item { EmptyState(app, Ghost.Folder, "No music on this phone", listOf(Go.Search)) }
            trackRows(app, app.local, View.Local)
        }
    }
}

@Composable
fun ListPage(app: AppState, view: View) {
    val lib = app.lib
    when (view) {
        View.Favorites -> Page {
            item {
                Box(Modifier.tap(onLong = { app.listMenu = view }) {}) {
                    CoverHeader(app, emptyList(), "Playlist", "Favorites", count(lib.favorites.size, "song")) { FavoritesCover(12, 56, Modifier.fillMaxSize()) }
                }
                if (lib.favorites.isNotEmpty()) PlayButtons(app, { lib.favorites.toList() }) { DownloadBtn(app, lib.favorites.toList()) }
                FilterBox(app, lib.favorites.size)
            }
            if (lib.favorites.isEmpty()) item { EmptyState(app, Ghost.Heart, "No favorites", listOf(Go.Search)) }
            trackRows(app, lib.favorites.toList(), view, removable = true)
        }
        View.Recent -> Page {
            item { Header("Recently played") }
            if (lib.recent.isEmpty()) item { EmptyState(app, Ghost.Records, "Nothing played", listOf(Go.Search, Go.Radio)) }
            trackRows(app, lib.recent.toList(), view, removable = true)
        }
        View.Queue -> Page {
            item {
                val follow = when {
                    app.finding -> " · finding similar songs"
                    app.queue.drop(app.qpos + 1).any { it.key in app.added } -> " · similar songs follow"
                    else -> ""
                }
                Header("Queue", count(app.queue.size, "song") + (if (app.shuffle) " · shuffle on" else "") + follow)
                if (app.queue.size > 1) T("Hold a song for its options, or drag it to move it", 13, MUTED, modifier = Modifier.padding(bottom = 12.dp))
            if (app.queue.size > app.qpos + 1) Box(Modifier.padding(bottom = 16.dp)) {
                    Pill("Clear upcoming", white(26), TEXT) { app.player.removeMediaItems(app.qpos + 1, app.player.mediaItemCount) }
                }
            }
            if (app.queue.isEmpty()) item { EmptyState(app, Ghost.Rows, "The queue is empty", listOf(Go.Search)) }
            queueRows(app)
        }
        else -> {}
    }
}

@Composable
fun PlaylistPage(app: AppState, name: String) {
    val list = app.lib.playlists[name]?.toList().orEmpty()
    Page {
        item {
            Box(Modifier.tap(onLong = { app.listMenu = View.Playlist(name) }) {}) { CoverHeader(app, app.lib.playlistCovers(name), "Playlist", name, count(list.size, "song")) }
            val add = @Composable { DownloadBtn(app, list); IconBtn(Ic.PLUS, null, 44.dp, 22) { app.picker = name } }
            if (list.isNotEmpty()) PlayButtons(app, { list }, add) else Box(Modifier.padding(bottom = 16.dp)) { Pill("Add songs", app.accent, INK, Ic.PLUS) { app.picker = name } }
            FilterBox(app, list.size)
        }
        if (list.isEmpty()) item { EmptyState(app, Ghost.Rows, "Empty playlist") }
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
                HeartBtn(mix.title in app.lib.playlists, 22) { app.keep(mix.title, mix.tracks) }
                DownloadBtn(app, mix.tracks)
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
            Header("Heard on radio", count(songs.size, "song"))
            if ("heard" in app.busy) Box(Modifier.padding(bottom = 8.dp)) { Spinner() }
        }
        if (songs.isEmpty()) item { EmptyState(app, Ghost.Radio, "Nothing heard", listOf(Go.Radio)) }
        items(songs) { (station, song) ->
            Row(Modifier.fillMaxWidth().height(ROW_H.dp).tap { app.heard(song, false) }, verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f).padding(end = 8.dp)) {
                    T(song, 16, TEXT, SemiBold)
                    T(names[station]?.let { "On $it" } ?: "A station you played", 13, TEXT2)
                }
                IconBtn(Ic.HEART, size = 36.dp, iconSize = 17) { app.heard(song, true) }
                IconBtn(Ic.MAGNIFYING_GLASS, size = 36.dp, iconSize = 17) { app.searchTab = SearchTab.Songs; app.search(song) }
            }
        }
    }
}

// ---------- Settings ----------

/** A panel of settings lines, under its name when it has one. */
@Composable
private fun Panel(title: String?, lines: @Composable () -> Unit) {
    title?.let { T(it, 15, TEXT, SemiBold, modifier = Modifier.padding(top = 24.dp, bottom = 10.dp)) }
    val shape = RoundedCornerShape(14.dp)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(white(10)).border(1.dp, HAIR, shape)
            // the last line's hairline falls on the panel's own edge
            .layout { m, c -> m.measure(c).let { p -> layout(p.width, (p.height - 1.dp.roundToPx()).coerceAtLeast(0)) { p.place(0, 0) } } }
            .padding(horizontal = 16.dp),
    ) { lines() }
}

/** One settings line: title and description, the control on the right, or under them when wide. */
@Composable
internal fun SettingRow(title: String, desc: String, below: Boolean = false, control: @Composable () -> Unit) {
    Column(Modifier.fillMaxWidth().padding(top = 14.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(end = if (below) 0.dp else 12.dp)) {
                T(title, 16, TEXT)
                if (desc.isNotEmpty()) T(desc, 13, TEXT2, lines = 4, modifier = Modifier.padding(top = 2.dp))
            }
            if (!below) control()
        }
        if (below) Box(Modifier.padding(top = 12.dp)) { control() }
        Box(Modifier.fillMaxWidth().padding(top = 14.dp).height(1.dp).background(HAIR))
    }
}

@Composable
private fun PrivateRow(app: AppState) = SettingRow("Private session", "Nothing is remembered while it's on") { Toggle(app.private) { app.togglePrivate() } }

@Composable
private fun EqualizerRow(app: AppState) = SettingRow("Equalizer", app.lib.settings.eqSaid(app.output)) { Pill("Open", white(26), TEXT) { app.go(View.Equalizer) } }

/** What you've hidden from the picks and the videos, and a way to have it all back. */
@Composable
private fun HiddenRow(app: AppState) {
    val fb = app.lib.feedback
    val songs = "${count(fb.hidden.size, "song")} and ${count(fb.hiddenArtists.size, "artist")} hidden from Home, ${count(fb.unliked.size, "song")} un-hearted"
    val videos = "${count(fb.hiddenVideos.size, "video")} and ${count(fb.hiddenChannels.size, "channel")}"
    val what = if (!app.lib.settings.music) videos else if (fb.hiddenVideos.isEmpty() && fb.hiddenChannels.isEmpty()) songs else "$songs. On YouTube, $videos"
    SettingRow("What you've hidden", what) { Pill("Reset", white(26), TEXT) { app.resetFeedback() } }
}

/** Asked once, of everyone: a new install, and one from before there was YouTube. */
@Composable
fun SidesPage(app: AppState) = Column(
    Modifier.fillMaxSize().background(INK).tap {}.safeDrawingPadding().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 48.dp),
    verticalArrangement = Arrangement.spacedBy(12.dp),
) {
    // both sides were picked: which one opens first?
    var first by remember { mutableStateOf(false) }
    BackHandler(first) { first = false }
    T(if (first) "Which one should open first?" else "What do you want to use?", 28, TEXT, SemiBold, lines = 2)
    T("You can change this in Settings later", 15, TEXT2, lines = 2, modifier = Modifier.padding(bottom = 12.dp))
    val notes = Ic.MUSIC_NOTES to TEXT
    val tube = Ic.YOUTUBE_LOGO to VIDEO_RED
    val cards = if (first) listOf(
        Triple("Music", listOf(notes)) { app.use(Sides.Both) },
        Triple("YouTube", listOf(tube)) { app.updateSettings { it.copy(opensYoutube = true) }; app.use(Sides.Both); app.side(true) },
    ) else listOf(
        Triple("Music and YouTube", listOf(notes, tube)) { first = true },
        Triple("Only music", listOf(notes)) { app.use(Sides.Music) },
        Triple("Only YouTube", listOf(tube)) { app.use(Sides.YouTube) },
    )
    for ((label, marks, pick) in cards) {
        val src = remember { MutableInteractionSource() }
        val h = pressed(src)
        val shape = RoundedCornerShape(14.dp)
        Column(
            Modifier.fillMaxWidth().clip(shape).background(white((14 + 14 * h).toInt())).border(1.dp, HAIR, shape).tap(src) { pick() }.padding(vertical = 28.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(Modifier.height(40.dp), Arrangement.spacedBy(24.dp), Alignment.CenterVertically) { marks.forEach { (glyph, color) -> FillIcon(glyph, if (color == TEXT) 32 else 38, color) } }
            T(label, 16, TEXT, SemiBold, modifier = Modifier.padding(top = 12.dp))
        }
    }
}

private val CATEGORIES = listOf(
    Triple(Category.Profile, Ic.USER, "Your picture, name and sync"),
    Triple(Category.Appearance, Ic.PALETTE, "Background and colors"),
    Triple(Category.Music, Ic.WAVEFORM, "Sound, skipping and recommendations"),
    Triple(Category.YouTube, Ic.YOUTUBE_LOGO, "Import what you have there, dislikes"),
    Triple(Category.General, Ic.DEVICE_MOBILE, "Your files, updates and storage"),
)

@Composable
fun SettingsPage(app: AppState) = Page {
    item {
        Header("Settings")
        val s = app.lib.settings
        for ((cat, glyph, sub) in CATEGORIES.filter { (it.first != Category.Music || s.music) && (it.first != Category.YouTube || s.youtube) }) {
            val src = remember { MutableInteractionSource() }
            val h = pressed(src)
            Row(
                Modifier.bleed(12.dp).height(68.dp).clip(RoundedCornerShape(12.dp)).background(white((13 * h).toInt())).tap(src) { app.go(View.SettingsCat(cat)) }.padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)).background(white(16)), contentAlignment = Alignment.Center) { Icon(glyph, 19, TEXT) }
                Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                    T(cat.name, 16, TEXT, SemiBold)
                    T(sub, 13, TEXT2)
                }
                if (cat == Category.General && app.update is Update.Available) Box(Modifier.padding(end = 8.dp).size(8.dp).clip(CircleShape).background(app.accent))
                Icon(Ic.CARET_RIGHT, 16, MUTED)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsCatPage(app: AppState, cat: Category) {
    val s = app.lib.settings
    fun set(f: (Settings) -> Settings) = app.updateSettings(f)
    var genre by remember { mutableStateOf("") }
    LaunchedEffect(cat) { if (cat == Category.General) app.measureCache() }
    Page {
        item {
            Header(cat.name)
            when (cat) {
                Category.Profile -> {
                    ProfileSettings(app)
                    Panel("Sync") { SyncSettings(app) }
                }
                Category.Appearance -> {
                    Panel(null) {
                        SettingRow("Background", "", below = true) {
                            Segmented(s.background, listOf(Background.Aura to "Aura", Background.BlurredCover to "Blurred cover", Background.Solid to "Solid")) { v -> set { it.copy(background = v) } }
                        }
                        SettingRow("Colors", "", below = true) {
                            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                Palette.entries.forEach { p ->
                                    Swatch(p.name, if (p == Palette.Artwork) app.accent else palette(p).second, s.palette == p) { set { it.copy(palette = p) } }
                                }
                            }
                        }
                        SettingRow("Brightness", "", below = true) {
                            Slider((s.brightness - 0.2f) / 0.8f, app.accent, live = true) { v -> set { it.copy(brightness = 0.2f + v * 0.8f) } }
                        }
                    }
                    Panel("Movement and size") {
                        SettingRow("Moving background", "") { Toggle(s.motion) { set { it.copy(motion = !it.motion) } } }
                        SettingRow("React to the beat", "") { Toggle(s.beat) { set { it.copy(beat = !it.beat) } } }
                        SettingRow("Interface size", "", below = true) {
                            Segmented(s.uiScale, listOf(0.9f to "90%", 1f to "100%", 1.1f to "110%", 1.25f to "125%")) { v -> set { it.copy(uiScale = v) } }
                        }
                    }
                }
                Category.Music -> {
                    Panel("Sound") {
                        SettingRow("Even out loudness", "") { Toggle(s.level) { set { it.copy(level = !it.level) } } }
                        EqualizerRow(app)
                    }
                    Panel("Listening") {
                        SettingRow("Keep playing", "Similar songs follow the queue") { Toggle(s.keepPlaying) { set { it.copy(keepPlaying = !it.keepPlaying) } } }
                        PrivateRow(app)
                        SettingRow("Skip parts without music", "Intros and outros of music videos, from SponsorBlock") {
                            Toggle(s.skipOfftopic) { set { it.copy(skipOfftopic = !it.skipOfftopic) } }
                        }
                        ListensRow(app)
                        SettingRow("Playback speed", "", below = true) { SpeedPicker(app) }
                    }
                    Panel("Recommendations") {
                        val fb = app.lib.feedback
                        HiddenRow(app)
                        SettingRow("Blocked genres", "", below = true) {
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
                }
                Category.YouTube -> {
                    Panel("Import from YouTube") {
                        SettingRow("Everything", "") { Pill("Import", white(26), TEXT) { app.openBring() } }
                        val lib = app.lib
                        for ((_, name, n) in parts(lib.channels.size, lib.videoLists.size, lib.watchLater.size, lib.liked.size, lib.watched.size)) {
                            val what = when (name) { "Subscriptions" -> "channel"; "Playlists" -> "playlist"; else -> "video" }
                            SettingRow(name, if (n == 0) "" else count(n, what)) { Pill("Import", white(26), TEXT) { app.openBring(name) } }
                        }
                    }
                    Panel("Sound") { EqualizerRow(app) }
                    Panel("Watching") {
                        SettingRow("Show dislikes", "An estimate by returnyoutubedislike.com") { Toggle(s.dislikes) { set { it.copy(dislikes = !it.dislikes) } } }
                        // on the Music page otherwise, which isn't there
                        if (!s.music) { PrivateRow(app); HiddenRow(app) }
                    }
                }
                Category.General -> {
                    val u = app.update
                    Panel(null) {
                        SettingRow("Use", "", below = true) {
                            Segmented(s.sides ?: Sides.Both, listOf(Sides.Both to "Both", Sides.Music to "Only music", Sides.YouTube to "Only YouTube")) { app.use(it) }
                        }
                        if (s.music && s.youtube) SettingRow("Start with", "") { Segmented(s.opensYoutube, listOf(false to "Music", true to "YouTube")) { on -> set { it.copy(opensYoutube = on) } } }
                        if (s.music) ServerRow(app)
                        if (s.music) SettingRow("Your files", "") { Pill("Open", white(26), TEXT) { app.go(View.Local) } }
                        SettingRow(
                            "Sonavelt $VERSION",
                            when (u) {
                                Update.Idle -> ""
                                Update.Checking -> "Checking for a new version"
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
                        SettingRow("What's new", "") { Pill("Show", white(26), TEXT) { app.openNotices() } }
                        if (s.music) SettingRow("Downloads", "${"%.0f".format(app.downloads.bytes / 1e6)} MB") {
                            Pill("Show", white(26), TEXT) { app.go(View.Downloads) }
                        }
                        SettingRow("Replay cache", "${"%.0f".format((app.cacheBytes ?: 0L) / 1e6)} MB") {
                            Pill("Clear", white(26), TEXT) { app.clearCache() }
                        }
                        if (s.music) SettingRow("Tour", "") { Pill("Start", white(26), TEXT) { app.startTour() } }
                    }
                }
            }
            Spacer(Modifier.height(40.dp))
        }
    }
}

private const val SYNC_ABOUT = "The same library on all your devices. Encrypted, no account"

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
            Pill("Scan code", if (app.sync == null) app.accent else white(26), if (app.sync == null) INK else TEXT, Ic.QR_CODE, Modifier.fillMaxWidth()) {
                if (settling) return@Pill
                if (ContextCompat.checkSelfPermission(ctx, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) startScan()
                else camera.launch(Manifest.permission.CAMERA)
            }
            Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f).height(1.dp).background(HAIR))
                T("or", 13, MUTED, modifier = Modifier.padding(horizontal = 12.dp))
                Box(Modifier.weight(1f).height(1.dp).background(HAIR))
            }
            Input(link, "Paste the sync link", { link = it; note = null }, Modifier.fillMaxWidth(), 15, Ic.LINK, ImeAction.Go, secret = true, action = {
                if (link.isBlank()) FieldAction("Paste", white(30), TEXT) {
                    val clip = ctx.getSystemService(ClipboardManager::class.java).primaryClip
                    val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(ctx)?.toString().orEmpty()
                    if (text.isBlank()) note = "Nothing copied yet" else { link = text; join(text) }
                } else FieldAction("Join", if (settling) white(26) else app.accent, if (settling) TEXT2 else INK) { join(link) }
            }) { if (link.isNotBlank()) join(link) }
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
            if (settling) Spinner() else Pill("Turn on sync", white(26), TEXT, modifier = Modifier.fillMaxWidth()) { app.turnOnSync() }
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
    SettingRow("Sync is on", syncLine(app.syncStatus, st, app.syncAsk != null, now)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            if (app.syncStatus.running || "sync-key" in app.busy) Box(Modifier.size(40.dp), contentAlignment = Alignment.Center) { Spinner() }
            else IconBtn(Ic.ARROWS_CLOCKWISE) { app.syncNow() }
            Pill("Turn off", white(26), TEXT) { if ("sync-key" !in app.busy) app.stopSync() }
        }
    }
    val uri = st.pairUri()
    SettingRow(
        "Add a device",
        if (pair) "Anyone with this code can read your library. Only scan it with your own devices" else "Show a code to scan on another device, or a link to paste on a computer",
        below = true,
    ) {
        if (!pair) return@SettingRow Pill("Add a device", app.accent, INK, modifier = Modifier.fillMaxWidth()) { pair = true }
        Column {
            Qr(uri, 240.dp)
            Row(Modifier.padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill("Copy link", white(26), TEXT, Ic.COPY) { copySecret(ctx, uri); app.toast("Sync link copied") }
                Pill("Hide", white(26), TEXT) { pair = false }
            }
        }
    }
    JoinSync(app, "Join another device instead", "Scan or paste its code to sync with that device. Your songs here are added to its library")
    var editing by remember(st) { mutableStateOf(false) }
    if (!editing) {
        SettingRow("Relays", "Your encrypted library is kept on ${st.relays.joinToString(", ") { it.removePrefix("wss://") }}") { Pill("Edit", white(26), TEXT) { editing = true } }
        return
    }
    SettingRow("Relays", "Public Nostr servers that hold your encrypted library. One address per line", below = true) {
        Column {
            BasicTextField(
                relays, { relays = it; relaysNote = null }, Modifier.fillMaxWidth(),
                textStyle = TextStyle(fontFamily = Mono, fontSize = 13.sp, color = TEXT, lineHeight = 18.sp),
                cursorBrush = SolidColor(TEXT), minLines = 3,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
                decorationBox = { inner -> Box(Modifier.clip(RoundedCornerShape(10.dp)).background(white(16)).padding(horizontal = 14.dp, vertical = 10.dp)) { inner() } },
            )
            Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill("Save", white(26), TEXT) { app.saveRelays(relays) { note, kept -> relaysNote = note; kept?.let { relays = it; editing = false } } }
                Pill("Cancel", white(26), TEXT) { relays = st.relays.joinToString("\n"); relaysNote = null; editing = false }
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
