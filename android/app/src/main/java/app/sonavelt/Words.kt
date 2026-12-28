// Lyrics word by word: LRCLIB's timings of them (a "Lyricsfile", which is a small YAML), and a line with what's sung lit.
// Port of words.rs.
package app.sonavelt

import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.drawscope.clipPath
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp
import kotlin.math.abs
import kotlin.math.ceil
import org.json.JSONObject

/** One word of a line, or a part of one that's sung on its own: when, in seconds after its line begins, and the letters
 *  of the line up to its end. */
data class Word(val from: Double, val to: Double, val end: Int)

private class Item(var text: String? = null, var from: Double? = null, var to: Double? = null)

/** A text as YAML writes it: plain, 'quoted' or "quoted with escapes". */
private fun yamlText(s: String): String? = when {
    s.startsWith('"') -> runCatching { JSONObject("{\"t\":$s}").getString("t") }.getOrNull()
    s.startsWith('\'') -> s.drop(1).takeIf { it.endsWith('\'') }?.dropLast(1)?.replace("''", "'")
    // a block of several lines, which no word is
    s.startsWith('|') || s.startsWith('>') -> null
    else -> s
}

/** The lines of a Lyricsfile, each with its words. */
private fun read(file: String): List<Pair<Item, List<Item>>> {
    val lines = mutableListOf<Pair<Item, MutableList<Item>>>()
    // the column a line's own keys are in: its words' are further in
    var own = -1
    for (l in file.lineSequence().dropWhile { it.trimEnd() != "lines:" }.drop(1)) {
        val key = l.trimStart(' ', '-')
        val column = l.length - key.length
        if (key.isEmpty()) continue
        if (own < 0) own = column
        if (column < own) break
        if (l.trimStart().startsWith("- ")) {
            if (column > own && lines.isNotEmpty()) lines.last().second += Item() else lines += Item() to mutableListOf()
        }
        if (':' !in key || lines.isEmpty()) continue
        val (line, words) = lines.last()
        val item = if (column > own) words.lastOrNull() ?: line else line
        val value = key.substringAfter(':').trim()
        val secs = value.toDoubleOrNull()?.takeIf { it.isFinite() && it >= 0 }?.div(1000)
        when (key.substringBefore(':')) {
            "text" -> item.text = yamlText(value)
            "start_ms" -> item.from = secs
            "end_ms" -> item.to = secs
        }
    }
    return lines
}

/** A line as a Lyricsfile has it: when it's sung, its text and its words. */
class TimedLine(val start: Double, val text: String, val words: List<Word>)

fun sheet(file: String): List<TimedLine> = read(file).mapNotNull { (l, items) ->
    val start = l.from ?: return@mapNotNull null
    val text = l.text?.trim() ?: return@mapNotNull null
    val said = StringBuilder()
    val words = mutableListOf<Word>()
    if (items.all { it.from != null && it.text != null }) items.forEachIndexed { i, w ->
        said.append(w.text)
        val from = maxOf(w.from!! - start, words.lastOrNull()?.to ?: 0.0)
        // a word lasts to the next one when nothing says otherwise
        val to = w.to ?: items.getOrNull(i + 1)?.from ?: l.to ?: (w.from!! + 0.4)
        words += Word(from, maxOf(to - start, from), said.trimStart().length)
    }
    TimedLine(start, text, if (said.trim().toString() == text) words else emptyList())
}.sortedBy { it.start }

private fun letters(s: String) = s.filter { it.isLetterOrDigit() }.lowercase()

/** Lyrics with their words timed; `agrees` is how many of the lines timed by hand they agree with. */
class Sheet(val lines: List<Pair<Double, String>>, val words: List<List<Word>>, val agrees: Int)

/** A Lyricsfile moved to where these lines have it. They were timed by hand, while words are timed by a program and
 *  sometimes to another recording, or lose their place on the way: null when too few lines are where they should be. */
