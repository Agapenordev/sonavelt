// What you kept elsewhere, read from a file: Google Takeout's zip or any file out of it, and what NewPipe, FreeTube,
// Invidious, LibreTube and feed readers write. Port of takeout.rs.
package app.sonavelt

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.time.LocalDateTime
import java.time.ZoneId
import java.util.zip.ZipInputStream
import org.json.JSONArray
import org.json.JSONObject
import org.json.JSONTokener

/** The most that's read of one file. A history is newest first, so a longer one still gives more than is kept. */
private const val FILE_MAX = 24 shl 20

data class Brought(
    val channels: List<Channel> = emptyList(),
    val lists: List<Pair<String, List<Clip>>> = emptyList(),
    val later: List<Clip> = emptyList(),
    val liked: List<Clip> = emptyList(),
    val watched: List<Clip> = emptyList(),
)

/** Takeout names these two in the language of the account. */
private val LATER = setOf(
    "watch later", "später ansehen", "à regarder plus tard", "ver más tarde", "assistir mais tarde", "ver mais tarde", "guarda più tardi",
    "later bekijken", "do obejrzenia", "смотреть позже", "daha sonra izle", "المشاهدة لاحقًا", "後で見る", "나중에 볼 동영상",
)
private val LIKED = setOf("liked videos", "videos que me gustan", "vidéos j'aime", "mag ich-videos", "vídeos marcados como gostei", "الفيديوهات التي أعجبتني")

/** Reads a file, or every useful one in a zip. `name` is what a table out of the zip is called after. */
fun readTakeout(name: String, file: InputStream): Brought {
    val input = file.buffered()
    input.mark(4)
    val zip = input.read() == 'P'.code && input.read() == 'K'.code
    input.reset()
    val out = Takeout()
    if (zip) {
        val entries = ZipInputStream(input)
        for (e in generateSequence { entries.nextEntry }) if (listOf(".csv", ".json", ".html", ".db").any { e.name.endsWith(it, ignoreCase = true) }) out.take(e.name, entries.text())
    } else out.take(name, input.text())
    return out.all().takeIf { it != Brought() }
        ?: throw IOException(if (out.onlyNames) "This file only has the names of your playlists. Choose the zip from Google, or a playlist's own file" else "Nothing from YouTube in this file")
}

private fun InputStream.text(): String {
    val out = ByteArrayOutputStream()
    val buf = ByteArray(64 * 1024)
    while (out.size() < FILE_MAX) { val n = read(buf); if (n < 0) break; out.write(buf, 0, n) }
    return out.toString("UTF-8")
}

/** The channel id in an address like youtube.com/channel/UC… or a feed's. */
private fun channelIn(s: String): String? {
    val from = listOf("channel/", "channel_id=").firstOrNull { it in s }
    return (if (from == null) s else s.substringAfter(from)).take(24).takeIf(::isChannel)
}

/** The video id in an address, or the id alone. */
private fun videoIn(s: String): String? = s.removePrefix("/watch?v=").takeIf(::isId) ?: videoId(s)

private fun channel(id: String, name: String) = Channel(id, plainText(name.trim()))

/** Collects what files hold, one at a time. */
class Takeout {
    private val channels = mutableListOf<Channel>()
    private val lists = mutableListOf<Pair<String, List<Clip>>>()
    private val later = mutableListOf<Clip>()
    private val liked = mutableListOf<Clip>()
    private val watched = mutableListOf<Clip>()
    /** Tables of videos by the name of their file, and the names playlists have in `playlists.csv`. */
    private val tables = mutableListOf<Pair<String, List<Clip>>>()
    private val names = mutableListOf<String>()
    val onlyNames get() = names.isNotEmpty()

    fun take(name: String, file: String) {
        val text = file.trimStart('\uFEFF').trimStart()
        when {
            text.startsWith("{") || text.startsWith("[") -> {
                val from = watched.size
                // FreeTube writes one object a line, and its history in no order
                for (v in values(text).sortedByDescending { ((it as? JSONObject)?.opt("timeWatched") as? Number)?.toLong() ?: 0 }) walk(v, "")
                if ("\"titleUrl\"" in text) plainTitles(watched.subList(from, watched.size))
            }
            "<outline" in text -> for (part in text.split("<outline").drop(1)) {
                val tag = part.substringBefore('>')
                fun attr(name: String) = tag.substringAfter(" $name=\"", "\u0000").takeIf { it != "\u0000" }?.substringBefore('"')
                attr("xmlUrl")?.let(::channelIn)?.let { channels += channel(it, entities(attr("title") ?: attr("text").orEmpty())) }
            }
            text.startsWith("<") -> watched += text.splitToSequence("outer-cell").drop(1).mapNotNull(::seenIn)
            else -> table(name.substringAfterLast('/'), text)
        }
    }

