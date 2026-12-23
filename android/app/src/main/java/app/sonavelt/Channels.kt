// The channels you subscribed to: their new videos, kept between visits, and reading a list of them from
// another app's file. Port of channels.rs.
package app.sonavelt

import java.io.File
import java.io.InputStream
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import java.util.zip.ZipInputStream
import kotlinx.serialization.Serializable
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

/** Seconds before a channel is asked again. */
const val NEWS_FRESH = 15 * 60L
/** Videos on the Subscriptions page. */
private const val SHOWN = 300
/** The most that's read of a file to import. */
private const val FILE_MAX = 32 shl 20

/** What a channel put out lately, when it was asked, and up to when its videos are no news to you. */
@Serializable
data class Uploads(val asked: Long = 0, val clips: List<Clip> = emptyList(), val seen: Long = 0)

/** The new videos of every channel, by its id. */
@Serializable
class News(private val by: MutableMap<String, Uploads> = mutableMapOf()) {
    fun json() = Library.json.encodeToString(this)

    /** The channels to ask again at `now`. */
    fun due(channels: List<Channel>, now: Long) = channels.filter { c -> by[c.id].let { it == null || now - it.asked >= NEWS_FRESH } }

    /** Whether every one of them was asked at some time. */
    fun complete(channels: List<Channel>) = channels.all { it.id in by }

    fun add(found: List<Pair<String, List<Clip>>>, now: Long) { for ((id, clips) in found) by[id] = Uploads(now, clips, by[id]?.seen ?: now) }

    /** The newest videos of these channels. */
    fun list(channels: List<Channel>): List<Clip> =
        channels.flatMap { c -> by[c.id]?.clips.orEmpty().map { it.copy(avatar = c.avatar) } }.sortedByDescending { it.published }.take(SHOWN)

    /** Whether a channel has a video you haven't come across on its page. */
    fun unseen(id: String) = by[id]?.let { u -> u.clips.any { it.published > u.seen } } == true

    /** Its page was opened. True when that changed something. */
    fun saw(id: String, now: Long): Boolean = unseen(id).also { if (it) by[id] = by.getValue(id).copy(seen = now) }

    fun known(): List<Clip> = by.values.flatMap { it.clips }

    /** Whose own page to read when their feeds failed: a few at a time, those waiting longest first. */
    fun instead(failed: List<String>) = failed.sortedBy { by[it]?.asked ?: 0 }.take(12)

    companion object {
        fun load(file: File) = runCatching { Library.json.decodeFromString<News>(file.readText()) }.getOrDefault(News())
    }
}

/** Ask these channels for their new videos, a few at a time. One that doesn't answer is left out. */
fun askNews(news: News, channels: List<Channel>): List<Pair<String, List<Clip>>> {
    val known = news.known().associateBy { it.id }
    val fed = sideBySide(channels, 6) { it.id to Videos.newest(it.id) }
    val failed = channels.map { it.id } - fed.map { it.first }.toSet()
    val read = sideBySide(news.instead(failed), 3) { it to Videos.latest(it, unixNow()).map { c -> c.copy(published = known[c.id]?.published ?: c.published) } }
    val found = fed + read
    // the feeds don't say how long a video is
    val lengths = (known.values + read.flatMap { it.second }).filter { it.length > 0 }.associate { it.id to it.length }.toMutableMap()
    val new = found.flatMap { it.second }.filter { it.id !in lengths }.sortedByDescending { it.published }.take(SHOWN)
    for (some in new.chunked(50)) runCatching { Videos.lengths(some.map { it.id }) }.onSuccess(lengths::putAll)
    return found.map { (id, clips) -> id to clips.map { it.copy(length = lengths[it.id] ?: 0.0) } }
}

/** The name and picture of channels that came without: an imported list holds only names. */
fun channelDetails(channels: List<Channel>): List<Channel> = sideBySide(channels, 3) { Videos.channel(it.id).channel }

/** `f` of each, on a few threads, without those it failed for. */
private fun <T, R> sideBySide(all: List<T>, threads: Int, f: (T) -> R): List<R> {
    val pool = Executors.newFixedThreadPool(threads)
    try { return pool.invokeAll(all.map { Callable { f(it) } }).mapNotNull { runCatching { it.get() }.getOrNull() } } finally { pool.shutdown() }
}

/** The channels in a file from Google Takeout (the zip, or subscriptions.csv out of it), NewPipe, FreeTube or a feed reader. */
fun importChannels(file: InputStream): List<Channel> {
    val input = file.buffered()
    input.mark(4)
    val zip = input.read() == 'P'.code && input.read() == 'K'.code
    input.reset()
    val found = if (zip) {
        // Takeout names the file in your language, and puts others beside it
        val entries = ZipInputStream(input)
        generateSequence { entries.nextEntry }.filter { it.name.endsWith(".csv") || it.name.endsWith(".json") }.map { readChannels(entries.text().orEmpty()) }.firstOrNull { it.isNotEmpty() }
    } else input.text()?.let(::readChannels)
    return found?.takeIf { it.isNotEmpty() } ?: throw java.io.IOException("No YouTube channels in this file")
}

/** What's left of it as text; null when that's too much. */
private fun InputStream.text(): String? {
    val out = java.io.ByteArrayOutputStream()
    val buf = ByteArray(64 * 1024)
    while (true) {
        val n = read(buf)
        if (n < 0) return out.toString("UTF-8")
        if (out.size() + n > FILE_MAX) return null
        out.write(buf, 0, n)
    }
}

/** The channel id in an address like youtube.com/channel/UC… or a feed's. */
private fun idIn(s: String): String? {
    val from = listOf("channel/", "channel_id=").firstOrNull { it in s }
    return (if (from == null) s else s.substringAfter(from)).take(24).takeIf(::isChannel)
}

fun readChannels(file: String): List<Channel> {
    val text = file.trimStart('\uFEFF').trimStart()
    val out = mutableListOf<Pair<String, String>>()
    when {
        // FreeTube writes one object a line
        text.startsWith("{") || text.startsWith("[") -> runCatching {
            val all = JSONTokener(text)
            while (all.nextClean() != '\u0000') { all.back(); fromJson(all.nextValue(), out) }
        }
        text.startsWith("<") -> for (part in text.split("<outline").drop(1)) {
            val tag = part.substringBefore('>')
            fun attr(name: String) = tag.substringAfter(" $name=\"", "\u0000").takeIf { it != "\u0000" }?.substringBefore('"')
            attr("xmlUrl")?.let(::idIn)?.let { out += it to entities(attr("title") ?: attr("text").orEmpty()) }
        }
        // id, address, name. Takeout's other tables have ids too, but not with their address beside them
        else -> for (line in text.lineSequence()) {
            val row = parseCsvRow(line)
            if (row.size >= 3 && idIn(row[1]).let { it != null && it == row[0].trim() }) out += row[0].trim() to row[2].trim()
        }
    }
    return out.distinctBy { it.first }.map { (id, name) -> Channel(id, plainText(name)) }
}

private fun fromJson(v: Any?, out: MutableList<Pair<String, String>>) {
    when (v) {
        is JSONArray -> for (i in 0 until v.length()) fromJson(v.opt(i), out)
        is JSONObject -> {
            val id = listOf("url", "id", "channelId").firstNotNullOfOrNull { k -> (v.opt(k) as? String)?.let(::idIn) }
            val name = listOf("name", "title").firstNotNullOfOrNull { v.opt(it) as? String }
            if (id != null && name != null) out += id to name else v.keys().forEach { fromJson(v.opt(it), out) }
        }
    }
}
