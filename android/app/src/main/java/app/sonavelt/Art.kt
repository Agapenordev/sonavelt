// Artwork: YouTube thumbnails, cover art embedded in your files, radio station logos. Fetched on
// a bounded pool, kept as small PNGs on disk and a few in memory, each with a 4x4 color grid that
// drives the aura background and an accent picked from the cover. Port of art.rs.
package app.sonavelt

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.util.LruCache
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.ConcurrentHashMap

class Art(
    val img: ImageBitmap,
    /** Tiny source image (most favicons): drawn centered on a tile instead of stretched. */
    val small: Boolean,
    /** 12x12 copy; stretched with bilinear filtering it reads as a heavy blur. */
    val blur: ImageBitmap,
    val grid: List<Color>,
    val accent: Color,
)

/** How long after failing for the first, second... time a picture is asked for again, in nanoseconds: a minute, 4, 16, then every hour. */
private fun retryAfter(times: Int) = 60_000_000_000L shl (2 * minOf(times, 3))

/** Deletes the files of `dir` used longest ago until the rest fit in `max` bytes. */
fun prune(dir: File, max: Long) {
    val files = dir.listFiles().orEmpty().map { Triple(it.lastModified(), it.length(), it) }.sortedBy { it.first }
    var total = files.sumOf { it.second }
    for ((_, len, f) in files) {
        if (total <= max) break
        f.delete()
        total -= len
    }
}

object ArtCache {
    /** Longest sides: a cover in a row, one on a card, and one filling the screen (the largest YouTube keeps). */
    const val THUMB = 320
    const val CARD = 720
    const val HI = 1280
    private lateinit var dir: File
    private lateinit var app: Context
    private val mem = object : LruCache<String, Art>((Runtime.getRuntime().maxMemory() / 4).toInt()) {
        override fun sizeOf(key: String, value: Art) = value.img.width * value.img.height * 4
    }
    /** When a picture last failed and how often: a network blip must not leave a stand-in until the app is closed. */
    private val failed = ConcurrentHashMap<String, Pair<Long, Int>>()
    /** What the disk cache is trimmed to at launch. */
    private const val DISK = 128L shl 20
    private val loading = ConcurrentHashMap<String, Deferred<Art?>>()
    // a picture scrolled past is still finished: the way back shows it
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    // network-bound, so more than the cores: one slow logo server can't stall the grid
    private val pool = Semaphore(12)
    /** Where each station's logo was found, by track key: the media notification shows pictures by address. */
    private val logoUrls = ConcurrentHashMap<String, String>()

    fun init(ctx: Context) {
        app = ctx.applicationContext
        dir = File(ctx.cacheDir, "art-v5")
        // v1 kept black bars on many covers, v2 could hold cut-off downloads, v3 station logos on white squares, v4 small covers
        listOf("art-v1", "art-v2", "art-v3", "art-v4").map { File(ctx.cacheDir, it) }.filter { it.exists() }.forEach { Thread { it.deleteRecursively() }.start() }
        Thread { prune(dir, DISK) }.start()
    }

    /** The artwork in memory at this size, or a smaller one to show until it is. */
    fun cached(t: Track, size: Int = THUMB): Art? = listOf(HI, CARD, THUMB).filter { it <= size }.firstNotNullOfOrNull { mem.get(key(t, it)) }
    fun logoUrl(t: Track): String? = logoUrls[t.key]
    /** The artwork couldn't be had: time for a drawn stand-in. */
    fun failed(t: Track, size: Int = THUMB) = failed.containsKey(key(t, size))
    private fun key(t: Track, size: Int) = if (size > THUMB) "${t.key}#$size" else t.key

