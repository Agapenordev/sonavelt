// Empty places: what a page shows before there is anything on it, or when it couldn't be read. No words, only
// a small scene that acts out what belongs there, and the buttons that get it there. Port of empty.rs.
package app.sonavelt

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sign
import kotlin.math.sin

/** What the scene is about. */
enum class Ghost {
    /** Songs you played: a record out of its sleeve, turning */
    Records,
    /** New songs: notes rising */
    Notes,
    /** Albums: a record on its own */
    Vinyl,
    /** Artists and channels: one face after another */
    Faces,
    /** Videos: one after another, each playing for a moment */
    Videos,
    /** Playlists: rows coming in one by one */
    Rows,
    /** Favorites: the heart, tapped */
    Heart,
    /** Liked videos: the thumb, up */
    Like,
    /** Watch later: a clock going round */
    Clock,
    /** Watched: a clock going back */
    Past,
    /** Songs heard on the radio: a station on air */
    Radio,
    /** Songs on this phone: notes going into a folder */
    Folder,
    /** Nothing matched: a lens going over the rows */
    Look,
    /** Comments and posts: one being typed */
    Talk,
    /** Comments turned off */
    Hush,
    /** Notifications: the bell */
    Bell,
    /** Couldn't be reached: a line that breaks off */
    Cut,
}

/** Where the buttons under it lead. */
enum class Go(val icon: String, val label: String) {
    Search(Ic.MAGNIFYING_GLASS, "Search for a song"),
    Radio(Ic.RADIO, "Tune in to radio"),
    Import(Ic.DOWNLOAD_SIMPLE, "Import a playlist"),
    Bring(Ic.DOWNLOAD_SIMPLE, "Import from YouTube"),
    NewList(Ic.PLUS, "New playlist"),
}

private const val TAU = 2 * PI.toFloat()
private const val HALF = PI.toFloat()

/** How far an entrance that starts `delay` s in and lasts `dur` s has come, eased. */
private fun ease(t: Float, delay: Float, dur: Float): Float {
    val k = 1 - ((t - delay) / dur).coerceIn(0f, 1f)
    return 1 - k * k * k
}

/** How far `x` is from `a` to `b`, slow at both ends. */
private fun span(x: Float, a: Float, b: Float): Float {
    val k = ((x - a) / (b - a)).coerceIn(0f, 1f)
    return k * k * (3 - 2 * k)
}

private fun angled(a: Float) = Offset(cos(a), sin(a))

/** What the scenes are drawn with. `u` is one point at full size, `t` the seconds since the scene came up. */
private class Stage(val d: DrawScope, val measure: TextMeasurer, val t: Float, val accent: Color, val fade: Float = 1f) {
    val u = d.size.height / 216
    val c = d.center
    val room = d.size.width / 2
    val hair = d.density

    fun at(x: Float, y: Float) = c + Offset(x, y) * u
    fun tint(a: Float, k: Float = 1f) = white(255).copy(alpha = a / 255 * (k * fade).coerceIn(0f, 1f))
    fun Color.at(k: Float) = copy(alpha = alpha * (k * fade).coerceIn(0f, 1f))

    fun dot(at: Offset, r: Float, color: Color) = d.drawCircle(color, max(r, 0f), at)
    fun ring(at: Offset, r: Float, w: Float, color: Color) = d.drawCircle(color, r, at, style = Stroke(w))
    fun block(r: Rect, radius: Float, color: Color) = d.drawRoundRect(color, r.topLeft, r.size, CornerRadius(radius))
    fun edge(r: Rect, radius: Float, color: Color) = d.drawRoundRect(color, r.topLeft, r.size, CornerRadius(radius), style = Stroke(hair))
    fun line(a: Offset, b: Offset, w: Float, color: Color) = d.drawLine(color, a, b, w * u, StrokeCap.Round)

    /** Part of a circle, from `a` over `sweep`, clockwise, 0 at the right. */
    fun arc(at: Offset, r: Float, a: Float, sweep: Float, w: Float, color: Color) =
        d.drawArc(color, a * 360 / TAU, sweep * 360 / TAU, false, at - Offset(r, r) * u, Size(2 * r * u, 2 * r * u), style = Stroke(w * u, cap = StrokeCap.Round))

