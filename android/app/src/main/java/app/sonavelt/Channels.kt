// The channels you subscribed to: their new videos, kept between visits. Port of channels.rs.
package app.sonavelt

import java.io.File
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import kotlinx.serialization.Serializable

/** Seconds before a channel is asked again. */
const val NEWS_FRESH = 15 * 60L
/** Videos on the Subscriptions page. */
private const val SHOWN = 300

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
    val lengths = (known.values + read.flatMap { it.second }).filter { it.length > 0 || it.live }.associateTo(HashMap()) { it.id to (it.length to it.live) }
    val new = found.flatMap { it.second }.filter { it.id !in lengths }.sortedByDescending { it.published }.take(SHOWN)
    for (some in new.chunked(50)) runCatching { Videos.named(some.map { it.id }) }.onSuccess { all -> all.associateTo(lengths) { it.id to (it.length to it.live) } }
    return found.map { (id, clips) -> id to clips.map { c -> lengths[c.id].let { c.copy(length = it?.first ?: 0.0, live = it?.second == true) } } }
}

/** The name and picture of channels that came without: an imported list holds only names. */
fun channelDetails(channels: List<Channel>): List<Channel> = sideBySide(channels, 3) { Videos.channel(it.id).channel }

/** `f` of each, on a few threads, without those it failed for. */
private fun <T, R> sideBySide(all: List<T>, threads: Int, f: (T) -> R): List<R> {
    val pool = Executors.newFixedThreadPool(threads)
    try { return pool.invokeAll(all.map { Callable { f(it) } }).mapNotNull { runCatching { it.get() }.getOrNull() } } finally { pool.shutdown() }
}