    suspend fun get(t: Track, size: Int = THUMB): Art? {
        val k = key(t, size)
        mem.get(k)?.let { return it }
        failed[k]?.let { (at, times) -> if (System.nanoTime() - at < retryAfter(times)) return null }
        return loading.computeIfAbsent(k) {
            scope.async {
                val art = runCatching { pool.withPermit { load(k, t, size) } }.getOrNull()
                if (art != null) { mem.put(k, art); failed.remove(k) } else failed[k] = System.nanoTime() to (failed[k]?.let { it.second + 1 } ?: 0)
                loading.remove(k)
                art
            }
        }.await()
    }

    /** The artwork as a file, fetched first when it isn't there yet; null when it can't be had. */
    suspend fun onDisk(t: Track): File? = file(t.key).let { f -> if (!f.exists()) get(t); f.takeIf { it.exists() } }

    /** Let go of the pictures in memory; they're on disk. */
    fun free() = mem.evictAll()

    /** Fill the disk cache with these tracks' artwork without keeping them in memory: pages opened later find them ready. */
    suspend fun warmDisk(tracks: List<Track>) = withContext(Dispatchers.IO) {
        tracks.forEach { t -> pool.withPermit { runCatching { if (!file(t.key).exists()) load(t.key, t, THUMB) } } }
    }

    private fun file(k: String): File {
        val hash = k.fold(-0x340d631b7bdddcdbL) { h, c -> (h xor c.code.toLong()) * 0x100000001b3L }
        return File(dir, "%016x.png".format(hash))
    }

    /** Disk cache first, then the network; the decoded, resized image is cached as PNG. */
    private fun load(k: String, t: Track, size: Int): Art? {
        val f = file(k)
        val urlFile = File(f.path.removeSuffix(".png") + ".url")
        BitmapFactory.decodeFile(f.path)?.let { bmp ->
            // marked as used, once a week at most, so `prune` drops the ones nobody looks at
            if (System.currentTimeMillis() - f.lastModified() > 7 * 86_400_000L) f.setLastModified(System.currentTimeMillis())
            if (urlFile.exists()) logoUrls[t.key] = urlFile.readText()
            return art(bmp, t.isRadio)
        }
        val (bytes, keep) = fetch(t, size) ?: return null
        val bmp = shaped(bytes, size, t.isRadio) { if (t.isPicture) it else if (t.isStill) cropWide(it) else cropLetterbox(it) } ?: return null
        // a stand-in (a site icon because the real logo didn't load) is not cached: retry next launch
        if (keep) runCatching {
            dir.mkdirs()
            // large pictures as JPEG, a tenth of the size; logos keep their clear parts
            val (format, quality) = if (size > THUMB && !bmp.hasAlpha()) Bitmap.CompressFormat.JPEG to 92 else Bitmap.CompressFormat.PNG to 100
            f.outputStream().use { bmp.compress(format, quality, it) }
            logoUrls[t.key]?.let { urlFile.writeText(it) }
        }
        return art(bmp, t.isRadio)
    }

    /** Decoded, letterbox cut off (a channel's dark banner and a video's own still keep theirs) and scaled down; a station logo fitted to its tile (null if it won't make one). */
    private fun shaped(bytes: ByteArray, size: Int, logo: Boolean, crop: (Bitmap) -> Bitmap = ::cropLetterbox): Bitmap? {
        var bmp = crop(decode(bytes, size) ?: return null)
        val longest = maxOf(bmp.width, bmp.height)
        if (longest > size) bmp = Bitmap.createScaledBitmap(bmp, bmp.width * size / longest, bmp.height * size / longest, true)
        return if (logo) fitLogo(Px.of(bmp))?.bitmap() else bmp
    }