    /** An icon turned by `angle` and sized by `scale`, measured once however big it gets. */
    fun glyph(at: Offset, ic: String, size: Float, color: Color, angle: Float = 0f, scale: Float = 1f, font: FontFamily = Phosphor) {
        val l = measure.measure(ic, TextStyle(fontFamily = font, fontSize = with(d) { (size * u).toSp() }))
        d.withTransform({ rotate(angle * 360 / TAU, at); scale(scale, scale, at) }) {
            drawText(l, color, at - Offset(l.size.width / 2f, l.size.height / 2f))
        }
    }

    /** The card in front, covering what's behind it. */
    fun card(r: Rect, radius: Float) {
        block(r, radius, MENU.at(1f))
        block(r, radius, tint(8f))
        edge(r, radius, tint(26f))
    }

    /** Cards fanned out behind the front one, which is given back. */
    fun fan(wide: Float = 0.62f): Rect {
        val front = 168 * u
        val spread = ease(t, 0f, 0.7f)
        // closer together on a narrow screen, so the outer ones stay on it
        val apart = min(wide, (room - front * 0.31f) / (2 * front))
        for ((step, scale, alpha) in listOf(Triple(2f, 0.62f, 5f), Triple(1f, 0.8f, 9f))) for (side in listOf(-1f, 1f)) {
            val r = Rect(c + Offset(side * spread * step * front * apart, sin(t * 0.9f + step * side) * 2 * u), front * scale / 2)
            block(r, 12 * u, tint(alpha, spread))
            edge(r, 12 * u, tint(18f, spread))
        }
        return Rect(c + Offset(0f, 12 * u * (1 - ease(t, 0.1f, 0.6f))), front / 2)
    }

    /** The front card of a fan, covering what's behind it, and its middle. */
    fun framed(): Offset = fan().let { card(it, 14 * u); it.center }

    /** A row of things moving on by one every `every` s, the middle one biggest. `draw` gets each one's middle, its size,
     *  how far it's in front, and how far its turn has come. */
    fun passing(every: Float, wide: Float, draw: Stage.(Offset, Float, Float, Float) -> Unit) {
        val x = t % every / every
        val shift = span(x, 0.8f, 1f)
        val spread = ease(t, 0f, 0.7f)
        val apart = min(wide, room / u / 1.5f)
        // from the outside in, the front one last
        for (pos in (-2..3).map { it - shift }.sortedByDescending { abs(it) }) {
            val far = abs(pos)
            val size = 1 - 0.21f * min(far, 2f) - 0.4f * max(far - 2, 0f)
            val on = Stage(d, measure, t, accent, spread * (1 - max(far - 2, 0f)) * (1 - 0.3f * min(far, 2f)))
            // the one coming in starts its turn once it's there
            on.draw(c + Offset(pos * (1 - 0.1f * far) * apart * spread, 0f) * u, size * u, max(1 - far, 0f), if (pos > 0) 0f else x)
        }
    }

    fun record(at: Offset, rad: Float, turn: Float) {
        dot(at, rad, INK)
        ring(at, rad - 0.5f, hair, white(34))
        for (k in 0 until 7) ring(at, rad * (0.4f + k * 0.085f), hair, white(16))
        // light caught on the grooves, on both sides
        for (half in listOf(0f, HALF)) arc(at, rad * 0.74f / u, turn + half, 0.7f, 3f, white(48))
        dot(at, rad * 0.32f, accent)
        ring(at, rad * 0.32f, hair, black(60))
        dot(at, rad * 0.035f, INK)
    }

    /** A record in its sleeve, slid `out` (0 to 1) of the way out to the right, turning as it goes. */
    fun sleeve(r: Rect, out: Float) {
        record(Offset(r.center.x + out * r.width * 0.62f, r.center.y), r.height * 0.47f, 0.6f + out * 5 + t * 0.9f)
        // the sleeve, worn in a ring where the record pressed on it
        block(r, 14 * u, MENU)
        block(r, 14 * u, white(6))
        ring(r.center, r.height * 0.38f, 1.5f * hair, white(10))
        edge(r, 14 * u, white(28))
        glyph(r.center, Ic.MUSIC_NOTES, 28f, white(80))
    }

