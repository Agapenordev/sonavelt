// Where music comes from: YouTube (NewPipeExtractor, in place of yt-dlp), internet radio
// (radio-browser.info), the phone's music (MediaStore) and lyrics (lrclib.net). Port of sources.rs.
// Everything here blocks: call it from Dispatchers.IO.
package app.sonavelt

import android.content.Context
import android.provider.MediaStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject
import org.schabi.newpipe.extractor.NewPipe
import org.schabi.newpipe.extractor.ServiceList
import org.schabi.newpipe.extractor.downloader.Downloader
import org.schabi.newpipe.extractor.downloader.Request
import org.schabi.newpipe.extractor.downloader.Response
import org.schabi.newpipe.extractor.exceptions.ReCaptchaException
import org.schabi.newpipe.extractor.exceptions.SignInConfirmNotBotException
import org.schabi.newpipe.extractor.playlist.PlaylistInfo
import org.schabi.newpipe.extractor.search.SearchInfo
import org.schabi.newpipe.extractor.services.youtube.YoutubeParsingHelper
import org.schabi.newpipe.extractor.services.youtube.linkHandler.YoutubeSearchQueryHandlerFactory
import org.schabi.newpipe.extractor.services.youtube.linkHandler.YoutubeStreamLinkHandlerFactory
import org.schabi.newpipe.extractor.stream.AudioTrackType
import org.schabi.newpipe.extractor.stream.DeliveryMethod
import org.schabi.newpipe.extractor.stream.StreamType
import org.schabi.newpipe.extractor.stream.StreamInfo
import org.schabi.newpipe.extractor.stream.StreamInfoItem
import java.io.File
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ExecutionException
import java.util.concurrent.FutureTask

const val UA = "sonavelt/0.1 (https://github.com/Agapenordev/sonavelt)"
/** For stations: some servers send a browser their web page in place of the sound. */
const val RADIO_UA = "sonavelt/0.1"
const val BROWSER_UA = "Mozilla/5.0 (Linux; Android 14) sonavelt/0.1"

fun open(url: String, timeoutMs: Int = 15_000, headers: Map<String, String> = emptyMap()): HttpURLConnection =
    (URL(url).openConnection() as HttpURLConnection).apply {
        connectTimeout = timeoutMs
        readTimeout = timeoutMs
        setRequestProperty("User-Agent", BROWSER_UA)
        headers.forEach { (k, v) -> setRequestProperty(k, v) }
    }

/** Up to 8 MB of a URL's body, or null on any error status. */
fun fetchBytes(url: String, timeoutMs: Int = 10_000): ByteArray? = runCatching {
    val c = open(url, timeoutMs)
    try {
        if (c.responseCode >= 400) null
        // a dropped connection ends the stream early without an error: a cut-off image decodes half black
        else c.inputStream.use { it.readCapped(8 shl 20) }.takeIf { c.contentLength < 0 || it.size >= minOf(c.contentLength, 8 shl 20) }
    } finally { c.disconnect() }
}.getOrNull()

private fun InputStream.readCapped(max: Int): ByteArray {
    val out = java.io.ByteArrayOutputStream()
    val buf = ByteArray(16 * 1024)
    while (out.size() < max) { val n = read(buf); if (n < 0) break; out.write(buf, 0, n) }
    return out.toByteArray()
}

private fun getText(url: String, ua: String = UA): String {
    val c = open(url, headers = mapOf("User-Agent" to ua))
    try {
        if (c.responseCode >= 400) throw java.io.IOException("HTTP ${c.responseCode}")
        return c.inputStream.bufferedReader().readText()
    } finally { c.disconnect() }
}

fun query(base: String, vararg params: Pair<String, String>) =
    base + "?" + params.joinToString("&") { (k, v) -> "$k=${URLEncoder.encode(v, "UTF-8")}" }

// ---------- your files ----------

/** Every song on the phone, as MediaStore lists it. Untagged files: "Artist - Title" names, like on desktop. */
fun scanMusic(ctx: Context): List<Track> {
    val out = mutableListOf<Track>()
    val cols = arrayOf(MediaStore.Audio.Media._ID, MediaStore.Audio.Media.TITLE, MediaStore.Audio.Media.ARTIST, MediaStore.Audio.Media.DURATION)
    runCatching {
        ctx.contentResolver.query(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, cols, "${MediaStore.Audio.Media.IS_MUSIC} != 0", null, null)?.use { c ->
            while (c.moveToNext()) {
                var title = c.getString(1) ?: continue
                var artist = c.getString(2)?.takeIf { it.isNotBlank() && it != "<unknown>" } ?: ""
                if (artist.isEmpty() && " - " in title) {
                    artist = title.substringBefore(" - ").trim()
                    title = title.substringAfter(" - ").trim()
                }
                val uri = "${MediaStore.Audio.Media.EXTERNAL_CONTENT_URI}/${c.getLong(0)}"
                out += Track(title, artist.ifEmpty { "Unknown artist" }, "l:$uri", c.getLong(3).takeIf { it > 0 }?.div(1000.0))
            }
        }
    }
    return out
}

fun inNameOrder(songs: List<Track>) = songs.sortedWith(compareBy({ it.artist.lowercase() }, { it.title.lowercase() }))

// ---------- YouTube ----------

object YouTube {
    private val yt get() = ServiceList.YouTube

    fun init() = NewPipe.init(Dl)

    private fun StreamInfoItem.toTrack(): Track? {
        val id = runCatching { YoutubeStreamLinkHandlerFactory.getInstance().getId(url) }.getOrNull() ?: return null
        return Track(plainText(name), plainText(uploaderName ?: "YouTube"), "y:$id", duration.takeIf { it > 0 }?.toDouble())
    }

    /** Search YouTube, or list a pasted video or playlist link. */
    fun search(q: String, n: Int): List<Track> {
        if (q.startsWith("http")) {
            if ("list=" in q) return playlist(q).second
            val info = StreamInfo.getInfo(yt, q)
            return listOf(Track(plainText(info.name), plainText(info.uploaderName ?: "YouTube"), "y:${info.id}", info.duration.takeIf { it > 0 }?.toDouble()))
        }
        val handler = yt.searchQHFactory.fromQuery(q, listOf(YoutubeSearchQueryHandlerFactory.VIDEOS), "")
        val info = SearchInfo.getInfo(yt, handler)
        val out = info.relatedItems.filterIsInstance<StreamInfoItem>().mapNotNull { it.toTrack() }.toMutableList()
        var page = info.nextPage
        while (out.size < n && page != null) {
            val more = SearchInfo.getMoreItems(yt, handler, page)
            out += more.items.filterIsInstance<StreamInfoItem>().mapNotNull { it.toTrack() }
            page = more.nextPage.takeIf { more.hasNextPage() }
        }
        return out.take(n)
    }

    /** A playlist's title and songs (up to 500), for saving it under the same name. */
    fun playlist(url: String): Pair<String?, List<Track>> {
        val info = PlaylistInfo.getInfo(yt, url)
        val out = info.relatedItems.mapNotNull { it.toTrack() }.toMutableList()
        var page = info.nextPage.takeIf { info.hasNextPage() }
        while (out.size < 500 && page != null) {
            val more = PlaylistInfo.getMoreItems(yt, url, page)
            out += more.items.mapNotNull { it.toTrack() }
            page = more.nextPage.takeIf { more.hasNextPage() }
        }
        return info.name?.takeIf { it.isNotBlank() }?.let(::plainText) to out
    }