fun fitWords(file: String, byHand: List<Pair<Double, String>>): Sheet? {
    val lines = sheet(file)
    // every letter of the file, and where a word begins, when it's sung and in which line
    val all = StringBuilder()
    val at = HashMap<Int, Pair<Double, Int>>()
    lines.forEachIndexed { n, l ->
        var done = 0
        for (w in l.words) {
            // the text was trimmed, so the last word may end past it
            val word = letters(l.text.substring(done, minOf(w.end, l.text.length)))
            done = minOf(w.end, l.text.length)
            if (word.isNotEmpty()) at[all.length] = l.start + w.from to n
            all.append(word)
        }
    }
    val openings = byHand.map { (t, s) -> t to letters(s).take(12) }.filter { it.second.length > 3 }
    class Found(val at: Double, val off: Double, val line: Int)
    // each line's opening words where the file has them nearest to its time
    fun found(off: Double) = openings.mapNotNull { (t, opening) ->
        generateSequence(all.indexOf(opening)) { all.indexOf(opening, it + 1) }.takeWhile { it >= 0 }
            .mapNotNull { at[it] }.map { (there, n) -> Found(t, there - t, n) }.minByOrNull { abs(it.off - off) }
    }
    fun middle(found: List<Found>) = found.map { it.off }.sorted().let { it.getOrNull(it.size / 2) }
    val found = found(middle(found(0.0)) ?: return null)
    val off = middle(found) ?: return null
    val agrees = found.count { abs(it.off - off) < 0.7 }
    if (agrees < 4 || agrees * 2 < openings.size || agrees * 5 < found.size * 4) return null
    // a hand is late or early by some tenths of a second; more is another beginning of the recording
    val moved = if (abs(off) < 0.5) 0.0 else off
    var last = 0.0
    val wrong = lines.indices.map { n -> found.firstOrNull { it.line == n && abs(it.off - off) > 1.2 } }
    return Sheet(
        lines.mapIndexed { n, l -> maxOf(wrong[n]?.at ?: (l.start - moved), last).also { last = it } to l.text },
        lines.mapIndexed { n, l -> if (wrong[n] != null) emptyList() else l.words }, agrees,
    )
}

/** The one of these files that goes best with the lines timed by hand. Several entries of a song have the same one. */
fun bestWords(files: List<String>, byHand: List<Pair<Double, String>>): Sheet? =
    files.distinct().mapNotNull { fitWords(it, byHand) }.maxByOrNull { it.agrees }

/** How many letters of the line are sung `at` seconds into it, the last one in part. */
fun sung(words: List<Word>, at: Double): Float {
    var before = 0
    for (w in words) {
        if (at < w.to) return before + (w.end - before) * ((at - w.from) / maxOf(w.to - w.from, 0.01)).coerceIn(0.0, 1.0).toFloat()
        before = w.end
    }
    return before.toFloat()
}

/** The letters over which sung goes over into not yet. */
private const val EDGE = 3f

/** A line whose words light up as they're heard; `at` tells how many seconds into it the song is. */
@Composable
fun SungText(line: String, words: List<Word>, size: Int, font: androidx.compose.ui.text.font.FontFamily, lines: Int, modifier: Modifier = Modifier, at: () -> Double) {
    var laid by remember(line) { mutableStateOf<TextLayoutResult?>(null) }
    // read only while drawing, so a frame costs a drawing and not a new layout
    val now = produceState(sung(words, at()), words) { while (true) withFrameNanos { value = sung(words, at()) } }
    val dim = white(120)
    val style = TextStyle(fontFamily = font, fontSize = size.sp, color = dim, lineHeight = (size * 1.25f).sp, textAlign = TextAlign.Left, textDirection = TextDirection.Content)
    BasicText(line, modifier.drawWithContent {
        drawContent()
        val l = laid ?: return@drawWithContent
        val end = minOf(line.length, if (l.lineCount > 0) l.getLineEnd(l.lineCount - 1, true) else 0)
        // the edge runs ahead a little, so the last letter is whole when its word is over
        val head = now.value * (1 + EDGE / maxOf(line.length, 1))
        val whole = (head - EDGE).toInt().coerceIn(0, end)
        if (whole > 0) clipPath(l.getPathForRange(0, whole)) { drawText(l, TEXT) }
        for (i in whole until ceil(head).toInt().coerceIn(whole, end)) {
            val box = l.getBoundingBox(i)
            clipRect(box.left, box.top, box.right, box.bottom) { drawText(l, lerp(dim, TEXT, ((head - i) / EDGE).coerceIn(0f, 1f))) }
        }
    }, style, onTextLayout = { laid = it }, overflow = TextOverflow.Ellipsis, maxLines = lines)
}