    /** A heart or a thumb: tapped, it fills with a small burst. */
    fun tapped(ic: String, color: Color, tilts: Boolean) {
        val c = framed()
        val x = t % 3.6f / 3.6f
        val ring = span(x, 0.1f, 0.26f)
        if (ring > 0 && ring < 1) ring(c, (14 + 34 * ring) * u, 2 * u, tint(110f, 1 - ring))
        val on = span(x, 0.18f, 0.24f) * (1 - span(x, 0.9f, 1f))
        val press = 0.16f * span(x, 0.1f, 0.17f) * (1 - span(x, 0.17f, 0.23f))
        val spring = ((x - 0.18f) / 0.3f).coerceIn(0f, 1f)
        val pop = 0.32f * sin(spring * HALF) * (1 - spring)
        val tilt = if (tilts) 0.35f * span(x, 0.08f, 0.17f) * (1 - span(x, 0.17f, 0.24f)) - 0.5f * pop else 0f
        glyph(c, ic, 64f, white(110).at(1 - on), tilt, 1 - press + pop)
        glyph(c, ic, 64f, color.at(on), tilt, 1 - press + pop, PhosphorFill)
        val fly = ease(x, 0.2f, 0.2f)
        if (fly > 0 && fly < 1) for (i in 0 until 8) dot(c + angled(i * TAU / 8 + 0.39f) * ((34 + 26 * fly) * u), 3 * (1 - fly) * u, color.at(1 - fly * 0.5f))
    }

    fun clock(way: Float) {
        val c = framed()
        // a turn, then a breath before the next
        val turns = floor(t / 3.2f) + span(t % 3.2f / 3.2f, 0f, 0.86f)
        if (way > 0) {
            ring(c, 40 * u, 3 * u, white(46))
            val gone = turns % 1f
            if (gone > 0) arc(c, 40f, -HALF / 2, gone * TAU, 3f, TEXT)
        } else {
            // open where the arrow goes back
            arc(c, 40f, -HALF * 0.86f, HALF * 1.72f, 3f, white(110))
            val tip = c + angled(-HALF * 0.86f) * (40 * u)
            line(tip + Offset(-3f, -13f) * u, tip, 3f, white(110))
            line(tip, tip + Offset(13f, -3f) * u, 3f, white(110))
        }
        line(c, c + angled(-HALF / 2 + way * turns * TAU / 12 + 0.9f) * (18 * u), 3.5f, white(150))
        line(c, c + angled(-HALF / 2 + way * turns * TAU) * (28 * u), 3.5f, TEXT)
        dot(c, 3.5f * u, TEXT)
    }

    fun bubble(off: Boolean) {
        val x = if (off) 0.4f else t % 4.2f / 4.2f
        val come = if (off) ease(t, 0f, 0.4f) else ease(x, 0f, 0.1f)
        val leave = if (off) 0f else span(x, 0.9f, 1f)
        val k = come * (1 - leave)
        val r = Rect(at(-86f, -54 + 10 * (1 - come) - 14 * leave), Size(172 * u, 92 * u))
        block(r, 24 * u, tint(26f, k))
        val foot = r.bottomLeft + Offset(34 * u, 0f)
        d.drawPath(Path().apply { moveTo(foot.x, foot.y); lineTo(foot.x + 24 * u, foot.y); lineTo(foot.x + 2 * u, foot.y + 20 * u); close() }, tint(26f, k))
        // typed, then there to read
        val typing = if (off) 1f else 1 - span(x, 0.48f, 0.54f)
        val said = if (off) 0f else span(x, 0.54f, 0.66f)
        for (i in 0 until 3) {
            val hop = if (off) 0f else max(sin(t * 6.4f - i * 0.8f), 0f)
            dot(r.center + Offset((i - 1) * 24f, -9 * hop) * u, 7 * u, tint(90 + 130 * hop, k * typing))
        }
        for ((y, w, a) in listOf(Triple(-14f, 116f, 110f), Triple(6f, 74f, 60f)))
            block(Rect(r.center + Offset(-60f, y) * u, Size(w * said * u, 9 * u)), 4.5f * u, tint(a, k * said))
        val cut = ease(t, 0.4f, 0.4f)
        if (off && cut > 0) line(at(-66f, 58f), at(-66 + 132 * cut, 58 - 132 * cut), 5f, tint(190f, cut))
    }

