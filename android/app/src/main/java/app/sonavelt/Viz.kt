// Backgrounds (aura color field, blurred cover), theme palettes, the small "playing" equalizer,
// fallback covers and the spectrum analyzer's bands. Port of viz.rs.
package app.sonavelt

import android.graphics.Bitmap
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.log10
import kotlin.math.log2
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.sin
import kotlin.math.sqrt

/** 16-cell color grid and accent for a palette preset. */
fun palette(p: Palette): Pair<List<Color>, Color> {
    val (h1, h2, s, accent) = when (p) {
        Palette.Artwork, Palette.Midnight -> listOf(0.64f, 0.75f, 0.55f, Color(150, 180, 255))
        Palette.Ember -> listOf(0.03f, 0.08f, 0.6f, Color(255, 178, 122))
        Palette.Forest -> listOf(0.38f, 0.47f, 0.5f, Color(155, 227, 176))
        Palette.Rose -> listOf(0.92f, 0.83f, 0.5f, Color(255, 158, 196))
        Palette.Mono -> listOf(0f, 0f, 0f, Color(232, 232, 232))
    }
    val grid = List(16) { i ->
        val k = ((i * 7 + 3) % 16) / 16f // scrambled, so the field isn't a plain gradient
        val h = if (i % 3 == 0) h2 as Float else h1 as Float
        hsv(h, (s as Float) * (0.6f + 0.4f * k), 0.14f + 0.12f * k)
    }
    return grid to accent as Color
}

private const val N = 18 // field resolution; bilinear scaling smooths it like the desktop's mesh

/** The color field behind everything, easing toward each new cover's colors. */
class Aura {
    private val cur = FloatArray(48).also { a -> palette(Palette.Midnight).first.forEachIndexed { i, c -> a[i * 3] = c.red; a[i * 3 + 1] = c.green; a[i * 3 + 2] = c.blue } }
    var accent: Color = palette(Palette.Midnight).second
        private set
    private val pixels = IntArray((N + 1) * (N + 1))
    private val bitmap = Bitmap.createBitmap(N + 1, N + 1, Bitmap.Config.ARGB_8888)
    val image: ImageBitmap = bitmap.asImageBitmap()

    /** Ease toward new colors so track and theme changes cross-fade. */
    fun update(grid: List<Color>, target: Color, dt: Float) {
        val k = 1f - exp(-dt * 1.8f)
        grid.forEachIndexed { i, c ->
            cur[i * 3] += (c.red - cur[i * 3]) * k; cur[i * 3 + 1] += (c.green - cur[i * 3 + 1]) * k; cur[i * 3 + 2] += (c.blue - cur[i * 3 + 2]) * k
        }
        accent = lerp(accent, target, k)
    }

    /** Render the field for time `t` (pass a constant to freeze it) at brightness `gain` into `image`. */
    fun render(t: Float, gain: Float) {
        fun smooth(f: Float) = f * f * (3 - 2 * f)
        for (j in 0..N) for (i in 0..N) {
            val u = i / N.toFloat()
            val v = j / N.toFloat()
            val su = u + 0.08f * sin(t * 0.07f + v * 3.1f) + 0.04f * cos(t * 0.11f + u * 5f)
            val sv = v + 0.08f * cos(t * 0.05f + u * 2.7f)
            val x = (su * 3).coerceIn(0f, 3f)
            val y = (sv * 3).coerceIn(0f, 3f)
            val x0 = floor(x).toInt().coerceAtMost(2)
            val y0 = floor(y).toInt().coerceAtMost(2)
            val fx = smooth(x - x0)
            val fy = smooth(y - y0)
            val shade = gain * (1f - 0.55f * v.pow(1.6f)) // darker toward the player
            var argb = 0xFF shl 24
            for (ch in 0..2) {
                fun g(xx: Int, yy: Int) = cur[(yy * 4 + xx) * 3 + ch]
                val top = g(x0, y0) * (1 - fx) + g(x0 + 1, y0) * fx
                val bot = g(x0, y0 + 1) * (1 - fx) + g(x0 + 1, y0 + 1) * fx
                val c = ((top * (1 - fy) + bot * fy) * shade * 255).toInt().coerceIn(0, 255)
                argb = argb or (c shl (16 - ch * 8))
            }
            pixels[j * (N + 1) + i] = argb
        }
        bitmap.setPixels(pixels, 0, N + 1, 0, 0, N + 1, N + 1)
    }
}