    /** The first `n` songs YouTube Music finds: its own copies of the recordings, not music videos. */
    fun songSearch(q: String, n: Int): List<Track> {
        val handler = yt.searchQHFactory.fromQuery(q, listOf(YoutubeSearchQueryHandlerFactory.MUSIC_SONGS), "")
        return SearchInfo.getInfo(yt, handler).relatedItems.filterIsInstance<StreamInfoItem>().mapNotNull { it.toTrack() }.take(n)
    }

    /** YouTube Music's radio for a video: closer to the seed than the plain Mix, which drifts into hits. */
    fun mix(id: String, n: Int): List<Track> = listOf("RDAMVM$id", "RD$id").firstNotNullOfOrNull { list ->
        runCatching { PlaylistInfo.getInfo(yt, "https://www.youtube.com/watch?v=$id&list=$list").relatedItems.mapNotNull { it.toTrack() } }
            .getOrNull()?.takeIf { it.isNotEmpty() }
    }.orEmpty().take(n)

    /** Direct audio addresses, by video id, with when they were looked up: they expire after a few hours. */
    private val resolved = ConcurrentHashMap<String, Pair<String, Long>>()
    private const val FRESH_MS = 3 * 3600_000L

    fun fresh(id: String) = resolved[id]?.let { System.currentTimeMillis() - it.second < FRESH_MS } == true
    fun forget(id: String) { resolved.remove(id) }

    /** When YouTube last refused an address the quick way had only just given. It then refuses that way's for every song,
     *  while the extractor's play. */
    @Volatile private var quickRefusedAt = 0L
    private val quickWorks get() = System.currentTimeMillis() - quickRefusedAt > 3600_000

    /** YouTube answered 403 at this song's address. An old one ran out, or was for the network the phone has left since. */
    fun refused(id: String) {
        val at = resolved.remove(id)?.second ?: return
        if (System.currentTimeMillis() - at < 60_000) refusedQuickWay()
    }

    fun refusedQuickWay() { quickRefusedAt = System.currentTimeMillis() }

    /** Lookups under way: a tap and the warm-up before it share one. */
    private val running = ConcurrentHashMap<String, FutureTask<String>>()

    /** The best audio-only stream as one plain HTTPS file: starts faster than DASH or HLS. */
    fun audioUrl(id: String): String {
        resolved[id]?.takeIf { System.currentTimeMillis() - it.second < FRESH_MS }?.let { return it.first }
        val mine = FutureTask { (runCatching { quickUrl(id) }.getOrNull() ?: fullUrl(id)).also { resolved[id] = it to System.currentTimeMillis() } }
        val task = running.putIfAbsent(id, mine) ?: mine.also { it.run(); running.remove(id) }
        return try { task.get() } catch (e: ExecutionException) { throw e.cause ?: e }
    }

    /** One visitor id for all lookups: with a new one for each song, YouTube soon asks to confirm you're not a bot. */
    @Volatile private var visitor: String? = null

    fun innertube(call: String, client: JSONObject, body: JSONObject = JSONObject(), site: String = "www"): JSONObject {
        body.put("context", JSONObject().put("client", client))
        val c = open("https://$site.youtube.com/youtubei/v1/$call?prettyPrint=false", 8_000, mapOf("Content-Type" to "application/json", "User-Agent" to VISION_UA))
        c.doOutput = true
        c.outputStream.use { it.write(body.toString().toByteArray()) }
        // read to the end and left open, so the next song's lookup skips the handshake
        return JSONObject(c.inputStream.use { it.bufferedReader().readText() })
    }

    /** Asked for at launch too, so the first song finds the id and an open connection. */
    @Synchronized fun visitorId(): String = visitor ?: innertube("visitor_id", JSONObject().put("clientName", "WEB").put("clientVersion", "2.20260101.00.00"))
        .getJSONObject("responseContext").getString("visitorData").let { java.net.URLDecoder.decode(it.replace("+", "%2B"), "UTF-8") }.also { visitor = it }

    /** The address from YouTube's visionOS player, as on the desktop: one request, where the extractor makes four. Null
     *  when it has none to give (a video for some countries only, or a new refusal): the extractor may know a way. */
    private fun quickUrl(id: String): String? = if (quickWorks) visionOs(id, ::bestAudio) else null

    /** Where a video's pictures are, best first, and its sound, and what it has subtitles in. A live stream has one list of all its parts instead. */
    class Addresses(val pictures: List<Picture>, val sound: String, val captions: List<Caption> = emptyList(), val live: String? = null,
                    val audioTracks: List<VideoAudioTrack> = emptyList())

    fun video(id: String): Addresses {
        if (quickWorks) runCatching {
            visionOs(id) { a ->
                liveList(a)?.let { Addresses(emptyList(), "", live = it) } ?: videoSound(a)?.let { sound ->
                    bestVideo(a, QUALITY_MOST).takeIf { it.isNotEmpty() }?.let { pictures ->
                        Addresses(pictures, sound, parseCaptions(a), audioTracks = videoAudioTracks(a, sound))
                    }
                }
            }
        }.getOrNull()?.let { return it }
        val info = StreamInfo.getInfo(yt, "https://www.youtube.com/watch?v=$id")
        if (info.streamType == StreamType.LIVE_STREAM && !info.hlsUrl.isNullOrEmpty()) return Addresses(emptyList(), "", live = info.hlsUrl)
        val pictures = info.videoOnlyStreams.filter { it.deliveryMethod == DeliveryMethod.PROGRESSIVE_HTTP && it.isUrl && it.height <= QUALITY_MOST }.sortedByDescending { it.height }.map { Picture(it.content, it.height) }
        if (pictures.isEmpty()) throw java.io.IOException("No picture for this video")
        // each language comes once for every format there is; without one named, YouTube sends the kind read here
        val captions = info.subtitles.filter { it.isUrl }.distinctBy { it.languageTag to it.isAutoGenerated }
            .map { Caption(it.languageTag, it.displayLanguageName + if (it.isAutoGenerated) " (auto-generated)" else "", it.isAutoGenerated, it.content.replace(Regex("&fmt=[^&]*"), "")) }
        val sound = extractorVideoSound(info.audioStreams) ?: throw java.io.IOException("No audio stream for this video")
        return Addresses(pictures, sound, captions, audioTracks = extractorAudioTracks(info.audioStreams, sound))
    }

    /** When YouTube last asked to confirm you're not a bot, which it does after many questions in a short time. */
    @Volatile private var refusedAt = 0L
    /** Just refused: nothing is looked up ahead for a while, so what you pick has the better chance. */
    val refusedLately get() = refusedAt > 0 && System.currentTimeMillis() - refusedAt < 5 * 60_000