    fun draw(ghost: Ghost) = when (ghost) {
        Ghost.Records -> {
            val front = fan(0.92f)
            // shifted left so the record coming out stays in the middle
            val out = 0.72f * ease(t, 0.45f, 0.9f)
            sleeve(front.translate(-front.width * 0.31f * out, 0f), out)
        }
        Ghost.Vinyl -> record(framed(), 67 * u * ease(t, 0.15f, 0.6f), t * 0.9f)
        Ghost.Notes -> {
            val c = framed()
            listOf(Triple(-34f, Ic.MUSIC_NOTE, 34f), Triple(6f, Ic.MUSIC_NOTES, 46f), Triple(40f, Ic.MUSIC_NOTE, 28f)).forEachIndexed { i, (x, ic, size) ->
                val k = (t / 3.6f + listOf(0.34f, 0f, 0.67f)[i]) % 1f
                val sway = sin(k * TAU + i)
                val seen = span(k, 0f, 0.25f) * (1 - span(k, 0.72f, 1f))
                glyph(c + Offset(x + 5 * sway, 62 - 124 * k) * u, ic, size, (if (i == 1) accent else white(130)).at(seen), 0.16f * sway, 0.8f + 0.2f * seen)
            }
        }
        Ghost.Folder -> {
            val c = framed()
            for (i in 0 until 2) {
                val k = (t / 2.6f + i * 0.5f) % 1f
                val seen = span(k, 0f, 0.2f) * (1 - span(k, 0.62f, 0.8f))
                glyph(c + Offset((if (i == 0) -10f else 12f) * (1 - k), -62 + 70 * k * k) * u, Ic.MUSIC_NOTE, 28f, accent.at(seen))
            }
            glyph(c + Offset(0f, 22f) * u, Ic.FOLDER_SIMPLE, 76f, white(170))
        }
        Ghost.Heart -> tapped(Ic.HEART, HEART_RED, false)
        Ghost.Like -> tapped(Ic.THUMBS_UP, TEXT, true)
        Ghost.Clock -> clock(1f)
        Ghost.Past -> clock(-1f)
        Ghost.Rows -> {
            val front = fan()
            card(front, 14 * u)
            val x = t % 4.4f
            d.clipRect(front.left, front.top, front.right, front.bottom) {
                for (i in 0 until 4) {
                    val k = ease(x, 0.25f + i * 0.4f, 0.55f) * (1 - span(x, 3.8f + i * 0.08f, 4.1f + i * 0.08f))
                    val at = front.topLeft + Offset(20 + 60 * (1 - k), 20 + i * 34f) * u
                    val tile = Rect(at, Size(26 * u, 26 * u))
                    block(tile, 5 * u, tint(40f, k))
                    // lit as it lands
                    block(tile, 5 * u, accent.at(k * (1 - span(x, 0.7f + i * 0.4f, 1.5f + i * 0.4f))))
                    val w = listOf(74f, 56f, 84f, 64f)[i]
                    block(Rect(at + Offset(36f, 4f) * u, Size(w * u, 7 * u)), 3.5f * u, tint(60f, k))
                    block(Rect(at + Offset(36f, 16f) * u, Size(w * 0.6f * u, 6 * u)), 3 * u, tint(30f, k))
                }
            }
        }
        Ghost.Radio -> {
            val c = framed()
            for (i in 0 until 3) {
                val k = (t / 2.7f + i / 3f) % 1f
                val seen = span(k, 0f, 0.2f) * (1 - span(k, 0.45f, 1f))
                for (side in listOf(0f, HALF)) arc(c, 14 + 50 * k, side - 0.75f, 1.5f, 4f, accent.at(seen))
            }
            dot(c, (7 + 0.8f * sin(t * TAU / 0.9f)) * u, accent)
        }
        Ghost.Faces -> passing(2.6f, 128f) { c, k, front, x ->
            val r = 66 * k
            dot(c, r, MENU.at(1f))
            dot(c, r, tint(6 + 6 * front))
            ring(c, r, hair, tint(26f))
            val dim = tint(24 + 70 * front)
            dot(c - Offset(0f, 0.22f * r), 0.36f * r, dim)
            // the shoulders, cut off by the round picture
            d.drawPath(Path().apply {
                for (i in 0..16) {
                    val a = angled(HALF + HALF * i / 16)
                    val q = Offset(a.x * 0.6f, 0.94f + a.y * 0.68f) * r
                    val p = c + q * min(1f, 0.92f * r / q.getDistance())
                    if (i == 0) moveTo(p.x, p.y) else lineTo(p.x, p.y)
                }
                close()
            }, dim)
            val ring = span(x, 0.08f, 0.6f) * front
            if (ring > 0) arc(c, r / u + 7, -HALF / 2, TAU * ring, 3f, accent.at(front * front))
        }
        Ghost.Videos -> passing(3.4f, 190f) { c, k, front, x ->
            val r = Rect(c - Offset(104f, 58.5f + 18) * k, Size(208 * k, 117 * k))
            card(r, 10 * k)
            dot(r.center, 21 * k, tint(14 + 22 * front))
            glyph(r.center, Ic.PLAY, 20f, tint(60 + 180 * front), scale = k / u, font = PhosphorFill)
            // the time bar along its foot
            val bar = Rect(r.left + 10 * k, r.bottom - 12 * k, r.right - 10 * k, r.bottom - 8 * k)
            block(bar, 2 * k, tint(30f, front))
            block(bar.copy(right = bar.left + bar.width * span(x, 0.05f, 0.8f) * front), 2 * k, VIDEO_RED.at(front))
            val foot = r.bottomLeft + Offset(0f, 12 * k)
            val near = front * front
            dot(foot + Offset(13f, 12f) * k, 12 * k, tint(30f, near))
            block(Rect(foot + Offset(34f, 3f) * k, Size(130 * k, 7 * k)), 3 * k, tint(44f, near))
            block(Rect(foot + Offset(34f, 16f) * k, Size(78 * k, 6 * k)), 3 * k, tint(24f, near))
        }
        Ghost.Look -> {
            val lens = at(sin(t * 1.15f - 1.2f) * 104, sin(t * 1.9f) * 44)
            for (i in 0 until 4) {
                val k = ease(t, i * 0.08f, 0.5f)
                val at = at(-140f, -86 + i * 46 + 10 * (1 - k))
                val w = listOf(150f, 196f, 122f, 170f)[i]
                for ((r, radius, a) in listOf(
                    Triple(Rect(at, Size(34 * u, 34 * u)), 6f, 20f),
                    Triple(Rect(at + Offset(48f, 6f) * u, Size(w * u, 9 * u)), 4.5f, 26f),
                    Triple(Rect(at + Offset(48f, 22f) * u, Size(w * 0.6f * u, 7 * u)), 3.5f, 14f),
                )) {
                    // brighter under the lens
                    val off = lens - Offset(lens.x.coerceIn(r.left, r.right), lens.y.coerceIn(r.top, r.bottom))
                    val near = 1 - min(off.getDistance() / (30 * u), 1f)
                    block(r.inflate(2 * near * u), radius * u, tint(a + 60 * near, k))
                }
            }
            val k = ease(t, 0.3f, 0.4f)
            dot(lens, 27 * u, tint(12f, k))
            ring(lens, 27 * u, 4 * u, accent.at(k))
            line(lens + Offset(20.5f, 20.5f) * u, lens + Offset(36f, 36f) * u, 6f, accent.at(k))
        }
        Ghost.Talk -> bubble(false)
        Ghost.Hush -> bubble(true)
        Ghost.Bell -> {
            val x = t % 3.4f
            val swing = 0.42f * exp(-1.5f * x) * sin(x * 9)
            // hung from its top
            glyph(at(-46 * sin(swing), -46 + 46 * cos(swing)), Ic.BELL, 92f, tint(170f, ease(t, 0f, 0.4f)), swing)
            for ((i, side) in listOf(HALF, 0f).withIndex()) {
                val ring = span(x, 0.05f + 0.12f * i, 0.7f + 0.12f * i)
                if (ring < 1) arc(at(0f, -6f), 52 + 20 * ring, side - 0.4f, 0.8f, 3f, accent.at(min(ring, 1 - ring) * 2))
            }
        }
        Ghost.Cut -> {
            val k = ease(t, 0f, 0.5f)
            val end = 118 + 14 * (1 - k)
            glyph(at(-end, 0f), Ic.DEVICE_MOBILE, 60f, tint(190f, k))
            glyph(at(end, 0f), Ic.GLOBE_SIMPLE, 60f, tint(70f, k))
            for (i in 0 until 13) {
                val x = -72 + i * 12f
                // the loose ends hang over the gap
                val near = max(1 - max(abs(x) - 10, 0f) / 26, 0f)
                if (abs(x) > 10) dot(at(x, 9 * near * near), 2.2f * u, tint(if (x < 0) 100f else 50f, k))
            }
            // what's sent gets as far as the gap, and falls
            val x = t % 2.2f / 2.2f
            val run = min(x / 0.42f, 1f)
            val fall = ((x - 0.42f) / 0.4f).coerceIn(0f, 1f)
            dot(at(-72 + 60 * run + 16 * fall, 20 * max(run - 0.6f, 0f) + 72 * fall * fall), 6 * u, accent.at(k * span(x, 0f, 0.08f) * (1 - span(fall, 0.5f, 1f))))
        }
    }
}

