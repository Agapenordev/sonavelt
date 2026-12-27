// YouTube the way its website shows it, signed out: searching for videos, and what a video's page says.
// Port of youtube.rs. The calls block: run them off the main thread.
package app.sonavelt

import org.json.JSONArray
import org.json.JSONObject
import java.net.URLDecoder
import java.util.concurrent.FutureTask
import kotlin.concurrent.thread
import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient

/** What the home page offers to look into, in the words YouTube is searched with. */
val TOPICS = listOf("Gaming", "News", "Documentary", "Science", "Technology", "Comedy", "Sports", "Cooking", "Nature", "Travel", "Cars", "Podcast")

/** A video in a list. */
@Serializable
data class Clip(
    val id: String,
    val title: String = "",
    val channel: String = "",
    val channelId: String = "",
    val avatar: String? = null,
    /** As YouTube words them: "6.3M views", "7 years ago" */
    val views: String = "",
    val age: String = "",
    val length: Double = 0.0,
    /** When it came out, in seconds since 1970; 0 when only `age` says */
    val published: Long = 0,
    /** Where you stopped watching, in seconds */
    val stopped: Double = 0.0,
    /** When you watched it, in seconds since 1970; 0 when that isn't known */
    val seen: Long = 0,
    /** YouTube showed it as a Short */
    val short: Boolean = false,
    /** It was live when it was listed. Not saved: by the next start it may be over */
    @Transient val live: Boolean = false,
) {
    val isShort get() = short || length > 0 && length <= 60 || title.contains("#short", ignoreCase = true)

    /** How old it is at `now`, in words. */
    fun aged(now: Long) = if (published == 0L) age else ago(maxOf(now - published, 0))
}

/** About how many seconds "3 hours ago" is. */
fun since(age: String): Long? {
    val words = age.split(' ').dropWhile { it.toLongOrNull() == null }
    val unit = mapOf("second" to 1L, "minute" to 60L, "hour" to 3600L, "day" to 86400L, "week" to 604_800L, "month" to 2_592_000L, "year" to 31_536_000L)[words.getOrNull(1)?.removeSuffix("s")]
    return unit?.let { it * words[0].toLong() }
}

/** Seconds as YouTube says them: "3 hours ago". */
private fun ago(secs: Long): String {
    val (n, unit) = when {
        secs < 60 -> return "just now"
        secs < 3600 -> secs / 60 to "minute"
        secs < 86400 -> secs / 3600 to "hour"
        secs < 604_800 -> secs / 86400 to "day"
        secs < 2_592_000 -> secs / 604_800 to "week"
        secs < 31_536_000 -> secs / 2_592_000 to "month"
        else -> secs / 31_536_000 to "year"
    }
    return "$n $unit${if (n == 1L) "" else "s"} ago"
}

@Serializable
data class Channel(
    val id: String,
    val name: String = "",
    val avatar: String? = null,
    /** As YouTube words them: "@name", "4.86M subscribers" */
    @Transient val handle: String = "",
    @Transient val subscribers: String = "",
)

/** Videos found, what to ask for the ones after them, and the channels a search found. `orders`: the ones a channel's
 *  videos come in, and what to ask for each. */
class Found(val clips: List<Clip> = emptyList(), val more: String? = null, val channels: List<Channel> = emptyList(), val orders: List<Pair<String, String>> = emptyList())

enum class ChannelTab { Home, Videos, Playlists, Posts }

/** The top of a channel's page, and its Home. */
class ChannelPage(
    val channel: Channel,
    val verified: Boolean,
    val banner: String?,
    val about: String,
    /** "257 videos" */
    val count: String,
    /** The first of its links, and "and 3 more links" */
    val link: Pair<String, String>?,
    val links: String,
    /** What to ask for all it says about itself */
    val more: String?,
    /** The parts it has besides Home, and what to ask for each */
    val tabs: List<Pair<ChannelTab, String>>,
    val shelves: List<ChannelShelf>,
)

/** A line on a channel's Home, or everything on one of its other parts. */
class ChannelShelf(val title: String = "", val clips: List<Clip> = emptyList(), val sets: List<ClipSet> = emptyList(), val posts: List<Post> = emptyList(), val more: String? = null)

/** A playlist as a channel shows it. `count` is "11 videos". */
data class ClipSet(val id: String, val name: String, val count: String, val cover: String?)

/** Something a channel wrote. */
data class Post(
    val id: String,
    val text: String,
    val links: List<Pair<IntRange, Link>>,
    val age: String,
    val likes: String,
    /** Its pictures, and how wide each is for its height */
    val pictures: List<Pair<String, Float>>,
    val clip: Clip?,
    /** What a poll lets you choose from */
    val choices: List<String>,
)

/** All a channel says about itself. `links`: what each is called, how it reads and where it leads. */
class About(val text: String, val links: List<Triple<String, String, String>>, val address: String, val joined: String, val views: String, val country: String)

data class Comment(
    val id: String,
    val author: String = "",
    val channelId: String = "",
    val avatar: String? = null,
    val text: String = "",
    /** Links in the text, by the characters they cover */
    val links: List<Pair<IntRange, Link>> = emptyList(),
    val age: String = "",
    val likes: String = "",
    /** "3 replies", and what to ask for them */
    val replies: Pair<String, String>? = null,
    val pinned: Boolean = false,
    /** By the video's own channel */
    val creator: Boolean = false,
    /** The channel gave it a heart */
    val heart: Boolean = false,
)