    /** One of Takeout's tables: subscriptions, a playlist's videos, or what the playlists are called. */
    private fun table(file: String, text: String) {
        val clips = mutableListOf<Clip>()
        for (line in text.lineSequence()) {
            val row = parseCsvRow(line).map { it.trim() }
            val first = row.firstOrNull().orEmpty()
            when {
                // id, address, name. Other tables have channel ids too, but not with their address beside them
                row.size == 3 && isChannel(first) && channelIn(row[1]) == first -> channels += channel(first, row[2])
                isId(first) && (row.size == 1 || row.size == 2 && DATED.containsMatchIn(row[1])) -> clips += Clip(first)
                row.size > 5 && first.startsWith("PL") -> names += row.drop(1).filter { it.isNotEmpty() }
            }
        }
        if (clips.isNotEmpty()) tables += file.substringBeforeLast('.') to clips
    }

    /** Playlists under their own names: a file is called after its playlist, without what a file name can't hold and
     *  with "-videos" after it, in the language of the account. */
    private fun nameTables() {
        fun end(s: String) = s.substringAfterLast('-', "\u0000").takeIf { it != "\u0000" }?.trim()?.lowercase()
        val alike = tables.size > 2 && tables.map { end(it.first) }.toSet().size == 1
        fun flat(s: String) = s.map { if (it.isLetterOrDigit()) it else '_' }.joinToString("")
        for ((stem, clips) in tables) {
            val videos = end(stem)?.let { e -> alike || listOf("video", "vidéo", "vídeo").any(e::startsWith) } == true
            val name = if (videos) stem.substringBeforeLast('-').trim() else stem
            // long names are cut
            val own = names.firstOrNull { flat(it) == flat(name) || name.length > 40 && flat(it).startsWith(flat(name)) }
            when {
                // some accounts have them among their playlists, with an id like any other
                name.lowercase() in LATER -> later += clips
                name.lowercase().replace("\"", "") in LIKED -> liked += clips
                else -> lists += (own ?: name) to clips
            }
        }
        tables.clear()
    }

    /** Everything once, playlists of one name as one, and no more history than is kept. */
    fun all(): Brought {
        nameTables()
        val named = LinkedHashMap<String, List<Clip>>()
        for ((name, clips) in lists) plainText(name.trim()).let { if (it.isNotEmpty() && clips.isNotEmpty()) named[it] = named[it].orEmpty() + clips }
        fun once(clips: List<Clip>) = clips.distinctBy { it.id }
        return Brought(channels.distinctBy { it.id }, named.map { (name, clips) -> name to once(clips) }, once(later), once(liked), once(watched).take(WATCHED))
    }

    private fun walk(v: Any?, key: String) {
        when (v) {
            is JSONArray -> {
                val all = List(v.length()) { v.opt(it) }
                // Invidious and LibreTube, both oldest first
                if (key == "watch_history" || key == "watchHistory") watched += all.asReversed().mapNotNull(::clip)
                else for (x in all) if (x is String && key == "subscriptions") channelIn(x)?.let { channels += Channel(it) } else walk(x, key)
            }
            is JSONObject -> {
                val name = listOf("playlistName", "name", "title").firstNotNullOfOrNull { v.opt(it) as? String } ?: (v.opt("playlist") as? JSONObject)?.opt("name") as? String
                val videos = v.opt("videos") as? JSONArray ?: v.opt("relatedStreams") as? JSONArray
                val id = listOf("url", "id", "channelId").firstNotNullOfOrNull { k -> (v.opt(k) as? String)?.let(::channelIn) }
                when {
                    name != null && videos != null -> {
                        val clips = List(videos.length()) { videos.opt(it) }.mapNotNull(::clip).map { it.copy(stopped = 0.0, seen = 0) }
                        if (name.lowercase() in LATER) later += clips else lists += name to clips
                    }
                    v.has("titleUrl") -> seen(v)?.let(watched::add)
                    v.has("timeWatched") -> clip(v)?.let(watched::add)
                    id != null && name != null -> channels += channel(id, name)
                    else -> v.keys().forEach { walk(v.opt(it), it) }
                }
            }
        }
    }

    private companion object { val DATED = Regex("^\\d{4}[-/]\\d\\d.\\d\\d") }
}

/** The values one after another in `text`, or those of the list it is, as far as they can be read. */
private fun values(text: String): List<Any?> {
    val out = mutableListOf<Any?>()
    runCatching {
        val t = JSONTokener(text)
        val list = t.nextClean() == '['
        if (!list) t.back()
        while (true) {
            val c = t.nextClean()
            if (c == '\u0000' || list && c == ']') break
            if (c == ',') continue
            t.back()
            out += t.nextValue()
        }
    }
    return out
}

