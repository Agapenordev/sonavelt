// The search bar and what moves while things load: the desktop's search animation, placeholders and entrances.
package app.sonavelt

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.layout.layout
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.sin

/** Fast at first, settling gently: what enters the screen moves like this. */
val EaseOut = CubicBezierEasing(0.22f, 1f, 0.36f, 1f)

/** Play or pause, drawn so its weight sits in the middle of the round button behind it; a font's triangle doesn't. */
@Composable
fun PlayMark(playing: Boolean, size: Dp, color: Color) = Canvas(Modifier.size(size)) {
    val s = this.size.minDimension
    val c = center
    if (playing) {
        val bar = Size(s * 0.26f, s * 0.84f)
        for (x in listOf(-0.36f, 0.10f)) drawRoundRect(color, Offset(c.x + s * x, c.y - bar.height / 2), bar, CornerRadius(s * 0.07f))
        return@Canvas
    }
    val round = s * 0.12f
    val w = s * 0.72f - round
    val h = s * 0.88f - round
    // the middle of a triangle is a third of the way from its base, so half of that offset reads as centered
    val left = c.x - w / 2 + w / 12
    val path = Path().apply {
        moveTo(left, c.y - h / 2)
        lineTo(left + w, c.y)
        lineTo(left, c.y + h / 2)
        close()
    }
    drawPath(path, color, style = Fill)
    drawPath(path, color, style = Stroke(round, cap = StrokeCap.Round, join = StrokeJoin.Round))
}

/** Lets a row reach `by` past the page's margins, so its highlight has room and what's in it lines up with the page. */
fun Modifier.bleed(by: Dp) = layout { m, c ->
    val px = by.roundToPx()
    val p = m.measure(c.copy(minWidth = c.maxWidth + 2 * px, maxWidth = c.maxWidth + 2 * px))
    layout(c.maxWidth, p.height) { p.place(-px, 0) }
}

/** Fades and rises in, each item of a list a little after the last. `since`: when the list arrived; one that was
 *  there already stays put. */
@Composable
fun Modifier.rise(since: Long, i: Int): Modifier {
    val a = remember(since) { Animatable(if (System.nanoTime() - since > 500_000_000L) 1f else 0f) }
    LaunchedEffect(since) { if (a.value < 1f) a.animateTo(1f, tween(360, 40 * i.coerceAtMost(8), EaseOut)) }
    return graphicsLayer { alpha = a.value; translationY = (1 - a.value) * 12.dp.toPx() }
}

// ---------- search ----------

/** "Search Songs", typed and deleted, then stations, then files: the desktop's prompt. */
fun searchHint(time: Float): String {
    val words = listOf("Search Songs", "Search Stations", "Search Files")
    val step = time.coerceAtLeast(0f) / 3.2f
    val word = words[step.toInt() % words.size]
    val t = (step - step.toInt()) * 3.2f
    val letters = minOf(t / 0.095f, (3.2f - t) / 0.065f).toInt().coerceAtLeast(0)
    return word.take("Search ".length + letters)
}

/** The Search page's bar: it lights up when you type, and says what it finds while it waits. */
@Composable
fun SearchField(app: AppState, onGo: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val focused by src.collectIsFocusedAsState()
    val f by animateFloatAsState(if (focused) 1f else 0f, tween(200), label = "search")
    val accent = app.accent
    val shape = RoundedCornerShape(16.dp)
    BasicTextField(
        app.ytQuery, { app.ytQuery = it }, Modifier.fillMaxWidth(), singleLine = true, interactionSource = src,
        textStyle = TextStyle(fontFamily = Sans, fontSize = 17.sp, color = TEXT),
        cursorBrush = SolidColor(accent),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onAny = { onGo() }),
        decorationBox = { inner ->
            Row(
                Modifier.height(54.dp).clip(shape).background(white((17 + 5 * f).toInt())).border((1 + 0.5f * f).dp, lerp(white(32), accent, f), shape).padding(start = 16.dp, end = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Ic.MAGNIFYING_GLASS, 20, lerp(TEXT2, accent, f))
                Box(Modifier.weight(1f).padding(start = 12.dp), contentAlignment = Alignment.CenterStart) {
                    if (app.ytQuery.isEmpty()) if (focused) T("Songs, stations and your files", 17, MUTED) else Hint(accent)
                    inner()
                }
                if (app.ytQuery.isNotEmpty()) IconBtn(Ic.X, iconSize = 17) { app.ytQuery = "" }
            }
        },
    )
}