/** `count` is empty when YouTube doesn't say; `orders`: Top and Newest, and what to ask for each. */
class Comments(val count: String = "", val list: List<Comment> = emptyList(), val more: String? = null, val orders: List<Pair<String, String>> = emptyList())

data class Chapter(val title: String, val start: Double)

sealed interface Link {
    /** Seconds into this video */
    data class Time(val at: Double) : Link
    data class Video(val id: String) : Link
    data class Channel(val id: String) : Link
    data class Web(val url: String) : Link
}

/** What a video's page says about it. */
class VideoPage(
    val title: String,
    val views: String,
    val date: String,
    val likes: String,
    val channel: String,
    val channelId: String,
    val avatar: String?,
    val subscribers: String,
    val description: String,
    /** Links in the description, by the characters they cover */
    val links: List<Pair<IntRange, Link>>,
    val related: List<Clip>,
    val chapters: List<Chapter> = emptyList(),
    /** What to ask for the comments; null when they're turned off */
    val comments: String? = null,
)

/** What a video can have, and its place in YouTube's filter. */
val FEATURES = listOf("Live" to 8, "4K" to 14, "HD" to 4, "HDR" to 25, "Subtitles" to 5, "Creative Commons" to 6, "360°" to 15)
val DATES = listOf("Any time", "Today", "This week", "This month", "This year")
val LENGTHS = listOf("Any length", "Under 3 min", "3 to 20 min", "Over 20 min", "Over an hour")

/** Which videos a search is for. `date` and `length`: the place in `DATES` and `LENGTHS`; `popular`: the most viewed first;
 *  `features`: a bit for each of `FEATURES`; `unwatched`: without what you watched. */
data class Filter(val date: Int = 0, val length: Int = 0, val popular: Boolean = false, val features: Int = 0, val unwatched: Boolean = false) {
    /** As YouTube takes it: a small protobuf in base64. */
    fun params(): String {
        val own = mutableListOf<Int>()
        if (date > 0) own += listOf(0x08, date + 1)
        own += listOf(0x10, 1)
        if (length > 0) own += listOf(0x18, listOf(4, 5, 2, 2)[length - 1])
        for ((_, field) in FEATURES.filterIndexed { i, _ -> features shr i and 1 == 1 }) {
            val key = field shl 3
            // a number over 127 takes two bytes
            own += if (key < 128) listOf(key, 1) else listOf(key and 127 or 128, key shr 7, 1)
        }
        val all = (if (popular) listOf(0x08, 3) else emptyList()) + listOf(0x12, own.size) + own
        return java.util.Base64.getEncoder().encodeToString(ByteArray(all.size) { all[it].toByte() })
    }

    /** The part YouTube doesn't do itself. */
    fun fits(c: Clip) = length != 4 || c.length >= 3600
}

object Videos {
    /** Search for channels only. */
    private const val CHANNELS_ONLY = "EgIQAg=="
    /** A channel's playlists. */
    private const val PLAYLISTS_TAB = "EglwbGF5bGlzdHPyBgQKAkIA"
    /** Search for videos only, from the last month. */
    private const val NEW_VIDEOS = "EgQIBBAB"
    /** A channel's videos, newest first. */
    private const val VIDEOS_TAB = "EgZ2aWRlb3PyBgQKAjoA"
    /** The search on a channel's page. */
    private const val SEARCH_TAB = "EgZzZWFyY2jyBgQKAloA"

    /** YouTube Music's search for albums, EPs and singles only. */
    private const val MUSIC_ALBUMS = "EgWKAQIYAWoQEAMQBBAJEAoQBRAREBAQFQ=="

    private fun ask(endpoint: String, body: JSONObject, site: String = "www", client: String = "WEB", version: String = "2.20261201.00.00"): JSONObject = try {
        YouTube.innertube(endpoint, JSONObject().put("clientName", client).put("clientVersion", version).put("hl", "en"), body, site)
    } catch (e: java.io.IOException) { throw java.io.IOException("Couldn't reach YouTube", e) }

    fun search(query: String, filter: Filter = Filter()): Found {
        fun of(body: JSONObject) = runCatching { found(ask("search", body)).channels }.getOrDefault(emptyList())
        val channels = FutureTask {
            // a search for everything says whether a channel is meant; then there are more like it
            val meant = if (filter == Filter()) of(JSONObject().put("query", query)) else emptyList()
            val more = if (meant.isEmpty()) emptyList() else of(JSONObject().put("query", query).put("params", CHANNELS_ONLY))
            // the ones after it only when somebody watches them
            (meant + more.filter { c -> c.subscribers.any { it in "KMB" } }).distinctBy { it.id }.take(12)
        }
        thread(block = channels::run)
        val f = fitting(found(ask("search", JSONObject().put("query", query).put("params", filter.params()))), filter)
        return Found(f.clips, f.more, channels.get())
    }

    /** The results after the ones that came with `more`. */
    fun searchMore(more: String, filter: Filter = Filter()) = fitting(found(ask("search", JSONObject().put("continuation", more))), filter)