    private fun decode(bytes: ByteArray, size: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0) return null
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= size) sample *= 2
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    private fun art(bmp: Bitmap, logo: Boolean): Art {
        val tiny = Bitmap.createScaledBitmap(bmp, 12, 12, true)
        val four = Bitmap.createScaledBitmap(bmp, 4, 4, true)
        val grid = List(16) { Color(four.getPixel(it % 4, it / 4)).copy(alpha = 1f) }
        // on the graphics side alone: half the memory, and nothing to copy there while you scroll
        val shown = runCatching { bmp.copy(Bitmap.Config.HARDWARE, false) }.getOrNull() ?: bmp
        // a fitted logo fills its tile; a picture that small otherwise is a favicon, drawn centered
        return Art(shown.asImageBitmap(), !logo && maxOf(bmp.width, bmp.height) < 120, tiny.asImageBitmap(), grid, accentOf(grid))
    }

    /** Image bytes, and whether they are the real artwork (worth caching) rather than a stand-in. */
    private fun fetch(t: Track, size: Int): Pair<ByteArray, Boolean>? {
        fun get(url: String) = fetchBytes(url)?.takeIf(::isImage)
        return when {
            // a cover on a card doesn't need Deezer's largest, three times the bytes
            t.isPicture -> get(if (size < HI) t.ref.replace("/1000x1000-", "/500x500-") else t.ref)?.let { it to true }
            (t.isYouTube || t.isStill) && size > THUMB -> coverUrls(t.ref).firstNotNullOfOrNull(::get)?.let { it to true }
            t.isYouTube || t.isStill -> get("https://i.ytimg.com/vi/${t.ref}/mqdefault.jpg")?.let { it to true }
            t.isRadio -> stationLogo(t)
            t.isServer -> t.art?.let { Subsonic.cover(it, size) }?.let(::get)?.let { it to true }
            else -> runCatching {
                val r = MediaMetadataRetriever()
                try { r.setDataSource(app, Uri.parse(t.ref)); r.embeddedPicture } finally { r.release() }
            }.getOrNull()?.let { it to true }
        }
    }

    private fun isImage(b: ByteArray): Boolean {
        val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(b, 0, b.size, o)
        return o.outWidth > 0
    }

    /** Big enough to show as a cover rather than a small icon on a tile. */
    private fun big(b: ByteArray): Boolean {
        val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(b, 0, b.size, o)
        return minOf(o.outWidth, o.outHeight) >= 96
    }

    /** A station's logo, best first: the listed logo, one found on its website, the same station's logo in other
     *  directories, any small real icon, then the site's icon from Google or DuckDuckGo (not cached). Only images
     *  that make a logo count. */
    private fun stationLogo(t: Track): Pair<ByteArray, Boolean>? {
        fun found(bytes: ByteArray, url: String, keep: Boolean): Pair<ByteArray, Boolean> { logoUrls[t.key] = url; return bytes to keep }
        var small: Pair<ByteArray, String>? = null
        fun keep(bytes: ByteArray, url: String): Pair<ByteArray, Boolean>? {
            // a blank, smudged or builder's icon makes no logo: try the next one rather than none at all
            if (shaped(bytes, THUMB, true) == null) return null
            if (big(bytes)) return found(bytes, url, true)
            if (small == null) small = bytes to url
            return null
        }
        val candidates = (listOfNotNull(lautFmLogo(t.ref)) + t.art.orEmpty().split(' ').filter { it.isNotBlank() }).filter { !social(it) }
        for (c in candidates) {
            val bytes = Outside.bytes(c) ?: continue
            if (isImage(bytes)) { keep(bytes, c)?.let { return it }; continue }
            for (icon in pageIcons(String(bytes), c).filter { !social(it) }) {
                val b = Outside.bytes(icon)?.takeIf(::isImage) ?: continue
                keep(b, icon)?.let { return it }
            }
        }
        // the same station listed elsewhere often has the logo its own entry lacks
        for (c in listedElsewhere(t.title)) {
            val b = Outside.bytes(c)?.takeIf(::isImage) ?: continue
            keep(b, c)?.let { return it }
        }
        small?.let { (b, url) -> return found(b, url, true) } // the station's own, just small
        val page = candidates.lastOrNull() ?: t.ref
        val host = page.substringAfter("://", "").split('/', ':', '?').first().takeIf { it.isNotEmpty() } ?: return null
        // a shared image host's icon (Google, Wikimedia, a CDN) isn't the station's
        val shared = listOf("google.", "gstatic.", "wikimedia.", "wikipedia.", "tunein.", "brightspotcdn.", "cloudfront.", "akamai", "imgur.", "githubusercontent.", "duckduckgo.", "bing.")
        if (shared.any { it in host } || social(page)) return null
        // the site's icon as Google and DuckDuckGo keep it
        for (icon in listOf("https://www.google.com/s2/favicons?domain=$host&sz=256", "https://icons.duckduckgo.com/ip3/$host.ico")) {
            val b = fetchBytes(icon)?.takeIf(::isImage) ?: continue
            if (shaped(b, THUMB, true) != null) return found(b, icon, false)
        }
        return null
    }

    /** laut.fm hosts thousands of small stations; radio-browser rarely has their logo, laut.fm's own API does. */
    private fun lautFmLogo(stream: String): String? {
        val rest = stream.substringAfter("://", "")
        val host = rest.substringBefore('/')
        if (!host.endsWith("laut.fm")) return null
        val name = rest.substringAfter('/', "").split('?', '/').first().takeIf { it.isNotEmpty() } ?: return null
        return runCatching {
            org.json.JSONObject(String(fetchBytes("https://api.laut.fm/station/$name", 6_000)!!)).getJSONObject("images").optString("station_640x640").takeIf { it.isNotEmpty() }
        }.getOrNull()
    }
}