@Composable
private fun Hint(accent: Color) = Row(verticalAlignment = Alignment.CenterVertically) {
    val t by produceState(0f) { val from = withFrameNanos { it }; while (true) { value = withFrameNanos { (it - from) / 1e9f }; delay(30) } }
    T(searchHint(t), 17, TEXT2)
    Box(Modifier.padding(start = 2.dp).size(1.5.dp, 19.dp).graphicsLayer { alpha = 0.65f + 0.35f * cos(t * 5f) }.background(accent))
}

/** While a search runs: a lens gliding over a waveform, making the bars under it larger. */
@Composable
fun Searching(accent: Color) {
    val t by produceState(0f) { val from = withFrameNanos { it }; while (true) withFrameNanos { value = (it - from) / 1e9f } }
    Canvas(Modifier.fillMaxWidth().height(220.dp).semantics { contentDescription = "Searching" }) {
        val lens = center + Offset(sin(t * 2.4f) * 42.dp.toPx(), 0f)
        for (i in -12..12) {
            val x = center.x + i * 7.dp.toPx()
            val d = (abs(x - lens.x) / 24.dp.toPx()).coerceAtMost(1f)
            val size = Size(3.5.dp.toPx(), (4 + (7 + 20 * (1 - d)) * abs(sin(t * 4f + i * 0.88f))).dp.toPx())
            val col = lerp(accent, TEXT2, d)
            drawRoundRect(col.copy(alpha = col.alpha * (1 - abs(i) / 18f)), Offset(x - size.width / 2, center.y - size.height / 2), size, CornerRadius(2.dp.toPx()))
        }
        drawCircle(accent, 24.dp.toPx(), lens, style = Stroke(3.dp.toPx()))
        val a = 17.dp.toPx()
        val b = 30.dp.toPx()
        drawLine(accent, lens + Offset(a, a), lens + Offset(b, b), 4.dp.toPx(), StrokeCap.Round)
    }
}

// ---------- placeholders ----------

/** A slow breath, so a page still loading doesn't look broken. */
@Composable
private fun Modifier.breathe(): Modifier {
    val t by rememberInfiniteTransition(label = "ghost").animateFloat(0f, 2 * PI.toFloat(), infiniteRepeatable(tween(2600, easing = LinearEasing), RepeatMode.Restart), label = "breath")
    return graphicsLayer { alpha = 0.72f + 0.28f * sin(t) }
}

@Composable
private fun Line(modifier: Modifier) = Box(modifier.clip(RoundedCornerShape(4.dp)).background(white(12)))

/** Where cards will be while they load, in the grid they'll fill: round for artists, wide for videos. */
@Composable
fun Loading(rows: Int = 2, round: Boolean = false) = BoxWithConstraints(Modifier.fillMaxWidth().breathe()) {
    val (cols, w) = cardColumns(maxWidth, 150.dp, 16.dp)
    Column(verticalArrangement = Arrangement.spacedBy(20.dp)) {
        repeat(rows) {
            Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                repeat(cols) {
                    Column(Modifier.width(w), horizontalAlignment = if (round) Alignment.CenterHorizontally else Alignment.Start) {
                        Box(Modifier.fillMaxWidth().aspectRatio(1f).clip(if (round) CircleShape else RoundedCornerShape(14.dp)).background(white(18)))
                        Line(Modifier.padding(top = 14.dp).width(w * 0.7f).height(11.dp))
                        Line(Modifier.padding(top = 8.dp).width(w * 0.45f).height(9.dp))
                    }
                }
            }
        }
    }
}

/** Where songs will be while they load. */
@Composable
fun LoadingRows(n: Int = 6) = Column(Modifier.fillMaxWidth().breathe()) {
    repeat(n) { i ->
        Row(Modifier.height(ROW_H.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(48.dp).clip(RoundedCornerShape(8.dp)).background(white(18)))
            Column(Modifier.padding(start = 14.dp)) {
                Line(Modifier.width((150 + 37 * i % 80).dp).height(11.dp))
                Line(Modifier.padding(top = 8.dp).width((90 + 23 * i % 50).dp).height(9.dp))
            }
        }
    }
}