/** A video as other apps write it: its id, its address, or an object with either. */
private fun clip(v: Any?): Clip? {
    if (v is String) return videoIn(v)?.let { Clip(it) }
    if (v !is JSONObject) return null
    fun word(vararg keys: String) = keys.firstNotNullOfOrNull { v.opt(it) as? String }.orEmpty()
    fun number(vararg keys: String) = keys.firstNotNullOfOrNull { (v.opt(it) as? Number)?.toDouble() }?.coerceAtLeast(0.0) ?: 0.0
    return Clip(
        listOf("videoId", "id", "url").firstNotNullOfOrNull { k -> (v.opt(k) as? String)?.let(::videoIn) } ?: return null,
        plainText(word("title")), plainText(word("author", "uploader", "uploaderName")), channelIn(word("authorId", "uploaderUrl", "channelId")).orEmpty(),
        length = number("lengthSeconds", "duration"), stopped = number("watchProgress"), seen = (number("timeWatched") / 1000).toLong(),
    )
}

/** One line of Takeout's history: what it's about, when it's a video and not a song or an ad. */
private fun seen(v: JSONObject): Clip? {
    val ad = (v.opt("details") as? JSONArray)?.toString()?.contains("Google Ads") == true
    val title = v.opt("title") as? String ?: return null
    val by = (v.opt("subtitles") as? JSONArray)?.opt(0) as? JSONObject
    // a video that's gone has its address for a title
    if (ad || v.opt("header") == "YouTube Music" || "youtube.com/watch" in title) return null
    return Clip(videoId(v.opt("titleUrl") as? String ?: return null) ?: return null, plainText(title), plainText(by?.opt("name") as? String ?: ""), (by?.opt("url") as? String)?.let(::channelIn).orEmpty(),
        seen = (v.opt("time") as? String)?.let { runCatching { java.time.Instant.parse(it).epochSecond }.getOrNull() } ?: 0)
}

private val MONTHS = listOf("jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec")

/** "Dec 23, 2026, 1:27:11 PM CET" or "23.12.2026, 13:27:11 MEZ" in seconds since 1970, by the clock of `zone`. */
fun written(s: String, zone: ZoneId): Long? {
    val parts = s.split(Regex("[^\\p{L}\\p{N}]+")).filter { it.isNotEmpty() }
    val year = parts.indexOfFirst { it.length == 4 && it.toIntOrNull() != null }.takeIf { it >= 0 } ?: return null
    val before = parts.take(year).mapNotNull { it.toIntOrNull() }
    val month = parts.take(year).firstNotNullOfOrNull { p -> MONTHS.indexOf(p.take(3).lowercase()).takeIf { it >= 0 } }
    val (d, m) = if (before.size == 1 && month != null) before[0] to month + 1 else if (before.size == 2 && month == null) before[0] to before[1] else return null
    val clock = parts.drop(year + 1).map { it.toIntOrNull() }.takeWhile { it != null }.filterNotNull()
    if (clock.size != 3) return null
    val h = when (parts.getOrNull(year + 4)?.uppercase()) { "PM" -> clock[0] % 12 + 12; "AM" -> clock[0] % 12; else -> clock[0] }
    return runCatching { LocalDateTime.of(parts[year].toInt(), m, d, h, clock[1], clock[2]).atZone(zone).toEpochSecond() }.getOrNull()
}

/** The same from the page Takeout writes unless asked for JSON. */
private fun seenIn(cell: String): Clip? {
    if ("Google Ads" in cell || cell.substringAfter("--title\">", "").startsWith("YouTube Music")) return null
    val links = cell.split("<a href=\"").drop(1).map { a -> entities(a.substringBefore('"')) to plainText(entities(a.substringAfter('"').substringAfter('>').substringBefore("</a>"))) }
    val (url, title) = links.firstOrNull() ?: return null
    if ("youtube.com/watch" in title) return null
    val (by, channel) = links.getOrNull(1) ?: ("" to "")
    val seen = cell.split("<br>").firstNotNullOfOrNull { written(it.substringBefore('<'), ZoneId.systemDefault()) } ?: 0
    return Clip(videoId(url) ?: return null, title, channel, channelIn(by).orEmpty(), seen = seen)
}

/** The JSON says "Watched" with every title, in the language of the account: what they all begin or end with goes. */
private fun plainTitles(clips: MutableList<Clip>) {
    // up to the space beside the title
    fun same(all: List<String>) = all.reduce { a, b -> a.commonPrefixWith(b) }.indexOfLast { it.isWhitespace() } + 1
    val titles = clips.map { it.title }
    val (start, end) = if (clips.size > 20) same(titles) to same(titles.map { it.reversed() }) else 0 to 0
    clips.replaceAll { it.copy(title = it.title.drop(start).dropLast(end).removePrefix("Watched ")) }
}
