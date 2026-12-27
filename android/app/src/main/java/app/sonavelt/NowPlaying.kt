// Now playing: the cover across the top of the screen, fading into the page, with the song, the line being sung,
// the time and the controls below; or the song's lyrics, opened from the sung line or the menu. Port of main.rs's now_playing and
// lyrics, laid out for a phone.
package app.sonavelt

import android.content.ClipData
import android.content.ClipboardManager
import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

@Composable
fun NowPlayingPage(app: AppState) {
    val t = app.current
    var lyricsOn by remember { mutableStateOf(false) }
    var more by remember { mutableStateOf(false) }
    val lyrics = t?.let { app.lyrics[it.key] }
    when {
        t == null -> Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(horizontal = 20.dp)) {
            TopBar(app)
            NothingPlaying(app)
        }
        lyricsOn && lyrics != null -> {
            BackHandler { lyricsOn = false }
            LyricsPage(app, t, lyrics) { lyricsOn = false }
        }
        else -> BoxWithConstraints(Modifier.fillMaxSize()) {
            // the cover takes what the controls leave, a little taller than wide on a tall phone
            val coverH = (maxHeight - 340.dp).coerceIn(maxWidth * 0.8f, maxWidth * 1.3f)
            Box(Modifier.fillMaxWidth().height(coverH)) { BigCover(t) }
            Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().navigationBarsPadding().padding(horizontal = 24.dp).padding(bottom = 8.dp)) {
                SongTitle(app, t) { more = true }
                if (t.isRadio) OnAir(app) else if (lyrics?.synced == true) SungLine(app, t, lyrics) { lyricsOn = true }
                Spacer(Modifier.height(8.dp))
                Playbar(app, t)
            }
            Box(Modifier.statusBarsPadding().padding(horizontal = 8.dp)) { TopBar(app) }
        }
    }
    if (more && t != null) { BackHandler { more = false }; MoreSheet(app, t, lyrics?.let { { lyricsOn = true } }) { more = false } }
}

/** Back to where you were. */
@Composable
private fun TopBar(app: AppState) {
    Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        IconBtn(Ic.CARET_DOWN, iconSize = 22) { app.back() }
    }
}

/** The cover from edge to edge, its lower part fading into the page behind it; darker at the top for the buttons. */
@Composable
private fun BigCover(t: Track) {
    Box(
        Modifier.fillMaxSize().graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }.drawWithContent {
            drawContent()
            drawRect(Brush.verticalGradient(0f to black(110), 0.22f to Color.Transparent))
            drawRect(Brush.verticalGradient(0.55f to Color.Black, 1f to Color.Transparent), blendMode = BlendMode.DstIn)
        },
    ) { ArtImage(t, 0, Modifier.fillMaxSize(), ArtCache.HI) }
}

/** The song and who sings it (which opens their page), with the heart and the menu beside it. */
@Composable
private fun SongTitle(app: AppState, t: Track, more: () -> Unit) {
    val (title, artist) = shown(t)
    Row(verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            T(title, 24, TEXT, SemiBold, lines = 2)
            val sub = t.album?.let { "$artist · $it" } ?: artist
            T(sub, 16, TEXT2, modifier = Modifier.padding(top = 2.dp).then(if (!t.isRadio && artist.isNotBlank()) Modifier.tap { app.go(View.Artist(singer(t))) } else Modifier))
        }
        Spacer(Modifier.size(8.dp))
        Round { HeartBtn(app.lib.isFav(t), 20) { app.toggleFav(t) } }
        Spacer(Modifier.size(8.dp))
        Round { IconBtn(Ic.DOTS_THREE, size = 40.dp, iconSize = 20, onClick = more) }
    }
}

@Composable
private fun Round(content: @Composable () -> Unit) = Box(Modifier.clip(CircleShape).background(white(16))) { content() }

/** What the station is playing now, and a way to find it on YouTube. */
@Composable
private fun OnAir(app: AppState) {
    val now = app.radioNow ?: return
    Row(Modifier.fillMaxWidth().padding(top = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            T("On air", 12, MUTED, Mono)
            T(now, 16, TEXT, SemiBold, lines = 2)
        }
        Pill("Find on YouTube", white(26), TEXT, Ic.YOUTUBE_LOGO) { app.searchTab = SearchTab.Songs; app.search(now) }
    }
}