/** A video's covers, largest first: 1280, 640 and 480 wide. Not every video has the larger ones. */
fun coverUrls(id: String) = listOf("maxresdefault", "sddefault", "hqdefault").map { "https://i.ytimg.com/vi/$id/$it.jpg" }

/** Logos other directories list for a station of exactly this name: radio-browser's other entries for
 *  it, then TuneIn's (its large square version first). */
private fun listedElsewhere(name: String): List<String> {
    val want = sameName(name)
    if (want.length < 3) return emptyList()
    val out = mutableListOf<String>()
    runCatching {
        val list = org.json.JSONArray(String(fetchBytes(query("https://de1.api.radio-browser.info/json/stations/search", "name" to name, "nameExact" to "true", "limit" to "20"), 6_000)!!))
        (0 until list.length()).map { list.getJSONObject(it).optString("favicon") }.filter { it.startsWith("http") }.forEach { out += it }
    }
    runCatching {
        val body = org.json.JSONObject(String(fetchBytes(query("https://opml.radiotime.com/Search.ashx", "query" to name, "render" to "json"), 6_000)!!)).getJSONArray("body")
        (0 until body.length()).map { body.getJSONObject(it) }.filter { it.optString("item") == "station" && sameName(it.optString("text")) == want }.forEach { s ->
            s.optString("image").takeIf { it.isNotEmpty() }?.let { out += it.replace("logoq.", "logog."); out += it }
        }
    }
    return out.filter { !social(it) }.distinct()
}

/** A social network or link page: its icon is the network's logo, not the station's. */
fun social(url: String): Boolean {
    val sites = listOf("facebook.com", "instagram.com", "twitter.com", "x.com", "youtube.com", "vk.com", "t.me", "linktr.ee", "tiktok.com", "soundcloud.com", "mixcloud.com")
    val host = url.substringAfter("://").split('/', ':', '?').first().lowercase()
    return sites.any { host == it || host.endsWith(".$it") }
}

