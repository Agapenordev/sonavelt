// Empty places: what a page shows before there is anything on it. A small scene that sets itself up
// when the page opens, a line on what will be here, and the way to get it there. Port of empty.rs.
package app.sonavelt

import android.content.Intent
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** What stands in for the missing things. */
sealed interface Ghost {
    /** Songs: a record sliding out of its sleeve, covers fanned out behind it */
    data object Records : Ghost
    /** Artists: round faces */
    data object Faces : Ghost
    /** Anything else on square covers, with this icon on the front one */
    data class Covers(val icon: String) : Ghost
}

/** Where the buttons under it lead. */
enum class Go(val icon: String, val label: String) {
    Search(Ic.MAGNIFYING_GLASS, "Search for a song"),
    Radio(Ic.RADIO, "Tune in to radio"),
    Import(Ic.DOWNLOAD_SIMPLE, "Import a playlist"),
    Channels(Ic.DOWNLOAD_SIMPLE, "Import subscriptions"),
    Takeout(Ic.LINK, "Get the file from Google"),
}

/** How far an entrance that starts `delay` s after the page opened and lasts `dur` s has come, eased. */
private fun ease(t: Float, delay: Float, dur: Float): Float {
    val k = ((t - delay) / dur).coerceIn(0f, 1f)
    return 1 - (1 - k) * (1 - k) * (1 - k)
}

@Composable
fun EmptyState(app: AppState, ghost: Ghost, title: String, sub: String, actions: List<Go> = emptyList()) {
    val since = app.viewSince
    val t by produceState(if (app.firstOpen) 0f else 9f, since) {
        if (!app.firstOpen) return@produceState
        while (value < 1.6f) withFrameNanos { value = (it - since) / 1e9f }
    }
    val accent = app.accent
    val measure = rememberTextMeasurer()
    Column(Modifier.fillMaxWidth().padding(vertical = 12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Canvas(Modifier.fillMaxWidth().height(184.dp)) {
            val front = 136.dp.toPx()
            val spread = ease(t, 0f, 0.7f)
            val c = center
            val round = ghost is Ghost.Faces
            // wider apart for a record, which comes out between them; closer on a narrow screen
            val apart = minOf(if (ghost is Ghost.Records) 0.92f else 0.62f, (size.width / 2 - front * 0.31f) / (2 * front))
            // the cards behind, outermost first, fanning out from under the front one
            for ((step, scale, alpha) in listOf(Triple(2f, 0.62f, 5), Triple(1f, 0.8f, 9))) for (side in listOf(-1f, 1f)) {
                val s = front * scale
                val at = Offset(c.x + side * spread * step * front * apart, c.y)
                val fade = spread.coerceAtMost(1f)
                if (round) {
                    drawCircle(white((alpha * fade).toInt()), s / 2, at)
                    drawCircle(white((18 * fade).toInt()), s / 2, at, style = Stroke(1.dp.toPx()))
                } else {
                    val tl = at - Offset(s / 2, s / 2)
                    drawRoundRect(white((alpha * fade).toInt()), tl, Size(s, s), CornerRadius(12.dp.toPx()))
                    drawRoundRect(white((18 * fade).toInt()), tl, Size(s, s), CornerRadius(12.dp.toPx()), style = Stroke(1.dp.toPx()))
                }
            }
            val rise = ease(t, 0.1f, 0.6f)
            val tl = Offset(c.x - front / 2, c.y - front / 2 + 12.dp.toPx() * (1 - rise))
            fun glyph(g: String, color: Color, at: Offset) {
                val l = measure.measure(g, TextStyle(fontFamily = Phosphor, fontSize = 40.sp, color = color, textAlign = TextAlign.Center))
                drawText(l, topLeft = at - Offset(l.size.width / 2f, l.size.height / 2f))
            }
            when (ghost) {
                // shifted left so the record coming out stays in the middle
                Ghost.Records -> sleeve(tl.copy(x = tl.x - front * 0.31f * 0.72f * ease(t, 0.45f, 0.9f)), front, 0.72f * ease(t, 0.45f, 0.9f), accent) { g, at -> glyph(g, white(80), at) }
                Ghost.Faces -> {
                    val cc = tl + Offset(front / 2, front / 2)
                    drawCircle(MENU, front / 2, cc)
                    drawCircle(white(8), front / 2, cc)
                    drawCircle(white(26), front / 2, cc, style = Stroke(1.dp.toPx()))
                    glyph(Ic.USER, white(70), cc)
                }
                is Ghost.Covers -> {
                    drawRoundRect(MENU, tl, Size(front, front), CornerRadius(14.dp.toPx()))
                    drawRoundRect(white(8), tl, Size(front, front), CornerRadius(14.dp.toPx()))
                    drawRoundRect(white(26), tl, Size(front, front), CornerRadius(14.dp.toPx()), style = Stroke(1.dp.toPx()))
                    glyph(ghost.icon, if (ghost.icon == Ic.HEART) HEART_RED else accent.copy(alpha = 0.85f), tl + Offset(front / 2, front / 2))
                }
            }
        }
        // the words and the buttons rise in after the scene
        val words = ease(t, 0.35f, 0.5f)
        Column(Modifier.graphicsLayer { alpha = words; translationY = 8.dp.toPx() * (1 - words) }, horizontalAlignment = Alignment.CenterHorizontally) {
            Spacer(Modifier.height(8.dp))
            BasicCentered(title, 32, TEXT, Serif)
            Spacer(Modifier.height(2.dp))
            BasicCentered(sub, 14, MUTED, Sans)
            Spacer(Modifier.height(20.dp))
            GoButtons(app, actions)
        }
    }
}

@Composable
private fun BasicCentered(s: String, size: Int, color: Color, font: androidx.compose.ui.text.font.FontFamily) =
    androidx.compose.foundation.text.BasicText(s, Modifier.padding(horizontal = 12.dp), TextStyle(fontFamily = font, fontSize = size.sp, color = color, textAlign = TextAlign.Center, lineHeight = (size * 1.25f).sp), maxLines = 3)

/** The ways out of an empty place, side by side; the first, the likely next step, in the accent. */
@Composable
fun GoButtons(app: AppState, actions: List<Go>) {
    if (actions.isEmpty()) return
    val ctx = LocalContext.current
    val channels = rememberChannelImport(app)
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        actions.forEachIndexed { i, a ->
            Pill(a.label, if (i == 0) app.accent else white(22), if (i == 0) INK else TEXT, a.icon) {
                when (a) {
                    Go.Search -> { app.ytQuery = ""; app.tab(View.YouTube) }
                    Go.Radio -> app.tab(View.Radio)
                    Go.Import -> app.adding = true
                    Go.Channels -> channels()
                    Go.Takeout -> runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://takeout.google.com/settings/takeout/custom/youtube"))) }
                }
            }
        }
    }
}

