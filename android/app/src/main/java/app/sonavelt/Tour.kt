// The first-run tour: the screen dims, a light moves from place to place, and a card says what each
// one is for. Skippable at any step, and started again from Settings › App. Port of tour.rs.
package app.sonavelt

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/** One stop: the place it lights up (a name in `AppState.marks`), its title and what it says. */
private val STEPS = listOf(
    Triple(null, "Welcome to Sonavelt", "A quick look around before you start. It takes half a minute, and you can skip it"),
    Triple("sides", "Music and YouTube", "This button turns Sonavelt into a place for YouTube videos, and back. Each keeps its own pages and history"),
    Triple("tab-search", "Find any song", "Search YouTube for songs, artists and albums. Pick one and it plays in a second or two"),
    Triple("tab-radio", "Tune in to radio", "Thousands of stations from around the world, with the song on air when the station shares it"),
    Triple("tab-discover", "Your music, sorted", "Artists, songs and albums from what you play, with new ones picked for you"),
    Triple("tab-library", "Your library", "Favorites, playlists and what you played. Press + to make a playlist or import one from Spotify, YouTube or a file"),
    Triple("dock", "The player", "Play, pause and skip. Tap the song to open Now playing, with lyrics in time with the music"),
    Triple("settings", "Make it yours", "Your picture, the sound and the background are in Settings"),
)

@Composable
fun TourOverlay(app: AppState, step: Int) {
    // a stop whose place isn't on screen (no song in the player yet) is left out
    val stops = STEPS.filter { it.first == null || app.marks[it.first] != null }
    val (place, title, words) = stops.getOrNull(step) ?: return LaunchedEffect(Unit) { app.endTour() }
    val last = step == stops.lastIndex
    BackHandler { app.endTour() }
    BoxWithConstraints(Modifier.fillMaxSize().tap {}) {
        val d = LocalDensity.current
        val screen = with(d) { Rect(0f, 0f, maxWidth.toPx(), maxHeight.toPx()) }
        val target = place?.let { app.marks[it] }?.inflate(with(d) { 6.dp.toPx() })
        // the lit area glides from stop to stop; the first, with nothing lit, is a hole in the middle that closes
        val hole = remember { listOf(Animatable(screen.center.x), Animatable(screen.center.y), Animatable(0f), Animatable(0f)) }
        LaunchedEffect(target) {
            val to = target ?: Rect(screen.center, 0f)
            listOf(to.center.x, to.center.y, to.width, to.height).forEachIndexed { i, v -> launch { hole[i].animateTo(v, tween(420)) } }
        }
        val card = remember(step) { Animatable(0f) }
        LaunchedEffect(step) { card.animateTo(1f, tween(320)) }
        Canvas(Modifier.fillMaxSize()) {
            val r = Rect(Offset(hole[0].value - hole[2].value / 2, hole[1].value - hole[3].value / 2), androidx.compose.ui.geometry.Size(hole[2].value, hole[3].value))
            val path = Path().apply {
                fillType = PathFillType.EvenOdd
                addRect(Rect(Offset.Zero, size))
                if (r.width > 1f) addRoundRect(RoundRect(r, CornerRadius(14.dp.toPx())))
            }
            drawPath(path, black(190))
            if (r.width > 1f) drawRoundRect(white(60), r.topLeft, r.size, CornerRadius(14.dp.toPx()), style = Stroke(1.5.dp.toPx()))
        }
        // the card above the light when it is low on the screen, else under it
        val below = target == null || target.center.y < screen.height / 2
        val y = with(d) {
            when {
                target == null -> (screen.height * 0.32f).roundToInt()
                below -> (target.bottom + 16.dp.toPx()).roundToInt()
                else -> 0
            }
        }
        Box(
            Modifier.fillMaxSize().padding(horizontal = 20.dp),
            contentAlignment = if (below) Alignment.TopCenter else Alignment.BottomCenter,
        ) {
            val lift = with(d) { if (below) 0 else (screen.height - target!!.top + 16.dp.toPx()).roundToInt() }
            Column(
                Modifier.offset { IntOffset(0, if (below) y else -lift) }.widthIn(max = 420.dp).fillMaxWidth()
                    .graphicsLayer { alpha = card.value; translationY = 10.dp.toPx() * (1 - card.value) }
                    .clip(RoundedCornerShape(16.dp)).background(MENU).border(1.dp, HAIR, RoundedCornerShape(16.dp)).padding(20.dp),
            ) {
                T("${step + 1} of ${stops.size}", 11, MUTED, Mono)
                Spacer(Modifier.height(6.dp))
                T(title, 28, TEXT, Serif, lines = 2)
                Spacer(Modifier.height(4.dp))
                T(words, 15, TEXT2, lines = 4)
                Spacer(Modifier.height(18.dp))
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End), verticalAlignment = Alignment.CenterVertically) {
                    if (!last) T("Skip", 15, TEXT2, modifier = Modifier.tap { app.endTour() }.padding(horizontal = 12.dp, vertical = 10.dp))
                    Pill(if (last) "Done" else if (step == 0) "Show me" else "Next", app.accent, INK) { if (last) app.endTour() else app.tour = step + 1 }
                }
            }
        }
    }
}