/** Logo URLs a web page offers, best first: apple-touch-icons (largest first), icons of 96 px and up, the share image, /apple-touch-icon.png. */
fun pageIcons(html: String, base: String): List<String> {
    val lower = html.lowercase()
    val origin = base.split('/').take(3).joinToString("/")
    fun resolve(href: String): String {
        val h = href.trim()
        return when {
            h.startsWith("http") -> h
            h.startsWith("//") -> "https:${h}"
            else -> "$origin/${h.removePrefix("./").trimStart('/')}"
        }
    }
    val found = mutableListOf<Pair<Int, String>>()
    var at = 0
    while (true) {
        val i = lower.indexOf('<', at).takeIf { it >= 0 } ?: break
        val end = lower.indexOf('>', i).let { if (it < 0) lower.length else it }
        val tag = html.substring(i, end)
        val low = lower.substring(i, end)
        at = maxOf(end, i + 1)
        fun attr(name: String): String? {
            val start = low.indexOf(" $name=").takeIf { it >= 0 }?.plus(name.length + 2) ?: return null
            val rest = tag.substring(start)
            val q = rest.firstOrNull() ?: return null
            return if (q == '"' || q == '\'') rest.substring(1).substringBefore(q) else rest.split(Regex("\\s")).first()
        }
        fun size() = attr("sizes")?.split('x', 'X')?.first()?.toIntOrNull() ?: 0
        if (low.startsWith("<link")) {
            val rel = attr("rel")?.lowercase().orEmpty()
            val href = attr("href") ?: continue
            if (href.endsWith(".svg")) continue // can't decode vector logos
            if ("apple-touch-icon" in rel) found += 10_000 + maxOf(size(), 180) to resolve(href)
            else if ("icon" in rel && size() >= 96) found += 5_000 + size() to resolve(href)
        } else if (low.startsWith("<meta") && (attr("property") ?: attr("name"))?.equals("og:image", true) == true) {
            attr("content")?.let { found += 1_000 to resolve(it) }
        }
    }
    return (found.sortedByDescending { it.first }.map { it.second } + "$origin/apple-touch-icon.png").distinct()
}

/** A still at 16:9: YouTube pads some to 4:3. */
private fun cropWide(b: Bitmap): Bitmap {
    val wide = b.width * 9 / 16
    return if (b.height > wide) Bitmap.createBitmap(b, 0, (b.height - wide) / 2, b.width, wide) else b
}

/** Thumbnails often carry black bars (16:9 in a 4:3 frame, old 4:3 videos, letterboxed films): cut off dark rows top and bottom. */
internal fun cropLetterbox(b: Bitmap): Bitmap {
    val (w, h) = b.width to b.height
    val px = IntArray(w)
    // JPEG noise keeps the bars from being pure black: judge each row's average brightness
    fun dark(y: Int): Boolean { b.getPixels(px, 0, w, 0, y, w, 1); return px.sumOf { (it shr 16 and 255) + (it shr 8 and 255) + (it and 255) } / (w * 3) < 24 }
    var top = 0
    while (top < h / 3 && dark(top)) top++
    var bottom = 0
    while (bottom < h / 3 && dark(h - 1 - bottom)) bottom++
    // a dark scene is not a letterbox: both bars must be there
    return if (top > h / 50 && bottom > h / 50) Bitmap.createBitmap(b, 0, top, w, h - top - bottom) else b
}

/** The most colorful cell of the grid, brightened so it reads on dark backgrounds. */
fun accentOf(grid: List<Color>): Color {
    val hsv = grid.map { c -> FloatArray(3).also { android.graphics.Color.colorToHSV(c.toArgbInt(), it) } }
    val best = hsv.maxBy { it[1] * it[2] }
    if (best[1] < 0.18f) return FALLBACK_ACCENT
    return hsv(best[0] / 360f, best[1].coerceIn(0.45f, 0.7f), 0.95f)
}

fun Color.toArgbInt() = android.graphics.Color.argb((alpha * 255).toInt(), (red * 255).toInt(), (green * 255).toInt(), (blue * 255).toInt())

/** Hue in 0..1, like egui's Hsva. */
fun hsv(h: Float, s: Float, v: Float) = Color.hsv(((h % 1f + 1f) % 1f) * 360f, s.coerceIn(0f, 1f), v.coerceIn(0f, 1f))

/** A track's artwork as a composable sees it: null while loading, `failed` once it can't be had. */
class ArtLoad(val art: Art?, val failed: Boolean)

private fun artNow(t: Track, size: Int) = ArtCache.cached(t, size)?.let { ArtLoad(it, false) } ?: ArtLoad(null, ArtCache.failed(t, size))