    private fun <T> visionOs(id: String, pick: (JSONObject) -> T?): T? {
        repeat(2) { n ->
            val client = JSONObject().put("clientName", "VISIONOS").put("clientVersion", "1.02").put("deviceMake", "Apple").put("deviceModel", "RealityDevice17,1")
                .put("osName", "visionOS").put("osVersion", "26.5.23O471").put("hl", "en").put("visitorData", visitorId())
            val answer = innertube("player", client, JSONObject().put("videoId", id).put("contentCheckOk", true).put("racyCheckOk", true))
            pick(answer)?.let { return it }
            if (answer.optJSONObject("playabilityStatus")?.optString("status") != "LOGIN_REQUIRED") return null
            refusedAt = System.currentTimeMillis()
            if (n == 0) Thread.sleep(600)
        }
        return null
    }

    private fun fullUrl(id: String) = audioOf(StreamInfo.getInfo(yt, "https://www.youtube.com/watch?v=$id"))

    private fun audioOf(info: StreamInfo): String {
        val best = info.audioStreams.filter { it.deliveryMethod == DeliveryMethod.PROGRESSIVE_HTTP && it.isUrl }.maxByOrNull { it.averageBitrate }
            ?: throw java.io.IOException("No audio stream for this video")
        return best.content
    }

    /** Headers the stream's YouTube client expects, or the download gets refused or slowed. */
    fun headersFor(url: String): Map<String, String> = if ("c=VISIONOS" in url) {
        mapOf("User-Agent" to VISION_UA)
    } else {
        mapOf("Origin" to "https://www.youtube.com", "Referer" to "https://www.youtube.com/")
    }

    private object Dl : Downloader() {
        override fun execute(request: Request): Response {
            val c = (URL(request.url()).openConnection() as HttpURLConnection).apply {
                connectTimeout = 20_000
                readTimeout = 30_000
                requestMethod = request.httpMethod()
                setRequestProperty("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0")
                request.headers().forEach { (k, vs) -> setRequestProperty(k, null); vs.forEach { addRequestProperty(k, it) } }
            }
            try {
                request.dataToSend()?.let { data -> c.doOutput = true; c.outputStream.use { it.write(data) } }
                val code = c.responseCode
                if (code == 429) throw ReCaptchaException("reCaptcha challenge requested", request.url())
                val body = (if (code >= 400) c.errorStream else c.inputStream)?.use { it.bufferedReader().readText() }
                return Response(code, c.responseMessage, c.headerFields.filterKeys { it != null }, body, c.url.toString())
            } finally { c.disconnect() }
        }
    }
}

const val VISION_UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15"

/** Why a video didn't open, in words. */
fun whyNot(e: Throwable) = when (e) {
    is SignInConfirmNotBotException, is ReCaptchaException -> "YouTube turned this away for the moment"
    is java.net.UnknownHostException, is java.net.ConnectException -> "No internet connection"
    else -> "Couldn't load the video"
}

/** The best audio in a player answer: not a dubbed track, nor the copy with its loudness flattened. */
fun bestAudio(player: JSONObject): String? {
    val all = player.optJSONObject("streamingData")?.optJSONArray("adaptiveFormats") ?: return null
    return (0 until all.length()).map { all.getJSONObject(it) }
        .filter { it.optString("mimeType").startsWith("audio/") && it.has("url") && !it.optBoolean("isDrc") && it.optJSONObject("audioTrack")?.optBoolean("audioIsDefault") != false }
        .maxByOrNull { it.optInt("averageBitrate", it.optInt("bitrate")) }?.getString("url")
}

/** One selectable soundtrack, using the provider's track ID (not its language or encoding). */
data class VideoAudioTrack(val id: String, val label: String, val url: String, val isOriginal: Boolean = false)

private fun videoAudioFormats(player: JSONObject): List<JSONObject> {
    val all = player.optJSONObject("streamingData")?.optJSONArray("adaptiveFormats") ?: return emptyList()
    return (0 until all.length()).mapNotNull(all::optJSONObject).filter { f ->
        val url = f.opt("url") as? String
        f.optString("mimeType").startsWith("audio/") && !f.optBoolean("isDrc") &&
            (url?.startsWith("https://") == true || url?.startsWith("http://") == true)
    }
}

private fun audioBitrate(format: JSONObject) = format.optInt("averageBitrate", format.optInt("bitrate"))

/** Prefer the original track, then its best encoding, not the highest bitrate in another language. */
internal fun videoSound(player: JSONObject): String? {
    val formats = videoAudioFormats(player)
    val groups = audioTrackGroups(formats)
    val originals = groups.map { (id, renditions) -> quickAudioTrack(id, renditions) }.filter { it.isOriginal }
    val typed = originals.filter { track -> groups.getValue(track.id).any { trackType(it) == AudioTrackType.ORIGINAL } }
    val confident = typed.ifEmpty { originals }
    val original = confident.firstOrNull { track -> groups.getValue(track.id).any(::serviceDefault) } ?: confident.firstOrNull()
    if (original != null) return original.url

    // With no track ID we cannot tell which encodings share a soundtrack, even when the role is known.
    val anonymous = formats.filter { trackId(it) == null && trackType(it) == AudioTrackType.ORIGINAL && anonymousAudioTrack(it).isOriginal }
    val verified = anonymous.firstOrNull(::serviceDefault) ?: anonymous.firstOrNull()
    if (verified != null) return verified.getString("url")

    // If the original cannot be identified, don't let a known dub win over an unclassified track.
    val alternates = groups.filterValues(::hasAlternateEvidence).keys
    return formats.maxWithOrNull(compareBy<JSONObject> { f ->
        val alternate = trackId(f)?.let { it in alternates } ?: hasAlternateEvidence(listOf(f))
        val default = serviceDefault(f)
        if (alternate) {
            if (default) 0 else -1
        } else {
            if (default || f.optJSONObject("audioTrack") == null) 2 else 1
        }
    }.thenBy(::audioBitrate))?.getString("url")
}

private val originalSuffix = Regex("""(?:\s*\(\s*original\s*\)|\s+original|^original)$""", RegexOption.IGNORE_CASE)
private val alternateLabel = Regex("""\b(dubbed|descriptive|description|secondary)\b""", RegexOption.IGNORE_CASE)

/** Role words come from track metadata, not from the language or the response's default. */
internal fun labeledAudioTrack(id: String, name: String?, url: String, type: AudioTrackType?, autoDubbed: Boolean = false,
                            allowLabelOriginal: Boolean = true): VideoAudioTrack {
    var label = name.orEmpty().trim()
    val role = if (autoDubbed) AudioTrackType.DUBBED else type
    val original = role == AudioTrackType.ORIGINAL ||
        (role == null && allowLabelOriginal && originalSuffix.containsMatchIn(label) && !alternateLabel.containsMatchIn(label))
    if (!original) label = originalSuffix.replace(label, "").trimEnd()
    label = label.ifBlank { "Unknown audio" }
    val suffix = when (role) {
        AudioTrackType.ORIGINAL -> "original".takeUnless { originalSuffix.containsMatchIn(label) }
        AudioTrackType.DUBBED -> (if (autoDubbed) "auto-dubbed" else "dubbed").takeUnless { Regex("""\bdubbed\b""", RegexOption.IGNORE_CASE).containsMatchIn(label) }
        AudioTrackType.DESCRIPTIVE -> "audio description".takeUnless { Regex("""\b(descriptive|description)\b""", RegexOption.IGNORE_CASE).containsMatchIn(label) }
        AudioTrackType.SECONDARY -> "secondary".takeUnless { Regex("""\bsecondary\b""", RegexOption.IGNORE_CASE).containsMatchIn(label) }
        else -> null
    }
    return VideoAudioTrack(id, if (suffix == null) label else "$label ($suffix)", url, original)
}