    /** Only what the filter lets through, from a few pages further on when that's next to nothing. */
    private fun fitting(first: Found, filter: Filter): Found {
        var clips = first.clips.filter(filter::fits)
        var more = first.more
        for (page in 1..4) {
            if (clips.size >= minOf(first.clips.size, 6)) break
            val next = more?.let { runCatching { found(ask("search", JSONObject().put("continuation", it))) }.getOrNull() } ?: break
            clips = (clips + next.clips.filter(filter::fits)).distinctBy { it.id }
            more = next.more
        }
        return Found(clips, more, first.channels)
    }

    /** New videos on a topic. */
    fun topic(name: String) = found(ask("search", JSONObject().put("query", name).put("params", NEW_VIDEOS)))

    /** The home page: `own` (new ones from your channels) among videos related to the `seeds`, those of channels `close`
     *  to you first, or a little of several topics when there are none. YouTube makes no home page for someone signed out. */
    fun feed(seeds: List<String>, own: List<Clip>, close: Map<String, Double>): Found {
        val asks: List<() -> List<Clip>> = if (seeds.isEmpty()) TOPICS.take(5).map { { topic(it).clips } } else seeds.map { { page(it).related } }
        val lists = asks.map { ask -> FutureTask { runCatching(ask) }.also { thread(block = it::run) } }.map { it.get() }
        if (own.isEmpty() && lists.all { it.isFailure }) lists.first().getOrThrow()
        // it goes on from more of yours: see `Tube.find`
        return Found(blend(own, lists.mapNotNull { it.getOrNull() }, close), "feed")
    }

    /** How many disliked a video, by the estimate of Return YouTube Dislike: YouTube itself no longer says. */
    fun dislikes(id: String): String? =
        fetchBytes("https://returnyoutubedislikeapi.com/votes?videoId=$id")?.let { JSONObject(String(it)).optLong("dislikes", -1) }?.takeIf { it >= 0 }?.let(::short)

    fun page(id: String) = parsePage(ask("next", JSONObject().put("videoId", id)), id) ?: throw java.io.IOException("This video isn't available")

    fun channel(id: String) = parseChannel(ask("browse", JSONObject().put("browseId", id)), id) ?: throw java.io.IOException("This channel isn't available")

    /** A channel's videos, newest first. */
    fun videosOf(id: String): Found {
        val answer = ask("browse", JSONObject().put("browseId", id).put("params", VIDEOS_TAB))
        val page = parseChannel(answer, id) ?: throw java.io.IOException("This channel isn't available")
        val tab = under(answer, "richGridRenderer").firstOrNull()
        val found = uploads(tab, page.channel)
        return Found(found.clips, found.more, orders = under(tab["header"], "chipViewModel").mapNotNull { c -> (under(c, "token").firstOrNull() as? String)?.let { ((c["text"] as? String).orEmpty()) to it } })
    }

    /** A channel's videos about some words. */
    fun searchIn(id: String, words: String) = found(ask("browse", JSONObject().put("browseId", id).put("params", SEARCH_TAB).put("query", words)).opt("contents")).let { f -> Found(f.clips.filter { !it.isShort }, f.more) }

    /** One of the other parts of a channel's page, or more of it: `of` is what the page or the part said to ask for. */
    fun partOf(channel: Channel, of: String, further: Boolean): ChannelShelf {
        val answer = ask("browse", if (further) JSONObject().put("continuation", of) else JSONObject().put("browseId", channel.id).put("params", of))
        // the head of the page has more to ask for too
        return shelf(answer["contents"] ?: answer, channel)
    }

    fun about(more: String) = parseAbout(ask("browse", JSONObject().put("continuation", more))) ?: throw java.io.IOException("YouTube's answer couldn't be read")

    /** A channel's videos in another order, or the ones after those already there. */
    fun channelMore(token: String, of: Channel) = uploads(ask("browse", JSONObject().put("continuation", token)), of)

    fun comments(token: String, id: String) = parseComments(ask("next", JSONObject().put("continuation", token)), id)

    /** A channel's newest long videos with the times they came out, from the feed YouTube keeps for readers. Without lengths. */
    fun newest(channelId: String): List<Clip> {
        val c = open("https://www.youtube.com/feeds/videos.xml?playlist_id=UULF${channelId.removePrefix("UC")}", 12_000)
        try {
            return when (c.responseCode) {
                200 -> parseFeed(c.inputStream.bufferedReader().readText())
                404 -> emptyList() // no long videos at all
                else -> throw java.io.IOException("Couldn't reach YouTube")
            }
        } finally { c.disconnect() }
    }

    /** `newest` from the channel's own page, for when the feeds are down. When they came out is only about right. */
    fun latest(channelId: String, now: Long): List<Clip> = videosOf(channelId).clips.take(15).map { c -> c.copy(published = since(c.age)?.let { now - it } ?: 0) }

    /** What up to 50 videos are called, whose they are and how long: YouTube makes a playlist of any videos you name, and
     *  a playlist says that of each. Those that are gone are left out. */
    fun named(ids: List<String>): List<Clip> {
        val c = open("https://www.youtube.com/watch_videos?video_ids=${ids.joinToString(",")}", 12_000).apply { instanceFollowRedirects = false }
        val to = (try { c.getHeaderField("Location") } finally { c.disconnect() })?.takeIf { "/watch?v=" in it } ?: throw java.io.IOException("Couldn't reach YouTube")
        val list = to.split('?', '&').firstOrNull { it.startsWith("list=") }?.removePrefix("list=")
            // one id that never was a video spoils the whole list
            ?: return if (ids.size < 2) emptyList() else named(ids.take(ids.size / 2)) + named(ids.drop(ids.size / 2))
        return listed(ask("browse", JSONObject().put("browseId", "VL$list")))
    }