fun DrawScope.paintAura(aura: Aura) {
    drawRect(INK)
    drawImage(aura.image, IntOffset.Zero, IntSize(aura.image.width, aura.image.height), IntOffset.Zero, IntSize(size.width.toInt() + 1, size.height.toInt() + 1), filterQuality = FilterQuality.Low)
}

/** The artwork stretched from a tiny texture: bilinear filtering does the blur for free. */
fun DrawScope.blurredCover(img: ImageBitmap, t: Float, gain: Float) {
    drawRect(INK)
    val side = max(size.width, size.height) * 1.25f
    val drift = Offset(sin(t * 0.05f), cos(t * 0.04f)) * (size.width * 0.03f)
    val tl = Offset((size.width - side) / 2, (size.height - side) / 2) + drift
    drawImage(img, IntOffset.Zero, IntSize(img.width, img.height), IntOffset(tl.x.toInt(), tl.y.toInt()), IntSize(side.toInt(), side.toInt()), filterQuality = FilterQuality.Low)
    drawRect(black(((1f - gain * 0.75f).coerceIn(0f, 1f) * 255).toInt()))
    // same bottom shade as the aura, so the player always sits on dark
    drawRect(Brush.verticalGradient(listOf(Color.Transparent, black(170))))
}

/** Three bouncing bars marking the playing row. */
fun DrawScope.eqBars(center: Offset, t: Float, level: Float, playing: Boolean, color: Color) {
    val u = density
    for (i in 0..2) {
        val f = i.toFloat()
        val h = (if (playing) 4f + 10f * (0.35f + 0.65f * level) * abs(sin(t * (6f + f * 1.9f) + f * 2f)) else 4f) * u
        val x = center.x + (-5f + f * 5f) * u
        drawRoundRect(color, Offset(x - 1.5f * u, center.y + 7f * u - h), Size(3f * u, h), CornerRadius(u))
    }
}

private fun hashKey(key: String) = key.fold(2166136261L.toInt()) { h, c -> (h xor c.code) * 16777619 }.toLong() and 0xFFFFFFFFL

/** Cover used before artwork arrives or when there is none: an initial on a tile of the song's own color. */
@Composable
fun FallbackCover(key: String, title: String, radius: Int, modifier: Modifier = Modifier) {
    val hue = (hashKey(key) % 360) / 360f
    Box(modifier.clip(RoundedCornerShape(radius.dp)).background(hsv(hue, 0.35f, 0.22f)), contentAlignment = Alignment.Center) {
        Canvas(Modifier.fillMaxSize()) {
            val inset = size.width * 0.18f
            drawRoundRect(hsv(hue, 0.4f, 0.32f), Offset(inset, inset), Size(size.width - 2 * inset, size.height - 2 * inset), CornerRadius(size.width * 0.4f))
        }
        AutoText((title.firstOrNull { it.isLetterOrDigit() } ?: '#').uppercase(), Serif, 0.46f, white(200))
    }
}

/** A station with no logo to find: its name on a tile of its own color. */
@Composable
fun StationCover(key: String, name: String, radius: Int, modifier: Modifier = Modifier) {
    val fill = hsv((hashKey(key) % 360) / 360f, 0.4f, 0.28f)
    Box(modifier.clip(RoundedCornerShape(radius.dp)).background(fill), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
            AutoText(Ic.RADIO, Phosphor, 0.12f, white(150))
            AutoText(name, Serif, 0.12f, white(230), lines = 3)
        }
    }
}

/** Text sized as a share of its box's width, for covers drawn at any size. */
@Composable
private fun AutoText(s: String, font: androidx.compose.ui.text.font.FontFamily, share: Float, color: Color, lines: Int = 1) {
    androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        val sp = with(LocalDensity.current) { (maxWidth * share).coerceIn(11.dp, 160.dp).toSp() }
        androidx.compose.foundation.text.BasicText(
            s, style = androidx.compose.ui.text.TextStyle(fontFamily = font, fontSize = sp, color = color, textAlign = TextAlign.Center),
            maxLines = lines, overflow = TextOverflow.Ellipsis,
        )
    }
}