internal fun knownAlternateAudioTrack(names: List<String>, types: List<AudioTrackType>, autoDubbed: Boolean): Boolean =
    autoDubbed || types.any { it != AudioTrackType.ORIGINAL } || names.any(alternateLabel::containsMatchIn)

/** A role belongs to a track, so consider all of its available encodings before calling it original. */
internal fun groupedAudioTrack(id: String, name: String?, url: String, names: List<String>, types: List<AudioTrackType>, autoDubbed: Boolean): VideoAudioTrack {
    val roles = types.distinct()
    val alternate = names.any(alternateLabel::containsMatchIn)
    val allowLabel = roles.size <= 1 && !alternate
    val role = roles.singleOrNull()?.takeUnless { it == AudioTrackType.ORIGINAL && alternate }
    val originalName = if (id.isNotBlank() && role == null && allowLabel && !autoDubbed) names.firstOrNull(originalSuffix::containsMatchIn) else null
    return labeledAudioTrack(id, originalName ?: name, url, role, autoDubbed, allowLabelOriginal = originalName != null)
}

private fun trackId(format: JSONObject) = (format.optJSONObject("audioTrack")?.opt("id") as? String)?.takeIf { it.isNotBlank() }

private fun trackName(format: JSONObject) = (format.optJSONObject("audioTrack")?.opt("displayName") as? String)?.trim()?.takeIf { it.isNotBlank() }

private fun trackType(format: JSONObject): AudioTrackType? = try {
    YoutubeParsingHelper.extractAudioTrackType(format.opt("xtags") as? String)
} catch (_: IllegalArgumentException) {
    null // A malformed role tag doesn't make the stream unplayable.
}

private fun serviceDefault(format: JSONObject) = format.optJSONObject("audioTrack")?.optBoolean("audioIsDefault") == true

private fun autoDubbed(format: JSONObject) = format.optJSONObject("audioTrack")?.optBoolean("isAutoDubbed") == true

private fun audioTrackGroups(formats: List<JSONObject>) = formats.filter { trackId(it) != null }.groupBy { trackId(it)!! }

private fun hasAlternateEvidence(renditions: List<JSONObject>) =
    knownAlternateAudioTrack(renditions.mapNotNull(::trackName), renditions.mapNotNull(::trackType), renditions.any(::autoDubbed))

private fun quickAudioTrack(id: String, renditions: List<JSONObject>, selectedUrl: String? = null): VideoAudioTrack {
    // Keep the exact URL already playing; other tracks offer their highest-bitrate encoding.
    val chosen = renditions.firstOrNull { it.getString("url") == selectedUrl } ?: renditions.maxByOrNull(::audioBitrate)!!
    val name = trackName(chosen) ?: renditions.firstNotNullOfOrNull(::trackName)
    return groupedAudioTrack(id, name, chosen.getString("url"), renditions.mapNotNull(::trackName),
        renditions.mapNotNull(::trackType), renditions.any(::autoDubbed))
}

private fun anonymousAudioTrack(format: JSONObject): VideoAudioTrack {
    val name = trackName(format)
    return groupedAudioTrack("", name, format.getString("url"), listOfNotNull(name),
        listOfNotNull(trackType(format)), autoDubbed(format))
}

fun videoAudioTracks(player: JSONObject, selectedUrl: String): List<VideoAudioTrack> {
    val formats = videoAudioFormats(player)
    val groups = audioTrackGroups(formats)
    if (groups.isEmpty()) return emptyList()
    val tracks = groups.map { (id, renditions) -> quickAudioTrack(id, renditions, selectedUrl) }
    // Other unidentifiable encodings aren't necessarily other soundtracks. Only expose the current one.
    val anonymous = formats.firstOrNull { it.getString("url") == selectedUrl && trackId(it) == null }
    return distinctAudioTrackLabels(if (anonymous != null && tracks.none { it.url == selectedUrl }) {
        listOf(anonymousAudioTrack(anonymous)) + tracks
    } else tracks)
}

/** The list of a broadcast that's on now. */
fun liveList(player: JSONObject): String? =
    if (player.optJSONObject("videoDetails")?.optBoolean("isLive") == true) player.optJSONObject("streamingData")?.optString("hlsManifestUrl")?.takeIf { it.startsWith("https://") } else null

/** One picture of a video, as tall as "720p" says. */
data class Picture(val url: String, val height: Int)

/** The most a phone's screen shows. */
const val QUALITY_MOST = 1440

/** The one to show for the quality you chose (0: up to 720p, kind to your data): the best that's no more, else the least there is. */
fun pictureFor(all: List<Picture>, quality: Int): Picture? = all.firstOrNull { it.height <= if (quality == 0) 720 else quality } ?: all.lastOrNull()

/** What a video has subtitles in. */
fun parseCaptions(player: JSONObject): List<Caption> {
    val all = player.optJSONObject("captions")?.optJSONObject("playerCaptionsTracklistRenderer")?.optJSONArray("captionTracks") ?: return emptyList()
    return (0 until all.length()).mapNotNull(all::optJSONObject).mapNotNull { t ->
        val name = t.optJSONObject("name")?.let { n -> n.optString("simpleText").ifEmpty { n.optJSONArray("runs")?.optJSONObject(0)?.optString("text").orEmpty() } }.orEmpty()
        val url = t.optString("baseUrl").takeIf { it.startsWith("https://www.youtube.com/") }
        if (url == null || !t.has("languageCode")) null else Caption(t.getString("languageCode"), name, t.optString("kind") == "asr", url)
    }
}

/** The pictures in a player answer that fit `height`, best first: the largest, VP9 (smaller) before H.264. HDR is left out. */
fun bestVideo(player: JSONObject, height: Int): List<Picture> {
    val all = player.optJSONObject("streamingData")?.optJSONArray("adaptiveFormats") ?: return emptyList()
    fun side(f: JSONObject) = minOf(f.optInt("width"), f.optInt("height")) // upright videos count by their width
    fun vp9(f: JSONObject) = f.optString("mimeType").let { "\"vp9\"" in it || "\"vp09.00" in it }
    val formats = (0 until all.length()).map { all.getJSONObject(it) }
        .filter { it.optString("mimeType").startsWith("video/") && it.has("url") && side(it) > 0 && (vp9(it) || "\"avc1" in it.optString("mimeType")) }
    val fit = formats.filter { side(it) <= height }.ifEmpty { listOfNotNull(formats.minByOrNull(::side)) }
    return fit.sortedWith(compareByDescending<JSONObject> { side(it) }.thenByDescending { vp9(it) }).map { Picture(it.getString("url"), side(it)) }
}

// ---------- radio ----------