    /** The releases YouTube Music finds for these words, best first. */
    fun releases(words: String): List<Release> =
        under(ask("search", JSONObject().put("query", words).put("params", MUSIC_ALBUMS), "music", "WEB_REMIX", "1.20261201.01.00"), "musicResponsiveListItemRenderer").mapNotNull(::release)

    /** A public playlist's name and all its videos, a hundred at a time. */
    fun playlist(id: String): Pair<String, List<Clip>> {
        val gone = java.io.IOException("This playlist is private or gone")
        var answer = runCatching { ask("browse", JSONObject().put("browseId", "VL$id")) }.getOrElse { throw gone }
        val name = answer["metadata"]["playlistMetadataRenderer"]["title"] as? String ?: throw gone
        var clips = listed(answer)
        while (clips.size < 5000) {
            answer = ask("browse", JSONObject().put("continuation", next(answer) ?: break))
            val all = (clips + listed(answer)).distinctBy { it.id }
            if (all.size == clips.size) break
            clips = all
        }
        return plainText(name) to clips
    }

    /** All public playlists of a channel by its address, with their videos. */
    fun playlistsOf(channel: String): List<Pair<String, List<Clip>>> {
        val gone = java.io.IOException("This channel isn't available")
        val page = runCatching { ask("navigation/resolve_url", JSONObject().put("url", channel)) }.getOrElse { throw gone }
        val id = under(page, "browseId").firstNotNullOfOrNull { (it as? String)?.takeIf(::isChannel) } ?: throw gone
        var answer = ask("browse", JSONObject().put("browseId", id).put("params", PLAYLISTS_TAB))
        val ids = LinkedHashSet<String>()
        while (true) {
            // the head of the page has more to ask for too, but of the channel's description
            val list = answer["contents"] ?: answer
            val before = ids.size
            under(list, "lockupViewModel").filter { it["contentType"] == "LOCKUP_CONTENT_TYPE_PLAYLIST" }.mapNotNullTo(ids) { l -> (l["contentId"] as? String)?.takeIf { it.startsWith("PL") } }
            val more = next(list)?.takeIf { ids.size in before + 1..199 } ?: break
            answer = ask("browse", JSONObject().put("continuation", more))
        }
        if (ids.isEmpty()) throw java.io.IOException("This channel has no public playlists")
        return ids.chunked(4).flatMap { some ->
            some.map { FutureTask { runCatching { playlist(it) }.getOrNull() }.also { t -> thread(block = t::run) } }.mapNotNull { it.get() }
        }.filter { it.second.isNotEmpty() }.ifEmpty { throw java.io.IOException("Couldn't reach YouTube") }
    }

    private fun listed(answer: JSONObject) = under(answer, "lockupViewModel").mapNotNull(::fromLockup).distinctBy { it.id }
}

/** How far down the videos beside one of yours are still about the same: after that YouTube fills up with what's popular. */
private const val NEAR = 12

/** One list of several: first what YouTube puts high beside your videos, beside more than one of them, or by channels you
 *  watch, with one of your channels' new videos in every two. Every video once, no channel twice in nine, and no Shorts. */
fun blend(own: List<Clip>, beside: List<List<Clip>>, close: Map<String, Double>): List<Clip> {
    val related = beside.map { l -> l.filterIndexed { i, c -> !c.isShort && (i < NEAR || c.channelId in close) } }
    val score = HashMap<String, Double>()
    for (l in related) l.forEachIndexed { i, c -> score[c.id] = (score[c.id] ?: (0.15 * (close[c.channelId] ?: 0.0))) + 1.0 / (4 + i) }
    val news = own.distinctBy { it.id }.toMutableList()
    val picks = related.flatten().distinctBy { it.id }.filter { c -> news.none { it.id == c.id } }.sortedByDescending { score[it.id] }.toMutableList()
    val out = mutableListOf<Clip>()
    fun next(from: MutableList<Clip>) = from.firstOrNull { c -> c.channelId.isEmpty() || out.takeLast(8).none { it.channelId == c.channelId } }?.also { from.remove(it) }
    while (true) out += (if (out.size % 2 == 0) next(news) ?: next(picks) else next(picks) ?: next(news)) ?: break
    // all that's left is by the same few: only to fill the page
    return out + (picks + news).take(maxOf(24 - out.size, 0))
}

/** The address of the channel a pasted link or "@name" is of. */
fun channelLink(pasted: String): String? {
    val link = pasted.trim()
    val path = if (link.startsWith("@")) link else link.takeIf { it.startsWith("http") }?.substringAfter("youtube.com/", "") ?: return null
    val parts = path.split('/', '?', '#').filter { it.isNotEmpty() }
    val kind = parts.firstOrNull() ?: return null
    val own = if (kind in listOf("channel", "c", "user") && parts.size > 1) "$kind/${parts[1]}" else kind.takeIf { it.length > 1 && it.startsWith("@") } ?: return null
    return "https://www.youtube.com/$own".takeIf { own.none(Char::isWhitespace) }
}