/** Picks a file with your subscriptions, from Google Takeout or another app, and adds the channels in it. */
@Composable
fun rememberChannelImport(app: AppState): () -> Unit {
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri -> if (uri != null) app.importSubscriptions(uri) }
    return { file.launch(arrayOf("*/*")) }
}

/** A record half out of its sleeve: `out` 0 is in, 1 all the way out to the right. Port of viz.rs's sleeve. */
fun DrawScope.sleeve(tl: Offset, side: Float, out: Float, accent: Color, glyph: (String, Offset) -> Unit) {
    val rad = side * 0.47f
    val c = Offset(tl.x + side / 2 + out * side * 0.62f, tl.y + side / 2)
    drawCircle(INK, rad, c)
    drawCircle(white(34), rad - 0.5f, c, style = Stroke(1.dp.toPx()))
    for (k in 0 until 7) drawCircle(white(16), rad * (0.4f + k * 0.085f), c, style = Stroke(1.dp.toPx()))
    // light caught on the grooves, on both sides, turned by the slide
    val turn = Math.toDegrees(0.6 + out * 5.0).toFloat()
    rotate(turn, c) {
        for (start in listOf(0f, 180f)) drawArc(white(48), start, 40f, false, c - Offset(rad * 0.74f, rad * 0.74f), Size(rad * 1.48f, rad * 1.48f), style = Stroke(3.dp.toPx()))
    }
    drawCircle(accent, rad * 0.32f, c)
    drawCircle(black(60), rad * 0.32f, c, style = Stroke(1.dp.toPx()))
    drawCircle(INK, rad * 0.035f, c)
    // the sleeve, worn in a ring where the record pressed on it
    val r = CornerRadius(14.dp.toPx())
    drawRoundRect(MENU, tl, Size(side, side), r)
    drawRoundRect(white(6), tl, Size(side, side), r)
    drawCircle(white(10), side * 0.38f, tl + Offset(side / 2, side / 2), style = Stroke(1.5.dp.toPx()))
    drawRoundRect(white(28), tl, Size(side, side), r, style = Stroke(1.dp.toPx()))
    glyph(Ic.MUSIC_NOTES, tl + Offset(side / 2, side / 2))
}