/** Hand-picked stations that are reliably great. */
fun curatedRadios(): List<Track> = listOf(
    listOf("Groove Salad", "SomaFM · ambient downtempo", "https://ice1.somafm.com/groovesalad-128-mp3", "https://somafm.com/img3/groovesalad-400.jpg"),
    listOf("Drone Zone", "SomaFM · atmospheric", "https://ice1.somafm.com/dronezone-128-mp3", "https://somafm.com/img3/dronezone-400.jpg"),
    listOf("Secret Agent", "SomaFM · spy lounge", "https://ice1.somafm.com/secretagent-128-mp3", "https://somafm.com/img3/secretagent-400.jpg"),
    listOf("DEF CON Radio", "SomaFM · hacker beats", "https://ice1.somafm.com/defcon-128-mp3", "https://somafm.com/img3/defcon-400.jpg"),
    listOf("Lush", "SomaFM · sensual vocals", "https://ice1.somafm.com/lush-128-mp3", "https://somafm.com/img3/lush-400.jpg"),
    listOf("Radio Paradise", "eclectic rock & more", "https://stream.radioparadise.com/mp3-192", "https://radioparadise.com/apple-touch-icon.png"),
    listOf("FIP", "Radio France · jazz/world/everything", "https://icecast.radiofrance.fr/fip-midfi.mp3", "https://www.fip.fr/dist/favicons/logo-120.png"),
    listOf("FIP Groove", "Radio France · funk & soul", "https://icecast.radiofrance.fr/fipgroove-midfi.mp3", "https://www.radiofrance.fr/dist/favicons/logo-120.png"),
    listOf("KEXP 90.3", "Seattle · indie", "https://kexp-mp3-128.streamguys1.com/kexp128.mp3", "https://www.kexp.org/apple-touch-icon.png"),
    listOf("NTS 1", "London · underground", "https://stream-relay-geo.ntslive.net/stream", "https://www.nts.live/apple-touch-icon.png"),
    listOf("Nightride FM", "synthwave", "https://stream.nightride.fm/nightride.mp3", "https://nightride.fm/thumbnail.png"),
    listOf("Chillsynth", "chill synthwave", "https://stream.nightride.fm/chillsynth.mp3", "https://nightride.fm/thumbnail.png"),
    listOf("Jazz24", "straight-ahead jazz", "https://live.wostreaming.net/direct/ppm-jazz24mp3-ibc1", "https://www.jazz24.org/apple-touch-icon.png"),
    listOf("Indie Pop Rocks", "SomaFM · indie pop", "https://ice1.somafm.com/indiepop-128-mp3", "https://somafm.com/img3/indiepop-400.jpg"),
    listOf("Boot Liquor", "SomaFM · americana", "https://ice1.somafm.com/bootliquor-128-mp3", "https://somafm.com/img3/bootliquor-400.jpg"),
    listOf("Space Station Soma", "SomaFM · space electronica", "https://ice1.somafm.com/spacestation-128-mp3", "https://somafm.com/img3/spacestation-400.jpg"),
    listOf("Seven Inch Soul", "SomaFM · vintage soul", "https://ice1.somafm.com/7soul-128-mp3", "https://somafm.com/img3/7soul-400.jpg"),
    listOf("Sonic Universe", "SomaFM · jazz from far out", "https://ice1.somafm.com/sonicuniverse-128-mp3", "https://somafm.com/img3/sonicuniverse-400.jpg"),
    listOf("Beat Blender", "SomaFM · deep house", "https://ice1.somafm.com/beatblender-128-mp3", "https://somafm.com/img3/beatblender-400.jpg"),
    listOf("Fluid", "SomaFM · instrumental hip-hop", "https://ice1.somafm.com/fluid-128-mp3", "https://somafm.com/img3/fluid-400.jpg"),
    listOf("Suburbs of Goa", "SomaFM · desi beats", "https://ice1.somafm.com/suburbsofgoa-128-mp3", "https://somafm.com/img3/suburbsofgoa-400.jpg"),
    listOf("Folk Forward", "SomaFM · indie folk", "https://ice1.somafm.com/folkfwd-128-mp3", "https://somafm.com/img3/folkfwd-400.jpg"),
    listOf("Radio Meuh", "France · grooves from everywhere", "https://radiomeuh.ice.infomaniak.ch/radiomeuh-128.mp3", "https://www.radiomeuh.com/android-icon-192x192.png"),
    listOf("WFMU", "New Jersey · freeform", "https://stream0.wfmu.org/freeform-128k", "https://www.wfmu.org/apple-touch-icon.png"),
    listOf(
        "BBC Radio 1", "UK · pop & dance",
        "https://as-hls-ww-live.akamaized.net/pool_01505109/live/ww/bbc_radio_one/bbc_radio_one.isml/bbc_radio_one-audio%3d96000.norewind.m3u8",
        "https://cdn-radiotime-logos.tunein.com/s24939q.png",
    ),
).map { (name, desc, url, art) -> Track(name, desc, "r:$url", art = art) }

private const val RADIO_API = "https://de1.api.radio-browser.info/json/stations"

/** Where a station list (Most loved, a genre) is kept between visits; name searches aren't kept. */
private fun radioListFile(cache: File, q: String, byTag: Boolean): File? = when {
    q.isEmpty() -> "most-loved"
    byTag -> "tag-" + q.replace(Regex("[^\\p{L}\\p{N}]"), "-")
    else -> null
}?.let { File(cache, "radio/$it.json") }

/** Saved station lists are a day old or missing: time to fetch them all again in the background. */
fun radioListsStale(cache: File) = radioListFile(cache, "", false)!!.let { !it.exists() || System.currentTimeMillis() - it.lastModified() > 24 * 3600_000L }

/** The station list from the last visit, to show at once while a fresh one loads. */
fun radioCached(cache: File, q: String, byTag: Boolean): List<Track>? =
    radioListFile(cache, q, byTag)?.takeIf { it.exists() }?.let { f -> runCatching { Library.json.decodeFromString<List<Track>>(f.readText()) }.getOrNull() }

/** Search radio-browser.info by tag (genre) or name; empty query = most voted worldwide. */
fun radioSearch(cache: File, q: String, byTag: Boolean): List<Track> {
    val url = if (q.isEmpty()) query("$RADIO_API/topvote/80", "hidebroken" to "true")
    else query("$RADIO_API/search", (if (byTag) "tag" else "name") to q, "order" to "votes", "reverse" to "true", "hidebroken" to "true", "limit" to "80")
    val list = JSONArray(getText(url))
    // a name search is a station you asked for; lists and genres should hold music only
    val stations = (0 until list.length()).map { list.getJSONObject(it) }.filter { q.isNotEmpty() && !byTag || musicStation(it) }.mapNotNull(::station)
    // radio-browser still lists some streams that have moved or died; check them all at once
    val alive = runBlocking(Dispatchers.IO) { stations.map { async { streamAlive(it.ref) != false } }.awaitAll() }
    // radio-browser often lists one station several times: each once, with the most votes
    val seen = HashSet<String>()
    val live = stations.filterIndexed { i, t -> alive[i] && seen.add(sameName(t.title)) }
    radioListFile(cache, q, byTag)?.let { f -> f.parentFile?.mkdirs(); runCatching { f.writeText(Library.json.encodeToString(live)) } }
    return live
}