/** The line being sung right now; a tap opens the lyrics. */
@Composable
private fun SungLine(app: AppState, t: Track, l: Lyrics, open: () -> Unit) {
    val pos = rememberPosition(app, 200)
    val i = sungIndex(app, t, l, pos)
    val now = i?.let { l.lines[it].second }?.takeIf { it.isNotBlank() }
    // between lines (or before the first): the next one, dimmed
    val line = now ?: l.lines.drop((i ?: -1) + 1).firstOrNull { it.second.isNotBlank() }?.second ?: return
    Row(Modifier.fillMaxWidth().padding(top = 12.dp).heightIn(min = 32.dp).tap(onClick = open), verticalAlignment = Alignment.CenterVertically) {
        val words = i?.takeIf { now != null }?.let { l.words.getOrNull(it) }.orEmpty()
        if (words.isNotEmpty()) SungText(line, words, 15, Sans, 1, Modifier.weight(1f, fill = false)) { intoLine(app, t, l, i!!) }
        else T(line, 15, if (now != null) TEXT else TEXT2, modifier = Modifier.weight(1f, fill = false))
        Icon(Ic.CARET_RIGHT, 14, TEXT2, Modifier.padding(start = 6.dp))
    }
}

/** Which synced line is sung at `pos`, shown a moment early so the eye is there when the voice is. */
private fun sungIndex(app: AppState, t: Track, l: Lyrics, pos: Double): Int? =
    if (l.synced) l.lines.indexOfLast { app.lyricTime(t, it.first) <= pos + 0.3 }.takeIf { it >= 0 } else null

/** How far into line `i` the song is, in the recording's seconds. */
private fun intoLine(app: AppState, t: Track, l: Lyrics, i: Int) = (app.position() + 0.08 - app.lyricTime(t, l.lines[i].first)) / l.pace

/** The time, then shuffle, back, play, forward and repeat. */
@Composable
private fun Playbar(app: AppState, t: Track) {
    val pos = rememberPosition(app)
    val dur = app.duration()
    if (t.isRadio) {
        Row(Modifier.height(28.dp), verticalAlignment = Alignment.CenterVertically) { LiveMark(app) }
    } else {
        Slider(dur?.let { (pos / it).toFloat() } ?: 0f, app.accent) { f -> dur?.let { app.seek(f * it) } }
        Row(Modifier.fillMaxWidth()) {
            T(if (app.loading()) "--:--" else fmtTime(pos), 12, TEXT2, modifier = Modifier.weight(1f))
            T(if (app.loading()) "Loading" else dur?.let(::fmtTime) ?: "--:--", 12, TEXT2)
        }
    }
    Row(Modifier.fillMaxWidth().padding(vertical = 12.dp), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
        IconBtn(Ic.SHUFFLE, if (app.shuffle) ON else null, 44.dp, 21) { app.toggleShuffle() }
        Transport(Ic.SKIP_BACK, 32, 56.dp) { app.prev() }
        if (app.loading()) Spinner(72.dp) else Transport(if (app.playing) Ic.PAUSE else Ic.PLAY, 52, 72.dp) { app.togglePlay() }
        Transport(Ic.SKIP_FORWARD, 32, 56.dp) { app.next() }
        IconBtn(if (app.repeat == Repeat.One) Ic.REPEAT_ONCE else Ic.REPEAT, if (app.repeat != Repeat.Off) ON else null, 44.dp, 21) { app.cycleRepeat() }
    }
}

/** A big filled control without a button around it, pressing in a little when touched. */
@Composable
private fun Transport(glyph: String, size: Int, box: Dp, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Box(Modifier.size(box).clip(CircleShape).tap(src, onClick = onClick), contentAlignment = Alignment.Center) {
        Box(Modifier.scale(1f - 0.08f * h)) { FillIcon(glyph, size, lerp(TEXT, TEXT2, h)) }
    }
}

/** While the first audio is on its way, in the play button's place. */
@Composable
private fun Spinner(box: Dp) {
    val t by produceState(0f) { while (true) withFrameNanos { value = it / 1e9f } }
    Box(Modifier.size(box), contentAlignment = Alignment.Center) {
        Canvas(Modifier.size(box * 0.45f)) { drawArc(TEXT, t * 290f, 250f, false, style = androidx.compose.ui.graphics.drawscope.Stroke(3.dp.toPx())) }
    }
}

/** The lyrics on their own page: the song at the top, the words filling the screen, the time and controls below. */
@Composable
private fun LyricsPage(app: AppState, t: Track, l: Lyrics, close: () -> Unit) {
    val (title, artist) = shown(t)
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(horizontal = 20.dp)) {
        Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.tap(onClick = close)) { ArtImage(t, 8, Modifier.size(48.dp)) }
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                T(title, 16, TEXT, SemiBold)
                T(artist, 14, TEXT2)
            }
            IconBtn(Ic.CARET_DOWN, iconSize = 22, onClick = close)
        }
        Box(Modifier.weight(1f).fillMaxWidth()) { Words(app, t, l) }
        Playbar(app, t)
    }
}