/** The playlist a pasted link leads to, unless it leads to a video in one. */
fun playlistId(link: String): String? = link.trim().takeIf { it.startsWith("http") }?.substringAfter("youtube.com/playlist?", "")?.split('&', '#')
    ?.firstOrNull { it.startsWith("list=") }?.removePrefix("list=")?.takeIf { id -> id.length > 10 && id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' } }

/** The video a pasted YouTube link leads to. */
fun videoId(link: String): String? {
    val rest = link.trim().let { l -> listOf("https://", "http://").firstOrNull(l::startsWith)?.let(l::removePrefix) } ?: return null
    val path = rest.substringAfter('/', "")
    val id = when (rest.substringBefore('/').removePrefix("www.").removePrefix("m.")) {
        "youtu.be" -> path
        "youtube.com", "music.youtube.com" -> listOf("shorts/", "embed/", "live/").firstOrNull(path::startsWith)?.let(path::removePrefix)
            ?: path.takeIf { it.startsWith("watch?") }?.removePrefix("watch?")?.split('&')?.firstOrNull { it.startsWith("v=") }?.removePrefix("v=")
        else -> null
    }
    return id?.split('?', '&', '#', '/')?.first()?.takeIf(::isId)
}

/** A release YouTube Music knows, and the playlist its songs are in. `kind` is "Album", "EP" or "Single". */
data class Release(val title: String, val artist: String, val kind: String, val year: String, val list: String)

fun release(row: Any?): Release? {
    fun column(i: Int) = words(items(row["flexColumns"]).getOrNull(i)["musicResponsiveListItemFlexColumnRenderer"]["text"])
    val about = column(1).split(" • ")
    val year = about.last().takeIf { y -> y.length == 4 && y.all { it in '0'..'9' } }
    val (kind, artist) = (if (year == null) about else about.dropLast(1)).takeIf { it.size == 2 } ?: return null
    val list = under(row, "playlistId").firstNotNullOfOrNull { l -> (l as? String)?.takeIf { it.startsWith("OLAK5uy_") } } ?: return null
    return Release(column(0), artist, kind, year.orEmpty(), list)
}

fun isId(id: String) = id.length == 11 && id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }

/** Null where JSONObject's own would throw: call it on an `Any?`. */
private operator fun Any?.get(key: String): Any? = (this as? JSONObject)?.opt(key)
private fun items(v: Any?): List<Any?> = (v as? JSONArray)?.let { a -> List(a.length()) { a.opt(it) } }.orEmpty()

/** Every value under `key`, however deep: YouTube moves its lists around more often than it renames what's in them. */
private fun under(v: Any?, key: String, out: MutableList<Any?> = mutableListOf()): List<Any?> {
    when (v) {
        is JSONObject -> v.keys().forEach { k -> if (k == key) out += v.opt(k); under(v.opt(k), key, out) }
        is JSONArray -> items(v).forEach { under(it, key, out) }
    }
    return out
}

/** Text in any of the three ways YouTube writes it. */
private fun words(v: Any?): String =
    plainText((v["simpleText"] ?: v["content"]) as? String ?: items(v["runs"]).joinToString("") { it["text"] as? String ?: "" }).trim()

/** "1:02:03" in seconds. Anything else, like "LIVE", isn't a length. */
fun seconds(s: String): Double? =
    s.split(':').fold(0.0 as Double?) { sum, part -> part.trim().toUIntOrNull()?.let { n -> sum?.let { it * 60 + n.toDouble() } } }?.takeIf { it > 0 }

private fun largest(sources: Any?): String? =
    (items(sources).maxByOrNull { (it["width"] as? Number)?.toInt() ?: 0 }["url"] as? String)?.let { if (it.startsWith("//")) "https:$it" else it }?.takeIf { it.startsWith("https://") }

/** Whose a video is; the first of them when several channels made it together. */
fun maker(v: Any?): Channel {
    val first = under(v, "listItemViewModel").firstOrNull() ?: return Channel(channelId(v), words(v["title"]), largest(v["thumbnail"]["thumbnails"]), subscribers = words(v["subscriberCountText"]))
    // "@name • 12M subscribers", with marks for the direction of the text around each
    val subtitle = words(first["subtitle"]).filter { it !in "\u200E\u200F\u2066\u2067\u2068\u2069" }
    return Channel(channelId(v), words(first["title"]), largest(first["leadingAccessory"]["avatarViewModel"]["image"]["sources"]), subscribers = subtitle.split('•').map { it.trim() }.firstOrNull { " subscriber" in it }.orEmpty())
}

private fun channelId(v: Any?) = under(v, "browseId").firstNotNullOfOrNull { (it as? String)?.takeIf { id -> id.startsWith("UC") } }.orEmpty()

fun found(answer: Any?) = Found(
    under(answer, "videoRenderer").mapNotNull(::fromSearch).distinctBy { it.id },
    next(answer),
    under(answer, "channelRenderer").mapNotNull(::fromChannel),
)

/** What to ask for the rest of a list. */
private fun next(v: Any?): String? = under(v, "continuationItemRenderer").firstNotNullOfOrNull { it["continuationEndpoint"]["continuationCommand"]["token"] as? String }

fun isChannel(id: String) = id.length == 24 && id.startsWith("UC") && id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }

private fun fromChannel(v: Any?): Channel? {
    val a = words(v["subscriberCountText"])
    val b = words(v["videoCountText"])
    // YouTube puts the handle where the subscribers belong, and those where the videos do
    val (handle, subscribers) = if (a.startsWith("@")) a to b else "" to a
    return Channel((v["channelId"] as? String)?.takeIf(::isChannel) ?: return null, words(v["title"]), largest(v["thumbnail"]["thumbnails"]), handle, subscribers)
}