/** A station name with only its letters and digits, lowercased: "Radio 1 (UK)" and "RADIO 1 UK" match. */
fun sameName(name: String) = name.filter { it.isLetterOrDigit() }.lowercase()

/** Tags of talk, news, sport and religious stations. */
private val TALK = setOf(
    "news", "talk", "politics", "political", "information", "info", "sport", "sports", "culture",
    "religion", "religious", "quran", "coran", "islamic", "sermon", "comedy", "новости", "اسلامي", "دين",
)

/** A station that plays music: tagged (untagged ones are often talk), and with no talk or news tag. */
fun musicStation(s: JSONObject): Boolean {
    val tags = s.optString("tags").lowercase()
    return tags.isNotBlank() && tags.split(Regex("[^\\p{L}\\p{N}]")).none { it in TALK }
}

fun station(s: JSONObject): Track? {
    val url = s.optString("url_resolved").takeIf(::isWeb) ?: return null
    val name = s.optString("name").trim().takeIf { it.isNotEmpty() } ?: return null
    val tags = s.optString("tags").split(',').filter { it.isNotEmpty() }.take(3)
    val country = s.optString("countrycode")
    // logo candidates, best first: the listed logo, then the station's website to find one on
    val art = listOf(s.optString("favicon"), s.optString("homepage")).filter(::isWeb)
    return Track(name, listOf(country, tags.joinToString(", ")).filter { it.isNotEmpty() }.joinToString(" · "), "r:$url", art = art.takeIf { it.isNotEmpty() }?.joinToString(" "))
}

/** Does this stream answer? false only when it surely won't (an HTTP error, no such host, refused). */
fun streamAlive(url: String): Boolean? = try {
    val c = open(url, 5_000, mapOf("User-Agent" to RADIO_UA))
    try { c.responseCode < 400 } finally { c.disconnect() }
} catch (e: java.net.UnknownHostException) { false } catch (e: java.net.ConnectException) { false } catch (e: Exception) { null }

/** A working stream for a station whose address stopped answering: radio-browser often lists it twice. */
fun stationMoved(name: String, dead: String): Track? = runCatching {
    val list = JSONArray(getText(query("$RADIO_API/search", "name" to name, "name_exact" to "true", "hidebroken" to "true", "order" to "votes", "reverse" to "true")))
    (0 until list.length()).mapNotNull { station(list.getJSONObject(it)) }.filter { it.ref != dead }.firstOrNull { streamAlive(it.ref) == true }
}.getOrNull()

/** The song a station is playing right now, from the stream's ICY metadata. Reads only a few KB. */
fun radioNow(url: String): String? = runCatching {
    val c = open(url, 10_000, mapOf("Icy-MetaData" to "1", "User-Agent" to RADIO_UA))
    try {
        val every = c.getHeaderField("icy-metaint")?.trim()?.toInt() ?: return null
        val input = java.io.DataInputStream(c.inputStream)
        input.readFully(ByteArray(every))
        val meta = ByteArray(input.readUnsignedByte() * 16).also { input.readFully(it) }
        parseIcy(String(meta))
    } finally { c.disconnect() }
}.getOrNull()

/** `StreamTitle='Artist - Song';StreamUrl='';` -> "Artist - Song" */
fun parseIcy(meta: String): String? {
    val title = meta.split("StreamTitle='").getOrNull(1)?.split("';")?.first()?.trim() ?: return null
    // some stations put their web address there instead of a song ("Tracklist: https://...")
    return cleanIcy(title)
}

fun cleanIcy(title: String): String? {
    val t = title.trim()
    val link = "://" in t || "www." in t
    return if (t.isNotEmpty() && t != "-" && !link) plainText(t) else null
}

// ---------- lyrics ----------

/** A song's words. Synced ones also keep LRCLIB's own timings (`raw`, for the album recording of `length` seconds
 *  by `artist`), so they can be fitted to the upload; `fit` is how they were. */
class Lyrics(
    val synced: Boolean,
    val lines: List<Pair<Double, String>>,
    val raw: List<Pair<Double, String>> = emptyList(),
    val length: Double = 0.0,
    val artist: String = "",
    val title: String = "",
    val fit: Fit? = null,
    /** The words of each line, where they were timed too */
    val words: List<List<Word>> = emptyList(),
    /** How many seconds of the upload one of the recording takes */
    val pace: Double = 1.0,
)

fun lyrics(t: Track): Lyrics {
    // the search drops "(Instrumental)" with the other brackets, and would find the sung version's words
    if ("instrumental" in plainText(t.title).lowercase()) throw java.io.IOException("No lyrics: instrumental")
    var (artist, title) = cleanTitle(t)
    fun search(vararg q: Pair<String, String>): List<JSONObject> {
        val a = JSONArray(getText(query("https://lrclib.net/api/search", *q)))
        return (0 until a.length()).map { a.getJSONObject(it) }
    }
    val channel = t.artist.removeSuffix(" - Topic")
    val sure = artist != channel || " - " in t.title && !speedEdit(t.title)
    var files = emptyList<String>()
    fun pick(hits: List<JSONObject>): JSONObject? {
        val hit = bestLyrics(hits, artist, sure, title, if (speedEdit(t.title)) usualLength(hits, artist, title) else t.duration) ?: return null
        // the words may have been timed for another entry of the same song
        fun by(h: JSONObject) = artistKey(h.optString("artistName"))
        files = hits.filter { it.optBoolean("hasWordSync") && names(it, title) && by(it) == by(hit) }.mapNotNull { it.str("lyricsfile") }
        return hit
    }
    var hits = if (artist.isEmpty()) emptyList() else search("track_name" to title, "artist_name" to lead(artist))
    // "poker face - lady gaga": when few know it this way round, the other way may be the song
    if (hits.size < 10 && artist != channel) {
        val swapped = search("track_name" to artist, "artist_name" to lead(title))
        if (swapped.size > hits.size) { hits = swapped; artist = lead(title).also { title = artist } }
    }
    // the channel isn't always the artist (lyrics channels, re-uploads)
    val hit = pick(hits) ?: pick(search("q" to "$artist $title")) ?: pick(search("q" to title)) ?: throw java.io.IOException("No lyrics found")
    return lyricsFrom(t, hit, files)
}

/** The singer without the guests: lyrics are listed under the one or with them all. */
private fun lead(artist: String) = artist.split(" ft.", " ft ", " feat").first().trim()

/** Plain letters, also for a word written with a space between each ("s l o w e d"); two spaces part words. */
private fun unstyled(s: String): String {
    val out = mutableListOf<String>()
    var run = mutableListOf<String>()
    fun flush() { if (run.size > 2) out += run.joinToString("") else out += run; run = mutableListOf() }
    for (w in plainText(s).split(' ')) if (w.length <= 3 && w.count { it.isLetterOrDigit() } == 1) run += w else { flush(); out += w }
    flush()
    return out.joinToString(" ")
}

/** Where a lyric line at `ts` falls in the upload: after the parts without music that come before it (a music
 *  video's intro, a skit). */
fun lyricTime(ts: Double, offtopic: List<Pair<Double, Double>>): Double {
    var v = ts
    for ((a, b) in offtopic.sortedBy { it.first }) if (a <= v) v += b - a
    return v
}

