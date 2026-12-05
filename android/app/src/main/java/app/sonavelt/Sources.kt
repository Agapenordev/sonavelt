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
import org.schabi.newpipe.extractor.playlist.PlaylistInfo
import org.schabi.newpipe.extractor.search.SearchInfo
import org.schabi.newpipe.extractor.services.youtube.YoutubeParsingHelper
import org.schabi.newpipe.extractor.services.youtube.linkHandler.YoutubeSearchQueryHandlerFactory
import org.schabi.newpipe.extractor.services.youtube.linkHandler.YoutubeStreamLinkHandlerFactory
import org.schabi.newpipe.extractor.stream.DeliveryMethod
import org.schabi.newpipe.extractor.stream.StreamInfo
import org.schabi.newpipe.extractor.stream.StreamInfoItem
import java.io.File
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.util.concurrent.ConcurrentHashMap

const val UA = "sonavelt/0.1 (https://github.com/Agapenordev/sonavelt)"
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
    return out.sortedWith(compareBy({ it.artist.lowercase() }, { it.title.lowercase() }))
}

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

    /** The best audio-only stream as one plain HTTPS file: starts faster than DASH or HLS. */
    fun audioUrl(id: String): String {
        resolved[id]?.takeIf { System.currentTimeMillis() - it.second < FRESH_MS }?.let { return it.first }
        val info = StreamInfo.getInfo(yt, "https://www.youtube.com/watch?v=$id")
        val best = info.audioStreams.filter { it.deliveryMethod == DeliveryMethod.PROGRESSIVE_HTTP && it.isUrl }.maxByOrNull { it.averageBitrate }
            ?: throw java.io.IOException("No audio stream for this video")
        resolved[id] = best.content to System.currentTimeMillis()
        return best.content
    }

    /** Headers the stream's YouTube client expects, or the download gets refused or slowed. */
    fun headersFor(url: String): Map<String, String> = if ("c=VISIONOS" in url) {
        mapOf("User-Agent" to YoutubeParsingHelper.getVisionOsUserAgent(null))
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
    listOf("FIP Groove", "Radio France · funk & soul", "https://icecast.radiofrance.fr/fipgroove-midfi.mp3", "https://www.fip.fr/dist/favicons/logo-120.png"),
    listOf("KEXP 90.3", "Seattle · indie", "https://kexp-mp3-128.streamguys1.com/kexp128.mp3", "https://www.kexp.org/apple-touch-icon.png"),
    listOf("NTS 1", "London · underground", "https://stream-relay-geo.ntslive.net/stream", "https://www.nts.live/apple-touch-icon.png"),
    listOf("Nightride FM", "synthwave", "https://stream.nightride.fm/nightride.mp3", "https://nightride.fm/thumbnail.png"),
    listOf("Chillsynth", "chill synthwave", "https://stream.nightride.fm/chillsynth.mp3", "https://nightride.fm/thumbnail.png"),
    listOf("Jazz24", "straight-ahead jazz", "https://live.wostreaming.net/direct/ppm-jazz24mp3-ibc1", "https://www.jazz24.org/apple-touch-icon.png"),
    listOf(
        "BBC Radio 1", "UK · pop & dance",
        "http://as-hls-ww-live.akamaized.net/pool_904/live/ww/bbc_radio_one/bbc_radio_one.isml/bbc_radio_one-audio%3d96000.norewind.m3u8",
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
    val live = stations.filterIndexed { i, _ -> alive[i] }
    radioListFile(cache, q, byTag)?.let { f -> f.parentFile?.mkdirs(); runCatching { f.writeText(Library.json.encodeToString(live)) } }
    return live
}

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
    val url = s.optString("url_resolved").takeIf { it.isNotEmpty() } ?: return null
    val name = s.optString("name").trim().takeIf { it.isNotEmpty() } ?: return null
    val tags = s.optString("tags").split(',').filter { it.isNotEmpty() }.take(3)
    val country = s.optString("countrycode")
    // logo candidates, best first: the listed logo, then the station's website to find one on
    val art = listOf(s.optString("favicon"), s.optString("homepage")).filter { it.startsWith("http") }
    return Track(name, listOf(country, tags.joinToString(", ")).filter { it.isNotEmpty() }.joinToString(" · "), "r:$url", art = art.takeIf { it.isNotEmpty() }?.joinToString(" "))
}

/** Does this stream answer? false only when it surely won't (an HTTP error, no such host, refused). */
fun streamAlive(url: String): Boolean? = try {
    val c = open(url, 5_000)
    try { c.responseCode < 400 } finally { c.disconnect() }
} catch (e: java.net.UnknownHostException) { false } catch (e: java.net.ConnectException) { false } catch (e: Exception) { null }

/** A working stream for a station whose address stopped answering: radio-browser often lists it twice. */
fun stationMoved(name: String, dead: String): Track? = runCatching {
    val list = JSONArray(getText(query("$RADIO_API/search", "name" to name, "name_exact" to "true", "hidebroken" to "true", "order" to "votes", "reverse" to "true")))
    (0 until list.length()).mapNotNull { station(list.getJSONObject(it)) }.filter { it.ref != dead }.firstOrNull { streamAlive(it.ref) == true }
}.getOrNull()