/** The artwork of a track for a composable; loads on first use. */
@Composable
fun rememberArtLoad(t: Track, size: Int = ArtCache.THUMB): ArtLoad {
    val load by produceState(artNow(t, size), t.key, size) {
        // a new song keeps the old song's picture in `value`: reset it before loading
        value = artNow(t, size)
        if (value.art == null || size > ArtCache.THUMB) {
            val got = ArtCache.get(t, size)
            // a big version that won't load keeps the small one
            value = if (got != null) ArtLoad(got, false) else if (value.art == null) ArtLoad(null, true) else value
        }
    }
    return load
}

// ---------- station logos made to fill their tile (pure, so the tests run it) ----------

/** ARGB pixels, not premultiplied. */
class Px(val w: Int, val h: Int, val p: IntArray) {
    operator fun get(x: Int, y: Int) = p[y * w + x]
    fun bitmap(): Bitmap = Bitmap.createBitmap(p, w, h, Bitmap.Config.ARGB_8888)

    companion object {
        fun of(b: Bitmap) = Px(b.width, b.height, IntArray(b.width * b.height).also { b.getPixels(it, 0, b.width, 0, 0, b.width, b.height) })
    }
}

private fun ch(c: Int, i: Int) = when (i) { 0 -> c shr 16 and 255; 1 -> c shr 8 and 255; 2 -> c and 255; else -> c ushr 24 }
fun argb(r: Int, g: Int, b: Int, a: Int = 255) = (a shl 24) or (r shl 16) or (g shl 8) or b
private fun dist(a: Int, b: Int) = (0..2).maxOf { kotlin.math.abs(ch(a, it) - ch(b, it)) }
private fun clear(c: Int) = c ushr 24 < 40

/** A station logo made to fill its square tile: plain margins trimmed, then centered with a small even margin
 *  on its own background color, or for a see-through logo on a tile that suits its colors; a white square,
 *  which glares in a dark app, gives way to a tile of its own. A picture that runs to its edges stays as it is.
 *  Null for a blank image, a tiny icon blown up or a website builder's icon: the drawn station cover looks better. */
fun fitLogo(img: Px): Px? = fit(img, true)

private fun fit(img: Px, knock: Boolean): Px? {
    val (w, h) = img.w to img.h
    if (maxOf(w, h) < 48 || detail(img) < 0.006f || genericIcon(img)) return null
    val border = IntArray(2 * (w + h))
    var n = 0
    for (x in 0 until w) { border[n++] = img[x, 0]; border[n++] = img[x, h - 1] }
    for (y in 0 until h) { border[n++] = img[0, y]; border[n++] = img[w - 1, y] }
    // the background: see-through, or the color most of the border shares
    val bg = if (border.count(::clear) * 2 >= border.size) null else {
        val samples = listOf(img[0, 0], img[w - 1, 0], img[0, h - 1], img[w - 1, h - 1], img[w / 2, 0], img[w / 2, h - 1], img[0, h / 2], img[w - 1, h / 2])
        fun share(c: Int) = border.count { !clear(it) && dist(it, c) <= 24 }
        val best = samples.filter { !clear(it) }.maxByOrNull(::share) ?: return null
        if (share(best) * 10 < border.size * 6) {
            // a picture to its edges: square ones fill as they are, others sit on their average edge color
            if (w * 10 <= h * 12 && h * 10 <= w * 12) return img
            fun avg(i: Int) = border.sumOf { ch(it, i) } / border.size
            return squareOn(img, argb(avg(0), avg(1), avg(2)), 0f)
        }
        best
    }
    if (bg != null && knock) {
        val lo = (0..2).minOf { ch(bg, it) }
        val hi = (0..2).maxOf { ch(bg, it) }
        if (lo >= 225 && hi - lo <= 20) return fit(knockOut(img, bg), false)
    }
    fun content(c: Int) = !clear(c) && (bg == null || dist(c, bg) > 32)
    var (x0, y0, x1, y1) = listOf(Int.MAX_VALUE, Int.MAX_VALUE, -1, -1)
    for (y in 0 until h) for (x in 0 until w) if (content(img[x, y])) { x0 = minOf(x0, x); y0 = minOf(y0, y); x1 = maxOf(x1, x); y1 = maxOf(y1, y) }
    if (x1 < 0) return null
    val tile = bg?.let { it or (255 shl 24) } ?: run {
        // dark marks go on a light tile, light and colorful ones on a dark one
        var sum = 0.0
        var weight = 0.0
        for (c in img.p) if (content(c)) {
            val a = ch(c, 3) / 255.0
            sum += a * (0.2126 * ch(c, 0) + 0.7152 * ch(c, 1) + 0.0722 * ch(c, 2)) / 255
            weight += a
        }
        if (sum / weight < 0.35) argb(216, 216, 210) else argb(24, 24, 28)
    }
    val tw = x1 - x0 + 1
    val th = y1 - y0 + 1
    val trimmed = Px(tw, th, IntArray(tw * th) { img[x0 + it % tw, y0 + it / tw] })
    val full = x0 == 0 && y0 == 0 && x1 + 1 == w && y1 + 1 == h
    return squareOn(trimmed, tile, if (full) 0f else 0.06f)
}

