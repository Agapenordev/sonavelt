// YouTube the way its website shows it, signed out: searching for videos, and what a video's page says.
// Port of youtube.rs. The calls block: run them off the main thread.
package app.sonavelt

import org.json.JSONArray
import org.json.JSONObject
import java.net.URLDecoder
import java.util.concurrent.FutureTask
import kotlin.concurrent.thread
import kotlinx.serialization.Serializable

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
)

/** Videos found, and what to ask for the ones after them. */
class Found(val clips: List<Clip> = emptyList(), val more: String? = null)

sealed interface Link {
    /** Seconds into this video */
    data class Time(val at: Double) : Link
    data class Video(val id: String) : Link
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
)

object Videos {
    /** Search for videos only, without channels, playlists and films. */
    private const val VIDEOS_ONLY = "EgIQAQ=="
    /** The same, from the last month. */
    private const val NEW_VIDEOS = "EgQIBBAB"

    private fun ask(endpoint: String, body: JSONObject): JSONObject = try {
        YouTube.innertube(endpoint, JSONObject().put("clientName", "WEB").put("clientVersion", "2.20261201.00.00").put("hl", "en"), body)
    } catch (e: java.io.IOException) { throw java.io.IOException("Couldn't reach YouTube", e) }

    fun search(query: String) = found(ask("search", JSONObject().put("query", query).put("params", VIDEOS_ONLY)))

    /** The results after the ones that came with `more`. */
    fun searchMore(more: String) = found(ask("search", JSONObject().put("continuation", more)))

    /** New videos on a topic. */
    fun topic(name: String) = found(ask("search", JSONObject().put("query", name).put("params", NEW_VIDEOS)))

    /** The home page: videos related to the ones you watched last, or a little of several topics before you watched any.
     *  YouTube makes no home page for someone signed out. */
    fun feed(watched: List<String>): Found {
        val asks: List<() -> List<Clip>> = if (watched.isEmpty()) TOPICS.take(5).map { { topic(it).clips } } else watched.take(5).map { { page(it).related } }
        val lists = asks.map { ask -> FutureTask { runCatching(ask) }.also { thread(block = it::run) } }.map { it.get() }
        if (lists.all { it.isFailure }) lists.first().getOrThrow()
        return Found(inTurn(lists.mapNotNull { it.getOrNull() }).filter { it.id !in watched })
    }

    fun page(id: String) = parsePage(ask("next", JSONObject().put("videoId", id)), id) ?: throw java.io.IOException("This video isn't available")
}

/** The first of each list, then the second of each, and so on; every video once. */
fun inTurn(lists: List<List<Clip>>): List<Clip> = List(lists.maxOfOrNull { it.size } ?: 0) { i -> lists.mapNotNull { it.getOrNull(i) } }.flatten().distinctBy { it.id }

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

private fun isId(id: String) = id.length == 11 && id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }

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
    (items(sources).maxByOrNull { (it["width"] as? Number)?.toInt() ?: 0 }["url"] as? String)?.takeIf { it.startsWith("https://") }

private fun channelId(v: Any?) = under(v, "browseId").firstNotNullOfOrNull { (it as? String)?.takeIf { id -> id.startsWith("UC") } }.orEmpty()

fun found(answer: JSONObject) = Found(
    under(answer, "videoRenderer").mapNotNull(::fromSearch).distinctBy { it.id },
    under(answer, "continuationItemRenderer").firstNotNullOfOrNull { it["continuationEndpoint"]["continuationCommand"]["token"] as? String },
)

/** A search result. Live streams and premieres have no length, and are left out: they can't be played yet. */
private fun fromSearch(v: Any?): Clip? = Clip(
    id = (v["videoId"] as? String)?.takeIf(::isId) ?: return null,
    title = words(v["title"]),
    channel = words(v["ownerText"]),
    channelId = channelId(v["ownerText"]),
    avatar = largest(v["channelThumbnailSupportedRenderers"]["channelThumbnailWithLinkRenderer"]["thumbnail"]["thumbnails"]),
    views = words(v["shortViewCountText"]),
    age = words(v["publishedTimeText"]),
    length = seconds(words(v["lengthText"])) ?: return null,
)

/** A related video, or one in any of YouTube's newer lists. */
fun fromLockup(v: Any?): Clip? {
    if (v["contentType"] != "LOCKUP_CONTENT_TYPE_VIDEO") return null
    val id = (v["contentId"] as? String)?.takeIf(::isId) ?: return null
    val length = under(v["contentImage"], "thumbnailBadgeViewModel").firstNotNullOfOrNull { (it["text"] as? String)?.let(::seconds) } ?: return null
    val meta = v["metadata"]["lockupMetadataViewModel"]
    var (channel, views, age) = listOf("", "", "")
    for (part in under(meta["metadata"], "metadataParts").flatMap(::items)) {
        val text = words(part["text"])
        val label = part["accessibilityLabel"] as? String ?: text
        when {
            label.endsWith(" ago") -> age = label
            " view" in label || " view" in text -> views = if (" view" in text) text else "$text views"
            channel.isEmpty() -> channel = text
        }
    }
    return Clip(id, words(meta["title"]), channel, channelId(meta), largest(under(meta["image"], "sources").firstOrNull()), views, age, length)
}

fun parsePage(answer: JSONObject, id: String): VideoPage? {
    val main = under(answer, "videoPrimaryInfoRenderer").firstOrNull() ?: return null
    val side = under(answer, "videoSecondaryInfoRenderer").firstOrNull() ?: return null
    val owner = side["owner"]["videoOwnerRenderer"]
    val likes = under(main, "likeButtonViewModel").flatMap { under(it, "title") }.firstNotNullOfOrNull { it as? String }.orEmpty()
    val (description, links) = described(side["attributedDescription"], id)
    return VideoPage(
        title = words(main["title"]),
        views = words(main["viewCount"]["videoViewCountRenderer"]["viewCount"]),
        date = words(main["dateText"]),
        // "Like" stands there when the count is hidden
        likes = likes.takeIf { it.isNotEmpty() && it[0] in '0'..'9' }.orEmpty(),
        channel = words(owner["title"]),
        channelId = channelId(owner),
        avatar = largest(owner["thumbnail"]["thumbnails"]),
        subscribers = words(owner["subscriberCountText"]),
        description = description,
        links = links,
        related = under((answer as Any?)["contents"]["twoColumnWatchNextResults"]["secondaryResults"], "lockupViewModel").mapNotNull(::fromLockup).filter { it.id != id }.distinctBy { it.id },
    )
}

/** The description and its links, which YouTube places the way Kotlin counts characters. */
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