/** The song a station is playing right now, from the stream's ICY metadata. Reads only a few KB. */
fun radioNow(url: String): String? = runCatching {
    val c = open(url, 10_000, mapOf("Icy-MetaData" to "1"))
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

class Lyrics(val synced: Boolean, val lines: List<Pair<Double, String>>)

fun lyrics(t: Track): Lyrics {
    // the search drops "(Instrumental)" with the other brackets, and would find the sung version's words
    if ("instrumental" in t.title.lowercase()) throw java.io.IOException("No lyrics: instrumental")
    val (artist, title) = cleanTitle(t)
    fun search(vararg q: Pair<String, String>): List<JSONObject> {
        val a = JSONArray(getText(query("https://lrclib.net/api/search", *q)))
        return (0 until a.length()).map { a.getJSONObject(it) }
    }
    var hits = if (artist.isEmpty()) emptyList() else search("track_name" to title, "artist_name" to artist)
    if (hits.isEmpty() && artist.isNotEmpty()) hits = search("q" to "$artist $title")
    // the channel isn't always the artist (lyrics channels, re-uploads)
    if (hits.isEmpty()) hits = search("q" to title)
    // "Artist - Song" names the artist for sure; a bare song title only has the channel
    val hit = bestLyrics(hits, artist, " - " in t.title, t.duration) ?: throw java.io.IOException("No lyrics found")
    hit.str("syncedLyrics")?.let { return Lyrics(true, stretch(parseLrc(it), t, hit.optDouble("duration", Double.NaN))) }
    return Lyrics(false, hit.str("plainLyrics").orEmpty().lines().map { 0.0 to it })
}

/** A slowed or sped-up upload only finds the original's lyrics: spread its timings over this version's length. */
fun stretch(lines: List<Pair<Double, String>>, t: Track, theirs: Double): List<Pair<Double, String>> {
    val variant = listOf("slowed", "sped up", "speed up", "nightcore", "reverb").any { it in t.title.lowercase() }
    val k = t.duration?.let { it / theirs } ?: Double.NaN
    // a music video's intro also changes the length; only scale versions that say they're remakes
    return if (variant && k in 0.5..2.0 && kotlin.math.abs(k - 1) > 0.02) lines.map { (ts, l) -> ts * k to l } else lines
}

private fun JSONObject.str(k: String): String? = if (isNull(k)) null else optString(k)

/** The hit that is this song: same artist (or, when the artist is a guess, same length), synced if possible. */
fun bestLyrics(hits: List<JSONObject>, artist: String, artistSure: Boolean, duration: Double?): JSONObject? {
    val want = artistKey(artist)
    data class Rank(val sameArtist: Boolean, val sameLength: Boolean, val synced: Boolean, val i: Int)
    return hits.withIndex()
        .filter { (_, h) -> h.str("syncedLyrics") != null || h.str("plainLyrics") != null }
        .map { (i, h) ->
            val theirs = artistKey(h.optString("artistName"))
            val sameArtist = want.isEmpty() || (theirs.isNotEmpty() && (want in theirs || theirs in want))
            // music videos often run a few seconds longer than the song
            val len = h.optDouble("duration", Double.NaN)
            val sameLength = duration != null && !len.isNaN() && kotlin.math.abs(duration - len) < 8.0
            Rank(sameArtist, sameLength, h.str("syncedLyrics") != null, -i) to h
        }
        .filter { (r, _) -> r.sameArtist || (!artistSure && r.sameLength) }
        .maxWithOrNull(compareBy<Pair<Rank, JSONObject>>({ it.first.sameArtist }, { it.first.sameLength }, { it.first.synced }, { it.first.i }))?.second
}

/** "Artist - Song (Official Video) [4K]" -> ("Artist", "Song") */
fun cleanTitle(t: Track): Pair<String, String> {
    val s = StringBuilder()
    var depth = 0
    for (c in t.title) when (c) {
        '(', '[' -> depth++
        ')', ']' -> depth--
        else -> if (depth == 0) s.append(c)
    }
    val clean = s.toString().replace("Official Video", "").replace("Lyrics", "")
    val i = clean.indexOf(" - ")
    // an artist's own upload is often just "SONG", with the artist as the channel
    return if (i >= 0) clean.substring(0, i).trim() to clean.substring(i + 3).trim() else t.artist to clean.trim()
}

fun parseLrc(s: String): List<Pair<Double, String>> {
    val lines = mutableListOf<Pair<Double, String>>()
    for (l in s.lines()) {
        // "[00:12.00][00:45.00]chorus": one line, sung at every timestamp in front of it
        val stamps = mutableListOf<Double>()
        var rest = l.trim()
        while (rest.startsWith('[') && ']' in rest) {
            val stamp = rest.substring(1, rest.indexOf(']'))
            val t = stamp.split(':', limit = 2).takeIf { it.size == 2 }?.let { (m, sec) -> m.toDoubleOrNull()?.let { mm -> sec.toDoubleOrNull()?.let { mm * 60 + it } } } ?: break
            stamps += t
            rest = rest.substring(rest.indexOf(']') + 1)
        }
        stamps.forEach { lines += it to rest.trim() }
    }
    return lines.sortedBy { it.first }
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