/** A list on a channel's own page, which doesn't say whose the videos are. */
private fun uploads(answer: Any?, of: Channel) = Found(
    under(answer, "lockupViewModel").mapNotNull(::fromLockup).distinctBy { it.id }.map { it.copy(channel = of.name, channelId = of.id, avatar = of.avatar) }, next(answer),
)

fun parseChannel(answer: JSONObject, id: String): ChannelPage? {
    val meta = answer["metadata"]["channelMetadataRenderer"]
    val header = answer["header"]["pageHeaderRenderer"]["content"]["pageHeaderViewModel"]
    val name = meta["title"] as? String ?: return null
    val parts = under(header, "metadataParts").flatMap(::items).map { words(it["text"]) }
    val channel = Channel(id, plainText(name), largest(meta["avatar"]["thumbnails"]), parts.firstOrNull { it.startsWith("@") }.orEmpty(), parts.firstOrNull { " subscriber" in it }.orEmpty())
    val first = header["attribution"]["attributionViewModel"]
    return ChannelPage(
        channel,
        verified = under(header["title"], "imageName").any { it.toString().startsWith("CHECK_CIRCLE") },
        banner = largest(under(header, "imageBannerViewModel").firstOrNull()["image"]["sources"]),
        about = (meta["description"] as? String).orEmpty().trim(),
        count = parts.firstOrNull { " video" in it && !it.startsWith("@") }.orEmpty(),
        link = described(first["text"], "").second.firstNotNullOfOrNull { it.second as? Link.Web }?.let { words(first["text"]) to it.url },
        links = words(first["suffix"]),
        more = under(header, "continuationCommand").firstNotNullOfOrNull { it["token"] as? String },
        tabs = under(answer, "tabRenderer").mapNotNull { t ->
            val tab = ChannelTab.entries.drop(1).firstOrNull { it.name == t["title"] } ?: return@mapNotNull null
            (t["endpoint"]["browseEndpoint"]["params"] as? String)?.let { tab to it }
        },
        // those of Shorts, members and other channels come out empty
        shelves = under((answer as Any?)["contents"], "shelfRenderer").map { shelf(it, channel, words(it["title"])) }.filter { it.clips.isNotEmpty() || it.sets.isNotEmpty() || it.posts.isNotEmpty() },
    )
}

/** The videos, playlists and posts in a part of a channel's page. */
private fun shelf(v: Any?, of: Channel, title: String = ""): ChannelShelf {
    val lockups = under(v, "lockupViewModel")
    return ChannelShelf(
        title,
        // videos made with others say whose they are
        lockups.mapNotNull(::fromLockup).filter { !it.isShort }.distinctBy { it.id }.map { if (it.channel.isEmpty()) it.copy(channel = of.name, channelId = of.id) else it },
        lockups.mapNotNull { l ->
            if (l["contentType"] != "LOCKUP_CONTENT_TYPE_PLAYLIST") return@mapNotNull null
            ClipSet(
                (l["contentId"] as? String)?.takeIf { it.startsWith("PL") } ?: return@mapNotNull null, words(l["metadata"]["lockupMetadataViewModel"]["title"]),
                under(l["contentImage"], "thumbnailBadgeViewModel").firstNotNullOfOrNull { b -> (b["text"] as? String)?.takeIf { " video" in it } }.orEmpty(),
                under(l["contentImage"], "sources").firstNotNullOfOrNull(::largest),
            )
        }.distinctBy { it.id },
        (under(v, "backstagePostRenderer") + under(v, "postRenderer")).mapNotNull(::fromPost).distinctBy { it.id },
        next(v),
    )
}

private fun fromPost(v: Any?): Post? {
    val text = StringBuilder()
    val links = mutableListOf<Pair<IntRange, Link>>()
    for (run in items(v["contentText"]["runs"])) {
        val to = run["navigationEndpoint"]
        val video = to["watchEndpoint"]["videoId"] as? String
        val channel = (to["browseEndpoint"]["browseId"] as? String)?.takeIf(::isChannel)
        val link = if (video != null) Link.Video(video) else if (channel != null) Link.Channel(channel) else (to["urlEndpoint"]["url"] as? String)?.let(::outside)?.let(Link::Web)
        val from = text.length
        text.append(run["text"] as? String ?: "")
        if (link != null && text.length > from) links += (from until text.length) to link
    }
    val with = v["backstageAttachment"]
    return Post(
        v["postId"] as? String ?: return null, text.toString(), links, words(v["publishedTimeText"]), words(v["voteCount"]),
        under(with, "backstageImageRenderer").mapNotNull { i ->
            val all = i["image"]["thumbnails"]
            val best = items(all).maxByOrNull { (it["width"] as? Number)?.toInt() ?: 0 }
            val (w, h) = listOf("width", "height").map { (best[it] as? Number)?.toFloat() ?: 0f }
            if (w > 0 && h > 0) largest(all)?.let { it to w / h } else null
        },
        fromSearch(with["videoRenderer"]),
        under(with, "choices").flatMap(::items).map { words(it["text"]) },
    )
}