/** Each line large; the one being sung bright, those before it dimmer than those to come. A tap on a line goes there. */
@Composable
private fun Words(app: AppState, t: Track, l: Lyrics) {
    val pos = rememberPosition(app, 100)
    val cur = sungIndex(app, t, l, pos)
    val state = rememberLazyListState()
    val lead = with(LocalDensity.current) { 140.dp.roundToPx() }
    LaunchedEffect(cur) { cur?.let { state.animateScrollToItem(it, -lead) } }
    LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(top = 24.dp, bottom = 240.dp), verticalArrangement = Arrangement.spacedBy(14.dp)) {
        itemsIndexed(l.lines) { i, (ts, line) ->
            if (line.isBlank()) { Spacer(Modifier.height(4.dp)); return@itemsIndexed }
            val seek = Modifier.tap { app.seek(app.lyricTime(t, ts)) }
            val words = l.words.getOrNull(i).orEmpty()
            if (l.synced && cur == i && words.isNotEmpty()) {
                SungText(line, words, 28, SemiBold, 6, seek) { intoLine(app, t, l, i) }
                return@itemsIndexed
            }
            val target = when {
                !l.synced -> TEXT
                cur == i -> TEXT
                cur != null && i < cur -> white(64)
                else -> white(110)
            }
            val col by animateColorAsState(target, tween(250), label = "line")
            T(line, if (l.synced) 28 else 20, col, SemiBold, lines = 6, modifier = if (l.synced) seek else Modifier)
        }
    }
}

/** What else there is to do with the song: its words, a playlist, its artist; the queue and a private session. */
@Composable
private fun MoreSheet(app: AppState, t: Track, lyrics: (() -> Unit)?, close: () -> Unit) {
    val ctx = LocalContext.current
    var lists by remember { mutableStateOf(false) }
    val artist = shown(t).second
    Sheet(close) {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(bottom = 8.dp)) {
            ArtImage(t, 8, Modifier.size(48.dp))
            Column(Modifier.padding(start = 12.dp)) {
                T(shown(t).first, 15, TEXT, SemiBold, lines = 2)
                T(artist, 13, TEXT2)
            }
        }
        if (lists) {
            val names = app.lib.playlists.keys.toList()
            NewListField { n -> close(); app.addToPlaylist(n, t); app.toast("Added to $n") }
            LazyColumn(Modifier.heightIn(max = 360.dp)) {
                items(names) { n -> MenuItem(Ic.PLAYLIST, n) { close(); app.addToPlaylist(n, t); app.toast("Added to $n") } }
            }
            return@Sheet
        }
        lyrics?.let { open -> MenuItem(Ic.MICROPHONE_STAGE, "Lyrics") { close(); open() } }
        if (!t.isRadio) MenuItem(Ic.LIST_PLUS, "Add to playlist") { lists = true }
        if (!t.isRadio && artist.isNotBlank()) MenuItem(Ic.USER, "Go to artist") { close(); app.go(View.Artist(singer(t))) }
        (app.lyrics[t.key])?.let { l ->
            MenuItem(Ic.COPY, "Copy lyrics") {
                ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Lyrics", l.lines.joinToString("\n") { it.second }))
                close()
                app.toast("Lyrics copied")
            }
        }
        MenuItem(Ic.QUEUE, "Queue") { close(); app.go(View.Queue) }
        MenuItem(Ic.EQUALIZER, "Equalizer") { close(); app.go(View.Equalizer) }
        if (!t.isRadio) MenuItem(Ic.SPARKLE, "Play similar songs") { close(); app.playSimilar(t) }
        MenuItem(Ic.EYE_SLASH, if (app.private) "End private session" else "Private session") { close(); app.togglePrivate() }
    }
}

@Composable
private fun NothingPlaying(app: AppState) = Column(Modifier.fillMaxSize()) {
    EmptyState(app, Ghost.Records, "Nothing playing", listOf(Go.Search, Go.Radio))
    Spacer(Modifier.height(24.dp))
    val recent = app.lib.recent.toList()
    if (recent.isNotEmpty()) T("Recently played", 15, TEXT2, SemiBold, modifier = Modifier.padding(bottom = 8.dp))
    LazyColumn { itemsIndexed(recent) { i, _ -> TrackRow(app, recent, i, View.NowPlaying, false, false) } }
}