/** Seconds since the scene came up, about 30 times a second. With the moving background off it stops at one pose. */
@Composable
private fun clockOf(app: AppState, entrance: Boolean): State<Float> {
    val moving = app.lib.settings.motion
    return produceState(if (entrance) 0f else POSE, moving) {
        val from = value
        val start = withFrameNanos { it }
        while (moving || value < POSE) withFrameNanos {
            val t = from + (it - start) / 1e9f
            if (t < POSE || t - value > 0.03f) value = t
        }
    }
}

/** When every scene has set itself up and has its story showing. */
private const val POSE = 1.8f

/** The scene on its own, in the middle of the width there is. `name` is for screen readers. */
@Composable
fun Scene(app: AppState, ghost: Ghost, name: String, height: Dp = 148.dp, t: State<Float> = clockOf(app, true)) {
    val measure = rememberTextMeasurer()
    val accent = app.accent
    Canvas(Modifier.fillMaxWidth().height(height).semantics { contentDescription = name }) { Stage(this, measure, t.value, accent).draw(ghost) }
}

/** What couldn't be read, and a way to try again. The line breaking off says it wasn't reached; any other reason, like
 *  YouTube refusing for a while, can't be drawn and is said. */
@Composable
fun Trouble(app: AppState, why: String, again: () -> Unit) = Column(Modifier.fillMaxWidth().padding(vertical = 24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
    Scene(app, Ghost.Cut, why)
    if (!why.startsWith("Couldn't reach") && !why.startsWith("Couldn't load") && why != "No internet connection") T(why, 14, TEXT2, lines = 3, modifier = Modifier.padding(bottom = 12.dp))
    Pill("Try again", white(26), TEXT, onClick = again)
}

/** A page with nothing on it: the scene, and the ways to get something there. */
@Composable
fun EmptyState(app: AppState, ghost: Ghost, name: String, actions: List<Go> = emptyList()) {
    val t = clockOf(app, app.firstOpen)
    Column(Modifier.fillMaxWidth().padding(top = 40.dp, bottom = 12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Scene(app, ghost, name, 184.dp, t)
        // the buttons rise in after the scene
        Box(Modifier.padding(top = 20.dp).graphicsLayer { val k = ease(t.value, 0.35f, 0.5f); alpha = k; translationY = 8.dp.toPx() * (1 - k) }) { GoButtons(app, actions) }
    }
}

/** The ways out of an empty place, side by side; the first, the likely next step, in the accent. */
@Composable
fun GoButtons(app: AppState, actions: List<Go>) {
    if (actions.isEmpty()) return
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        actions.forEachIndexed { i, a ->
            Pill(a.label, if (i == 0) app.accent else white(22), if (i == 0) INK else TEXT, a.icon) {
                when (a) {
                    Go.Search -> { app.ytQuery = ""; app.tab(View.YouTube) }
                    Go.Radio -> app.tab(View.Radio)
                    Go.Import -> app.adding = true
                    Go.Bring -> app.openBring()
                    Go.NewList -> app.namingList = ""
                }
            }
        }
    }
}