/** A slowed, sped-up or nightcore upload: the whole recording runs at another speed. */
fun speedEdit(title: String): Boolean {
    val lower = unstyled(title).lowercase().replace('-', ' ')
    return listOf("slowed", "slower", "sped up", "speed up", "nightcore").any { it in lower }
}

/** A hit's lines; a speed edit's timings stretched to its own length. Out of step lyrics show unsynced. */
fun lyricsFrom(t: Track, hit: JSONObject, files: List<String> = emptyList()): Lyrics {
    hit.str("syncedLyrics")?.let { synced ->
        val sheet = bestWords(files, parseLrc(synced))
        val raw = sheet?.lines ?: parseLrc(synced)
        var lines = raw
        var reliable = true
        var pace = 1.0
        val actual = t.duration ?: 0.0
        val original = hit.optDouble("duration", 0.0)
        if (actual > 0 && original > 0 && kotlin.math.abs(actual - original) > 2) {
            // reverb rings on for a few seconds after the music ends: not part of the stretch
            val tail = if ("reverb" in unstyled(t.title).lowercase()) 2.5 else 0.0
            val ratio = (actual - tail) / original
            // only a speed edit stretches the whole recording; a video's intro or outro doesn't
            if (speedEdit(t.title) && ratio in 0.65..1.5) {
                pace = ratio
                lines = lines.map { (ts, l) -> ts * ratio to l }
            } else reliable = kotlin.math.abs(actual - original) < 8
        }
        if (lines.isNotEmpty()) {
            return Lyrics(reliable, lines, raw, original, hit.optString("artistName"), hit.optString("trackName"), words = sheet?.words.orEmpty(), pace = pace)
        }
    }
    val plain = hit.str("plainLyrics")?.takeIf { it.isNotBlank() } ?: throw java.io.IOException("No lyrics found")
    return Lyrics(false, plain.lines().map { 0.0 to it })
}

private fun JSONObject.str(k: String): String? = if (isNull(k)) null else optString(k)

/** Whether a hit is a song of this name, or has it in its own ("Lady Gaga - Poker Face"). */
private fun names(hit: JSONObject, title: String): Boolean {
    fun key(s: String) = s.lowercase().filter { it.isLetterOrDigit() }
    return key(title).let { it.isNotEmpty() && it in key(hit.optString("trackName")) }
}

/** How long the recording is that most of an artist's synced hits were timed to. A slowed upload's own length says
 *  nothing here: the nearest hit in length is then the oddest one, a video's or one timed to another edit. */
fun usualLength(hits: List<JSONObject>, artist: String, title: String): Double? {
    val want = artistKey(artist)
    fun timed(any: Boolean) = hits.filter { it.str("syncedLyrics") != null && (if (any) names(it, title) else want in artistKey(it.optString("artistName"))) }.map { it.optDouble("duration", Double.NaN) }.filter { !it.isNaN() }
    // the channel isn't the artist: the best known song of that name, then
    val lengths = timed(false).ifEmpty { timed(true) }
    return lengths.maxByOrNull { a -> lengths.count { kotlin.math.abs(a - it) <= 1.0 } }
}

/** The hit that is this song: same artist (or, when the artist is a guess, same length), then the same
 *  title, synced, and closest in length. A title-only search otherwise finds another artist's song. */
fun bestLyrics(hits: List<JSONObject>, artist: String, artistSure: Boolean, title: String, duration: Double?): JSONObject? {
    val want = artistKey(artist)
    data class Rank(val sameArtist: Boolean, val sameLength: Boolean, val exact: Boolean, val synced: Boolean, val delta: Double, val i: Int)
    val ranked = hits.withIndex()
        .filter { (_, h) -> h.str("syncedLyrics") != null || h.str("plainLyrics") != null }
        .map { (i, h) ->
            val theirs = artistKey(h.optString("artistName"))
            val sameArtist = want.isEmpty() || (theirs.isNotEmpty() && (want in theirs || theirs in want))
            // music videos often run a few seconds longer than the song
            val len = h.optDouble("duration", Double.NaN)
            val delta = if (duration == null || len.isNaN()) Double.POSITIVE_INFINITY else kotlin.math.abs(duration - len)
            val exact = h.optString("trackName").equals(title, ignoreCase = true)
            Rank(sameArtist, delta < 8.0, exact, h.str("syncedLyrics")?.isNotBlank() == true, delta, i) to h
        }
        .filter { (r, h) -> r.sameArtist || (!artistSure && r.sameLength && names(h, title)) }
    val (best, chosen) = ranked.maxWithOrNull(compareBy<Pair<Rank, JSONObject>>({ it.first.sameArtist }, { it.first.sameLength }, { it.first.exact }, { it.first.synced }, { -it.first.delta }, { -it.first.i })) ?: return null
    // people time the same recording a little apart, a few far off: take the one in the middle
    val length = chosen.optDouble("duration", Double.NaN)
    val peers = ranked.filter { (r, h) -> r.sameArtist == best.sameArtist && r.sameLength == best.sameLength && r.synced == best.synced && kotlin.math.abs(h.optDouble("duration", Double.NaN) - length) <= 1.0 }
        .mapNotNull { (_, h) -> h.str("syncedLyrics")?.let { parseLrc(it).firstOrNull()?.first }?.let { it to h } }.sortedBy { it.first }
    return peers.getOrNull(peers.size / 2)?.second ?: chosen
}

/** A speed edit's title without what the uploader added: "band ~ song | slowed & reverb" -> "band - song". */
private fun untagged(title: String): String {
    val cut = title.split('|', 'ﾉ').first().substringBefore("//")
    val words = (if (" - " in cut) cut else cut.replaceFirst(" ~ ", " - ")).split(Regex("\\s+")).filter { it.isNotEmpty() }
    fun at(i: Int, vararg names: String) = words.getOrNull(i)?.trim { !it.isLetterOrDigit() }?.lowercase() in names
    fun tag(i: Int) = at(i, "slowed", "slower", "reverb", "reverbed", "nightcore") || at(i, "sped", "speed") && at(i + 1, "up")
    val from = if (tag(0)) words.indexOf("-") + 1 else 0
    var to = (from + 1 until words.size).firstOrNull(::tag) ?: words.size
    while (to > from + 1 && (at(to - 1, "ultra", "super", "and", "n") || words[to - 1].none { it.isLetterOrDigit() })) to--
    return words.subList(from.coerceAtMost(to), to).joinToString(" ")
}

/** "Artist - Song (Official Video) [4K]" -> ("Artist", "Song") */
fun cleanTitle(t: Track): Pair<String, String> {
    val s = StringBuilder()
    var depth = 0
    for (c in unstyled(t.title)) when (c) {
        '(', '[' -> depth++
        ')', ']' -> depth--
        else -> if (depth == 0) s.append(c)
    }
    val clean = s.toString().replace("Official Video", "").replace("Lyrics", "").replace("–", " - ").replace("—", " - ").let { if (speedEdit(t.title)) untagged(it) else it }
    // "lady gaga-applause slowed": a bare dash splits only a speed edit's title, after a name of more than one word
    val i = clean.indexOf(" - ").takeIf { it >= 0 }
    val pair = i?.let { clean.substring(0, it) to clean.substring(it + 3) }
        ?: clean.indexOf('-').takeIf { it >= 0 && speedEdit(t.title) }?.let { clean.substring(0, it) to clean.substring(it + 1) }?.takeIf { (a, b) -> ' ' in a && b.isNotBlank() }
    // an artist's own upload is often just "SONG", with the artist as the channel
    return pair?.let { (a, b) -> a.trim() to b.trim() } ?: (t.artist.removeSuffix(" - Topic") to clean.trim())
}

