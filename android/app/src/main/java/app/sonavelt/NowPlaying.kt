// Now playing: the cover with its beat ring, or the song's lyrics when the mic is on with its beat ring; then the song,
// its controls and private session. Port of main.rs's now_playing and lyrics, stacked for a phone.
package app.sonavelt

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import kotlin.math.exp
import kotlin.math.round

@Composable
fun NowPlayingPage(app: AppState) {
    val t = app.current
    var lyricsOn by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(horizontal = 20.dp)) {
        Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconBtn(Ic.CARET_DOWN) { app.back() }
            T("Now playing", 12, MUTED, Mono, modifier = Modifier.weight(1f).padding(horizontal = 8.dp))
            // speed is for songs; a station always plays live
            if (t != null && !t.isRadio) {
                val v = app.lib.settings.speed
                T(speedLabel(v), 13, if (v != 1f) app.accent else TEXT2, Mono, modifier = Modifier.tap {
                    app.updateSettings { it.copy(speed = SPEEDS[(SPEEDS.indexOf(v) + 1) % SPEEDS.size]) }
                }.padding(horizontal = 10.dp, vertical = 10.dp))
            }
            if (t != null && app.lyrics[t.key] != null) IconBtn(Ic.MICROPHONE_STAGE, if (lyricsOn) app.accent else null) { lyricsOn = !lyricsOn }
            IconBtn(Ic.EYE_SLASH, if (app.private) app.accent else null) { app.togglePrivate() }
            IconBtn(Ic.QUEUE) { app.go(View.Queue) }
        }
        Box(Modifier.weight(1f).fillMaxWidth().padding(vertical = 12.dp), contentAlignment = Alignment.Center) {
            when {
                t == null -> NothingPlaying(app)
                lyricsOn && app.lyrics[t.key] != null -> LyricsView(app, app.lyrics[t.key]!!)
                else -> Cover(app, t)
            }
        }
        if (t != null) Controls(app, t)
    }
}

@Composable
private fun NothingPlaying(app: AppState) = Column(Modifier.fillMaxSize()) {
    T("Nothing playing", 36, TEXT, Serif)
    Spacer(Modifier.height(24.dp))
    T("Recently played", 15, TEXT2, SemiBold, modifier = Modifier.padding(bottom = 8.dp))
    val recent = app.lib.recent.toList()
    LazyColumn { itemsIndexed(recent) { i, _ -> TrackRow(app, recent, i, View.NowPlaying, false, false) } }
}

@Composable
private fun Cover(app: AppState, t: Track) = BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
    val side = minOf(maxWidth, maxHeight) - 16.dp
    Box(contentAlignment = Alignment.Center) {
        // beat: a thin accent ring that breathes with the level
        if (app.playing) Canvas(Modifier.size(side + 24.dp)) {
            val grow = (6 + 4 * app.level).dp.toPx()
            val ring = side.toPx() + 2 * grow
            drawRoundRect(
                app.accent.copy(alpha = 0.25f + 0.5f * app.level), Offset((size.width - ring) / 2, (size.height - ring) / 2), Size(ring, ring),
                CornerRadius(22.dp.toPx()), style = androidx.compose.ui.graphics.drawscope.Stroke(1.5.dp.toPx()),
            )
        }
        ArtImage(t, 18, Modifier.size(side).shadow(24.dp, RoundedCornerShape(18.dp), ambientColor = black(140), spotColor = black(140)), hi = true)
    }
}

@Composable
private fun ColumnScope.Controls(app: AppState, t: Track) {
    val accent = app.accent
    Row(verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            T(shown(t).first, 30, TEXT, Serif, lines = 2)
            T(shown(t).second, 15, TEXT2)
        }
        HeartBtn(app.lib.isFav(t), 22) { app.toggleFav(t) }
    }
    app.radioNow?.takeIf { t.isRadio }?.let { now ->
        Spacer(Modifier.height(10.dp))
        T("On air", 12, MUTED, Mono)
        T(now, 17, TEXT, SemiBold, lines = 2)
        Box(Modifier.padding(top = 8.dp)) {
            Pill("Find on YouTube", white(26), TEXT, Ic.YOUTUBE_LOGO) { app.searchTab = SearchTab.Songs; app.search(now) }
        }
    }
    Spacer(Modifier.height(12.dp))
    val pos = rememberPosition(app)
    val dur = app.duration()
    if (t.isRadio) {
        Row(Modifier.height(28.dp), verticalAlignment = Alignment.CenterVertically) {
            Canvas(Modifier.size(8.dp)) { drawCircle(accent) }
            T("Live", 12, TEXT2, modifier = Modifier.padding(start = 8.dp))
        }
    } else {
        Slider(dur?.let { (pos / it).toFloat() } ?: 0f, accent) { f -> dur?.let { app.seek(f * it) } }
    }
    Row(Modifier.fillMaxWidth()) {
        T(if (app.loading()) "--:--" else fmtTime(pos), 11, MUTED, Mono, modifier = Modifier.weight(1f))
        T(if (app.loading()) "loading" else if (t.isRadio) "" else dur?.let(::fmtTime) ?: "--:--", 11, MUTED, Mono)
    }
    Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
        IconBtn(Ic.SHUFFLE, if (app.shuffle) accent else null, 48.dp, 22) { app.toggleShuffle() }
        IconBtn(Ic.SKIP_BACK, null, 48.dp, 24) { app.prev() }
        PlayBtn(app.playing, app.loading(), 68.dp) { app.togglePlay() }
        IconBtn(Ic.SKIP_FORWARD, null, 48.dp, 24) { app.next() }
        IconBtn(if (app.repeat == Repeat.One) Ic.REPEAT_ONCE else Ic.REPEAT, if (app.repeat != Repeat.Off) accent else null, 48.dp, 22) { app.cycleRepeat() }
    }
}

@Composable
private fun LyricsView(app: AppState, l: Lyrics) {
    val pos = rememberPosition(app, 100) + 0.3
    val cur = if (l.synced) l.lines.indexOfLast { it.first <= pos }.takeIf { it >= 0 } else null
    val state = rememberLazyListState()
    val half = with(LocalDensity.current) { 120.dp.roundToPx() }
    LaunchedEffect(cur) { cur?.let { state.animateScrollToItem(it, -half) } }
    LazyColumn(Modifier.fillMaxSize(), state, contentPadding = PaddingValues(vertical = 160.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        itemsIndexed(l.lines) { i, (ts, line) ->
            if (line.isEmpty()) { Spacer(Modifier.height(8.dp)); return@itemsIndexed }
            val col = when {
                cur == i -> TEXT
                cur != null && i < cur -> white(70)
                l.synced -> white(110)
                else -> TEXT2
            }
            T(line, if (l.synced) 28 else 22, col, Serif, lines = 6, modifier = if (l.synced) Modifier.tap { app.seek(ts) } else Modifier)
        }
    }
}