fun parseAbout(answer: JSONObject): About? {
    val a = under(answer, "aboutChannelViewModel").firstOrNull() ?: return null
    fun said(key: String) = (a[key] as? String).orEmpty()
    val links = items(a["links"]).mapNotNull { l ->
        val link = l["channelExternalLinkViewModel"]
        val reads = words(link["link"])
        val to = under(link["link"], "urlEndpoint").firstNotNullOfOrNull { (it["url"] as? String)?.let(::outside) } ?: "https://$reads".takeIf { reads.isNotEmpty() }
        to?.let { Triple(words(link["title"]), reads, it) }
    }
    return About(said("description").trim(), links, said("displayCanonicalChannelUrl"), words(a["joinedDateText"]), said("viewCountText"), said("country"))
}

fun parseComments(answer: JSONObject, id: String): Comments {
    val header = under(answer, "commentsHeaderRenderer").firstOrNull()
    val bodies = under(answer, "commentEntityPayload").associateBy { it["properties"]["commentId"] as? String }
    val hearts = under(answer, "engagementToolbarStateEntityPayload").filter { it["heartState"] == "TOOLBAR_HEART_STATE_HEARTED" }.mapNotNull { it["key"] as? String }.toSet()
    // the replies to a comment come without the thread around them
    val threads = under(answer, "commentThreadRenderer").ifEmpty { under(answer, "commentViewModel") }
    val list = threads.mapNotNull { t ->
        val view = under(t, "commentViewModel").firstOrNull { it["commentId"] is String } ?: t
        val body = bodies[view["commentId"] as? String ?: return@mapNotNull null] ?: return@mapNotNull null
        val author = body["author"]
        val replies = t["replies"]["commentRepliesRenderer"]
        val (text, links) = described(body["properties"]["content"], id)
        Comment(
            id = body["properties"]["commentId"] as String,
            author = (author["displayName"] as? String).orEmpty(),
            channelId = (author["channelId"] as? String).orEmpty(),
            avatar = (author["avatarThumbnailUrl"] as? String)?.takeIf { it.startsWith("https://") },
            text = text,
            links = links,
            age = (body["properties"]["publishedTime"] as? String).orEmpty(),
            likes = (body["toolbar"]["likeCountNotliked"] as? String).orEmpty().trim(),
            replies = next(replies)?.let { words(replies["viewReplies"]["buttonRenderer"]["text"]) to it },
            pinned = view["pinnedText"] is String,
            creator = author["isCreator"] == true,
            heart = view["toolbarStateKey"] as? String in hearts,
        )
    }
    // the threads carry the way to their replies: only what stands after them leads on
    val more = under(answer, "continuationItems").mapNotNull { items(it).lastOrNull()["continuationItemRenderer"] }.firstNotNullOfOrNull {
        (it["continuationEndpoint"] ?: it["button"]["buttonRenderer"]["command"])["continuationCommand"]["token"] as? String
    }
    return Comments(
        words(header["countText"]).takeWhile { it in '0'..'9' || it in ",.KM" }, list, more,
        under(header, "subMenuItems").flatMap(::items).mapNotNull { o -> (o["serviceEndpoint"]["continuationCommand"]["token"] as? String)?.let { (o["title"] as? String).orEmpty() to it } },
    )
}

/** Undo the escapes of XML. */
fun entities(s: String) = s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&amp;", "&")

/** The videos in a channel's feed. */
fun parseFeed(xml: String): List<Clip> = xml.split("<entry>").drop(1).mapNotNull { entry ->
    fun tag(name: String) = entry.substringAfter("<$name>", "").substringBefore("</").trim()
    val views = entry.substringAfter("<media:statistics views=\"", "").substringBefore('"').toLongOrNull()
    Clip(
        id = tag("yt:videoId").takeIf(::isId) ?: return@mapNotNull null,
        title = plainText(entities(tag("title"))),
        channel = plainText(entities(tag("name"))),
        channelId = tag("yt:channelId").takeIf(::isChannel) ?: return@mapNotNull null,
        views = views?.let { "${short(it)} view${if (it == 1L) "" else "s"}" }.orEmpty(),
        published = runCatching { java.time.OffsetDateTime.parse(tag("published")).toEpochSecond() }.getOrNull() ?: return@mapNotNull null,
    )
}

/** 1234567 as "1.2M". */
fun short(n: Long): String {
    fun tenth(unit: Long) = "${n / unit}" + (n / (unit / 10) % 10).let { if (it == 0L) "" else ".$it" }
    return when {
        n < 1000 -> "$n"
        n < 10_000 -> tenth(1000) + "K"
        n < 1_000_000 -> "${n / 1000}K"
        n < 10_000_000 -> tenth(1_000_000) + "M"
        n < 1_000_000_000 -> "${n / 1_000_000}M"
        else -> tenth(1_000_000_000) + "B"
    }
}

/** "1,848,951,425 views" as lists word it: "1.8B views". */
fun brief(views: String): String = views.substringBefore(' ').replace(",", "").toLongOrNull()?.let { "${short(it)} ${views.substringAfter(' ')}" } ?: views

/** A search result. One without a length that isn't live hasn't begun yet, and is left out. */
private fun fromSearch(v: Any?): Clip? = Clip(
    id = (v["videoId"] as? String)?.takeIf(::isId) ?: return null,
    title = words(v["title"]),
    channel = words(v["ownerText"]),
    channelId = channelId(v["ownerText"]),
    avatar = largest(v["channelThumbnailSupportedRenderers"]["channelThumbnailWithLinkRenderer"]["thumbnail"]["thumbnails"]),
    views = words(v["shortViewCountText"]),
    age = words(v["publishedTimeText"]),
    length = if (liveNow(v)) 0.0 else seconds(words(v["lengthText"])) ?: return null,
    live = liveNow(v),
)