fun parseLrc(s: String): List<Pair<Double, String>> {
    val lines = mutableListOf<Pair<Double, String>>()
    var offset = 0.0
    for (l in s.lines()) {
        // "[offset:+250]": the whole song's timing moved, in milliseconds
        l.trim().removePrefix("[offset:").takeIf { it != l.trim() }?.removeSuffix("]")?.trim()?.toIntOrNull()?.let { offset = it / 1000.0; continue }
        // "[00:12.00][00:45.00]chorus": one line, sung at every timestamp in front of it
        val stamps = mutableListOf<Double>()
        var rest = l.trim()
        while (rest.startsWith('[') && ']' in rest) {
            val stamp = rest.substring(1, rest.indexOf(']'))
            val t = stamp.split(':', limit = 2).takeIf { it.size == 2 }?.let { (m, sec) -> m.toDoubleOrNull()?.let { mm -> sec.toDoubleOrNull()?.let { mm * 60 + it } } } ?: break
            if (t.isFinite() && t >= 0) stamps += t
            rest = rest.substring(rest.indexOf(']') + 1)
        }
        stamps.forEach { lines += it to rest.trim() }
    }
    return lines.map { (ts, l) -> (ts - offset).coerceAtLeast(0.0) to l }.sortedBy { it.first }
}

// ---------- importing ----------

const val PLAYER_UA = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15"

/** The kind ("playlist" or "album") and id of an open.spotify.com link. */
fun spotifyLink(url: String): Pair<String, String>? {
    var rest = url.trim().split("open.spotify.com/").getOrNull(1) ?: return null
    // localized links: open.spotify.com/intl-de/playlist/…
    if (rest.startsWith("intl-")) rest = rest.substringAfter('/', "").ifEmpty { return null }
    if ('/' !in rest) return null
    val kind = rest.substringBefore('/')
    val id = rest.substringAfter('/').split('?', '/', '#').first()
    return if (kind in setOf("playlist", "album") && id.isNotEmpty() && id.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' }) kind to id else null
}

/** A public Spotify playlist or album, read from its embed page, which needs no login (and lists up to 100 songs). */
class SpotifyList(val name: String, val album: Boolean, val songs: List<Wanted>, val cover: String?)

fun spotifyList(url: String): SpotifyList {
    val (kind, id) = spotifyLink(url) ?: throw java.io.IOException("Not a Spotify playlist or album link")
    val html = runCatching { getText("https://open.spotify.com/embed/$kind/$id", PLAYER_UA) }.getOrElse { throw java.io.IOException("Couldn't reach Spotify") }
    val (name, songs, cover) = spotifyEmbed(html) ?: throw java.io.IOException("Couldn't read that playlist. Is it public?")
    return SpotifyList(name, kind == "album", songs, cover)
}

fun spotifyEmbed(html: String): Triple<String, List<Wanted>, String?>? = runCatching {
    val json = html.split("<script id=\"__NEXT_DATA__\" type=\"application/json\">").getOrNull(1)?.substringBefore("</script>") ?: return null
    val entity = JSONObject(json).getJSONObject("props").getJSONObject("pageProps").getJSONObject("state").getJSONObject("data").getJSONObject("entity")
    val name = (entity.optString("name").ifEmpty { entity.optString("title") }).trim().ifEmpty { return null }
    val list = entity.getJSONArray("trackList")
    val songs = (0 until list.length()).map { list.getJSONObject(it) }.mapNotNull { t ->
        val title = t.optString("title").trim().ifEmpty { return@mapNotNull null }
        val secs = t.optDouble("duration", Double.NaN).takeIf { !it.isNaN() }?.div(1000)
        Wanted(title, t.optString("subtitle").replace('\u00a0', ' ').trim(), secs)
    }
    // the largest of the sizes offered; the embed often gives one without a size
    val sources = entity.optJSONObject("coverArt")?.optJSONArray("sources")
    val cover = sources?.let { s -> (0 until s.length()).map { s.getJSONObject(it) }.maxByOrNull { it.optInt("width", 0) }?.optString("url") }?.takeIf { it.startsWith("https://") }
    if (songs.isEmpty()) null else Triple(name, songs, cover)
}.getOrNull()

/** Each wanted song's best YouTube match, in order, six searches at a time; songs not found are left out.
 *  `done` counts the songs looked up so far, for showing progress. */
fun findOnYouTube(wanted: List<Wanted>, done: java.util.concurrent.atomic.AtomicInteger): List<Track> = runBlocking(Dispatchers.IO) {
    val gate = kotlinx.coroutines.sync.Semaphore(6)
    wanted.map { w ->
        async {
            gate.acquire()
            try {
                val results = runCatching { YouTube.search("${w.artist} ${w.title}".trim(), 3) }.getOrNull()
                done.incrementAndGet()
                results?.let { bestMatch(it, w.secs) }?.let { it.copy(duration = it.duration ?: w.secs) }
            } finally { gate.release() }
        }
    }.awaitAll().filterNotNull()
}

/** The upload closest in length to the song (within 15 s) is the song itself, not a live take or an
 *  extended mix; without a length to compare, the first result. */
fun bestMatch(results: List<Track>, secs: Double?): Track? {
    fun off(t: Track) = if (t.duration != null && secs != null) kotlin.math.abs(t.duration - secs) else Double.POSITIVE_INFINITY
    return results.filter { off(it) <= 15 }.minByOrNull(::off) ?: results.firstOrNull()
}

/** The parts of a music video that aren't music (intros, skits, outros), as SponsorBlock's users
 *  marked them. Asked by a 4-character hash prefix, so SponsorBlock never learns which video plays. */
fun offtopic(id: String): List<Pair<Double, Double>> = runCatching {
    val hash = java.security.MessageDigest.getInstance("SHA-256").digest(id.toByteArray()).joinToString("") { "%02x".format(it) }
    // a 404 means no video with this prefix has any
    segmentsOf(org.json.JSONArray(getText(query("https://sponsor.ajay.app/api/skipSegments/${hash.take(4)}", "categories" to "[\"music_offtopic\"]"))), id)
}.getOrDefault(emptyList())

fun segmentsOf(list: org.json.JSONArray, id: String): List<Pair<Double, Double>> = (0 until list.length()).map { list.getJSONObject(it) }
    .filter { it.optString("videoID") == id }
    .flatMap { v -> v.optJSONArray("segments")?.let { s -> (0 until s.length()).map { s.getJSONObject(it) } }.orEmpty() }
    .filter { it.optString("actionType") == "skip" }
    .mapNotNull { s -> s.optJSONArray("segment")?.let { it.optDouble(0) to it.optDouble(1) } }
    .filter { (a, b) -> b - a >= 1.0 }