/** The background around a logo made see-through, from the edges in, so the same color inside the mark
 *  stays. Edge pixels, a blend of mark and background, keep the mark's part. */
private fun knockOut(img: Px, bg: Int): Px {
    val (w, h) = img.w to img.h
    val out = img.p.copyOf()
    val seen = BooleanArray(w * h)
    val stack = ArrayDeque<Int>()
    for (x in 0 until w) { stack += x; stack += (h - 1) * w + x }
    for (y in 0 until h) { stack += y * w; stack += y * w + w - 1 }
    while (stack.isNotEmpty()) {
        val i = stack.removeLast()
        if (seen[i]) continue
        seen[i] = true
        val p = img.p[i]
        val d = dist(p, bg).toFloat()
        if (d > 96f) continue
        val a = ((d - 24f) / 72f).coerceIn(0f, 1f)
        fun unmix(c: Int) = if (a > 0f) ((ch(p, c) - ch(bg, c) * (1 - a)) / a).coerceIn(0f, 255f).toInt() else 0
        out[i] = argb(unmix(0), unmix(1), unmix(2), (a * ch(p, 3)).toInt())
        // only the background itself carries the fill further
        if (d <= 24f) {
            val (x, y) = i % w to i / w
            if (x > 0) stack += i - 1
            if (x < w - 1) stack += i + 1
            if (y > 0) stack += i - w
            if (y < h - 1) stack += i + w
        }
    }
    return Px(w, h, out)
}

/** `img` resized with a tent filter, like the image crate's Triangle. */
fun resize(img: Px, nw: Int, nh: Int): Px {
    fun pass(src: Array<FloatArray>, sw: Int, sh: Int, dw: Int): Array<FloatArray> {
        // rows of `src` (sh rows of sw * 4 floats) resampled to dw wide
        val ratio = sw.toFloat() / dw
        val s = maxOf(ratio, 1f)
        return Array(sh) { y ->
            val row = src[y]
            FloatArray(dw * 4).also { out ->
                for (x in 0 until dw) {
                    val c = (x + 0.5f) * ratio
                    val left = kotlin.math.floor(c - s).toInt().coerceIn(0, sw - 1)
                    val right = kotlin.math.ceil(c + s).toInt().coerceIn(left + 1, sw)
                    var total = 0f
                    for (i in left until right) {
                        val k = maxOf(0f, 1 - kotlin.math.abs((i - c + 0.5f) / s))
                        total += k
                        for (ch in 0..3) out[x * 4 + ch] += row[i * 4 + ch] * k
                    }
                    if (total > 0) for (ch in 0..3) out[x * 4 + ch] /= total
                }
            }
        }
    }
    val rows = Array(img.h) { y -> FloatArray(img.w * 4) { i -> ch(img[i / 4, y], i % 4).toFloat() } }
    val wide = pass(rows, img.w, img.h, nw)
    val cols = Array(nw) { x -> FloatArray(img.h * 4) { i -> wide[i / 4][x * 4 + i % 4] } }
    val tall = pass(cols, img.h, nw, nh)
    return Px(nw, nh, IntArray(nw * nh) { i ->
        val (x, y) = i % nw to i / nw
        val v = tall[x]
        fun c(k: Int) = v[y * 4 + k].toInt().coerceIn(0, 255)
        argb(c(0), c(1), c(2), c(3))
    })
}