private fun liveNow(v: Any?) = items(v["badges"]).any { it["metadataBadgeRenderer"]["style"] == "BADGE_STYLE_TYPE_LIVE_NOW" }

/** A related video, or one in any of YouTube's newer lists. */
fun fromLockup(v: Any?): Clip? {
    if (v["contentType"] != "LOCKUP_CONTENT_TYPE_VIDEO") return null
    val id = (v["contentId"] as? String)?.takeIf(::isId) ?: return null
    val badges = under(v["contentImage"], "thumbnailBadgeViewModel")
    val live = badges.any { it["badgeStyle"] == "THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE" }
    val length = if (live) 0.0 else badges.firstNotNullOfOrNull { (it["text"] as? String)?.let(::seconds) } ?: return null
    val meta = v["metadata"]["lockupMetadataViewModel"]
    var (channel, views, age) = listOf("", "", "")
    for (part in under(meta["metadata"], "metadataParts").flatMap(::items)) {
        val text = words(part["text"])
        val label = part["accessibilityLabel"] as? String ?: text
        when {
            label.endsWith(" ago") -> age = label
            live && text.endsWith(" watching") -> views = text
            " view" in label || " view" in text -> views = if (" view" in text) text else "$text views"
            channel.isEmpty() -> channel = text
        }
    }
    // the still of a Short is cut in a way of its own
    val short = under(v["contentImage"], "url").any { "sqp=-oaymwF" in it.toString() }
    return Clip(id, words(meta["title"]), channel, channelId(meta), largest(under(meta["image"], "sources").firstOrNull()), views, age, length, short = short, live = live)
}

fun parsePage(answer: JSONObject, id: String): VideoPage? {
    val main = under(answer, "videoPrimaryInfoRenderer").firstOrNull() ?: return null
    val side = under(answer, "videoSecondaryInfoRenderer").firstOrNull() ?: return null
    val owner = maker(side["owner"]["videoOwnerRenderer"])
    val likes = under(main, "likeButtonViewModel").flatMap { under(it, "title") }.firstNotNullOfOrNull { it as? String }.orEmpty()
    val (description, links) = described(side["attributedDescription"], id)
    // the ones the channel wrote before those YouTube made up
    val chapters = under(answer, "markersMap").flatMap(::items).sortedBy { it["key"] != "DESCRIPTION_CHAPTERS" }.map { l ->
        items(l["value"]["chapters"]).mapNotNull { c -> c["chapterRenderer"].let { r -> (r["timeRangeStartMillis"] as? Number)?.let { Chapter(words(r["title"]), it.toDouble() / 1000) } } }
    }.firstOrNull { it.size > 1 }.orEmpty()
    return VideoPage(
        title = words(main["title"]),
        views = words(main["viewCount"]["videoViewCountRenderer"]["viewCount"]),
        date = words(main["dateText"]),
        // "Like" stands there when the count is hidden
        likes = likes.takeIf { it.isNotEmpty() && it[0] in '0'..'9' }.orEmpty(),
        channel = owner.name,
        channelId = owner.id,
        avatar = owner.avatar,
        subscribers = owner.subscribers,
        description = description,
        links = links,
        related = under((answer as Any?)["contents"]["twoColumnWatchNextResults"]["secondaryResults"], "lockupViewModel").mapNotNull(::fromLockup).filter { it.id != id }.distinctBy { it.id },
        chapters = chapters,
        comments = next(under(answer, "itemSectionRenderer").firstOrNull { it["sectionIdentifier"] == "comment-item-section" }),
    )
}

/** A description or a comment, and its links, which YouTube places the way Kotlin counts characters. */
fun described(v: Any?, id: String): Pair<String, List<Pair<IntRange, Link>>> {
    val text = v["content"] as? String ?: ""
    val links = items(v["commandRuns"]).mapNotNull { run ->
        val from = (run["startIndex"] as? Number)?.toInt() ?: return@mapNotNull null
        val to = from + ((run["length"] as? Number)?.toInt() ?: return@mapNotNull null)
        val command = run["onTap"]["innertubeCommand"]
        val video = command["watchEndpoint"]["videoId"] as? String
        val link = when {
            video == id -> Link.Time((command["watchEndpoint"]["startTimeSeconds"] as? Number)?.toDouble() ?: 0.0)
            video != null && isId(video) -> Link.Video(video)
            else -> Link.Web((command["urlEndpoint"]["url"] as? String)?.let(::outside) ?: return@mapNotNull null)
        }
        if (from < 0 || to > text.length || from >= to) null else (from until to) to link
    }
    return text to links
}

/** Where a link leads, without passing through YouTube's redirect page. */
fun outside(url: String): String? {
    val target = if ("/redirect?" !in url) url else
        url.substringAfter("/redirect?").split('&').firstOrNull { it.startsWith("q=") }?.let { runCatching { URLDecoder.decode(it.removePrefix("q="), "UTF-8") }.getOrNull() }
    return target?.takeIf { it.startsWith("https://") || it.startsWith("http://") }
}