/** How much fine detail an image holds: the share of its pixels that change a lot when it is shrunk to a
 *  small thumbnail and blown back up. A tiny icon stretched to a big size has almost none. */
private fun detail(img: Px): Float {
    val back = resize(resize(img, 28, 28), img.w, img.h)
    fun pre(c: Int, i: Int) = ch(c, i) * ch(c, 3) / 255
    val changed = img.p.indices.count { i ->
        val (a, b) = img.p[i] to back.p[i]
        (0..3).any { kotlin.math.abs(pre(a, it) - pre(b, it)) > 48 } || kotlin.math.abs(ch(a, 3) - ch(b, 3)) > 48
    }
    return changed.toFloat() / img.p.size
}

/** Fingerprints of icons that stand for a website builder, not a station: WordPress (grey and blue), Wix. */
private val GENERIC_ICONS = listOf(
    longArrayOf(12683772675050960927UL.toLong(), 2528825670038911375L, 10246610758080660248UL.toLong(), 17879268770345364581UL.toLong()) to intArrayOf(169, 168, 167),
    longArrayOf(878210585991315456L, 4304378824515918872L, 2195575101992479668L, 132124272L) to intArrayOf(96, 121, 237),
    longArrayOf(-1L, 16141956611903848447UL.toLong(), 18446700882444935171UL.toLong(), -1L) to intArrayOf(230, 230, 230),
)

private fun genericIcon(img: Px): Boolean {
    val small = resize(img, 16, 16)
    // see-through parts count as white, so a logo reads the same on any background
    val flat = small.p.map { c -> IntArray(3) { ch(c, it) * ch(c, 3) / 255 + (255 - ch(c, 3)) } }
    val lum = flat.map { it.sum() / 3 }
    val mean = lum.sum() / 256
    val hash = LongArray(4)
    lum.forEachIndexed { i, l -> if (l > mean) hash[i / 64] = hash[i / 64] or (1L shl (i % 64)) }
    val color = IntArray(3) { c -> flat.sumOf { it[c] } / 256 }
    return GENERIC_ICONS.any { (hh, cc) ->
        (0..3).sumOf { java.lang.Long.bitCount(hash[it] xor hh[it]) } <= 16 && (0..2).all { kotlin.math.abs(color[it] - cc[it]) <= 12 }
    }
}

/** `img` centered on a square of `tile`, with `margin` (a fraction of its longer side) all round. */
private fun squareOn(img: Px, tile: Int, margin: Float): Px {
    val long = maxOf(img.w, img.h)
    val side = long + 2 * kotlin.math.ceil(long * margin).toInt()
    val out = IntArray(side * side) { tile }
    val (ox, oy) = (side - img.w) / 2 to (side - img.h) / 2
    for (y in 0 until img.h) for (x in 0 until img.w) {
        val c = img[x, y]
        val a = ch(c, 3) / 255f
        val i = (y + oy) * side + x + ox
        val d = out[i]
        out[i] = argb((ch(c, 0) * a + ch(d, 0) * (1 - a)).toInt(), (ch(c, 1) * a + ch(d, 1) * (1 - a)).toInt(), (ch(c, 2) * a + ch(d, 2) * (1 - a)).toInt())
    }
    return Px(side, side, out)
}
