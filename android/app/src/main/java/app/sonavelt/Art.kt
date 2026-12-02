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
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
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

object ArtCache {
    private const val THUMB = 256
    const val HI = 640
    private lateinit var dir: File
    private lateinit var app: Context
    private val mem = LruCache<String, Art>(120)
    private val failed = ConcurrentHashMap.newKeySet<String>()
    private val loading = ConcurrentHashMap<String, CompletableDeferred<Art?>>()
    // network-bound, so more than the cores: one slow logo server can't stall the grid
    private val pool = Semaphore(12)
    /** Where each station's logo was found, by track key: the media notification shows pictures by address. */
    private val logoUrls = ConcurrentHashMap<String, String>()

    fun init(ctx: Context) {
        app = ctx.applicationContext
        dir = File(ctx.cacheDir, "art-v3")
        // v1 kept black bars on many covers, v2 could hold cut-off downloads
        listOf("art-v1", "art-v2").map { File(ctx.cacheDir, it) }.filter { it.exists() }.forEach { Thread { it.deleteRecursively() }.start() }
    }

    fun cached(t: Track, size: Int = THUMB): Art? = mem.get(key(t, size)) ?: if (size > THUMB) mem.get(key(t, THUMB)) else null
    fun logoUrl(t: Track): String? = logoUrls[t.key]
    private fun key(t: Track, size: Int) = if (size > THUMB) "${t.key}#hi" else t.key

    suspend fun get(t: Track, size: Int = THUMB): Art? {
        val k = key(t, size)
        mem.get(k)?.let { return it }
        if (k in failed) return null
        val mine = CompletableDeferred<Art?>()
        val running = loading.putIfAbsent(k, mine)
        if (running != null) return running.await()
        val art = runCatching { pool.withPermit { withContext(Dispatchers.IO) { load(k, t, size) } } }.getOrNull()
        if (art != null) mem.put(k, art) else failed += k
        loading.remove(k)
        mine.complete(art)
        return art
    }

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
            if (urlFile.exists()) logoUrls[t.key] = urlFile.readText()
            return art(bmp)
        }
        val (bytes, keep) = fetch(t, size) ?: return null
        var bmp = decode(bytes, size) ?: return null
        bmp = cropLetterbox(bmp)
        val longest = maxOf(bmp.width, bmp.height)
        if (longest > size) bmp = Bitmap.createScaledBitmap(bmp, bmp.width * size / longest, bmp.height * size / longest, true)
        // a stand-in (a site icon because the real logo didn't load) is not cached: retry next launch
        if (keep) runCatching {
            dir.mkdirs()
            f.outputStream().use { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) }
            logoUrls[t.key]?.let { urlFile.writeText(it) }
        }
        return art(bmp)
    }

    private fun decode(bytes: ByteArray, size: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0) return null
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= size) sample *= 2
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    private fun art(bmp: Bitmap): Art {
        val tiny = Bitmap.createScaledBitmap(bmp, 12, 12, true)
        val four = Bitmap.createScaledBitmap(bmp, 4, 4, true)
        val grid = List(16) { Color(four.getPixel(it % 4, it / 4)).copy(alpha = 1f) }
        return Art(bmp.asImageBitmap(), maxOf(bmp.width, bmp.height) < 120, tiny.asImageBitmap(), grid, accentOf(grid))
    }

    /** Image bytes, and whether they are the real artwork (worth caching) rather than a stand-in. */
    private fun fetch(t: Track, size: Int): Pair<ByteArray, Boolean>? {
        fun get(url: String) = fetchBytes(url)?.takeIf(::isImage)
        return when {
            t.isYouTube && size > THUMB -> (get("https://i.ytimg.com/vi/${t.ref}/maxresdefault.jpg") ?: get("https://i.ytimg.com/vi/${t.ref}/hqdefault.jpg"))?.let { it to true }
            t.isYouTube -> get("https://i.ytimg.com/vi/${t.ref}/mqdefault.jpg")?.let { it to true }
            t.isRadio -> stationLogo(t)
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

    /** A station's logo, best first: the listed logo, one found on its website, any small real icon, then Google's favicon (not cached). */
    private fun stationLogo(t: Track): Pair<ByteArray, Boolean>? {
        fun found(bytes: ByteArray, url: String, keep: Boolean): Pair<ByteArray, Boolean> { logoUrls[t.key] = url; return bytes to keep }
        var small: Pair<ByteArray, String>? = null
        fun keep(bytes: ByteArray, url: String): Pair<ByteArray, Boolean>? {
            if (big(bytes)) return found(bytes, url, true)
            if (small == null) small = bytes to url
            return null
        }
        val candidates = (listOfNotNull(lautFmLogo(t.ref)) + t.art.orEmpty().split(' ').filter { it.isNotBlank() }).filter { !social(it) }
        for (c in candidates) {
            val bytes = fetchBytes(c) ?: continue
            if (isImage(bytes)) { keep(bytes, c)?.let { return it }; continue }
            for (icon in pageIcons(String(bytes), c).filter { !social(it) }) {
                val b = fetchBytes(icon)?.takeIf(::isImage) ?: continue
                keep(b, icon)?.let { return it }
            }
        }
        small?.let { (b, url) -> return found(b, url, true) } // the station's own, just small: drawn centered on a tile
        val page = candidates.lastOrNull() ?: t.ref
        val host = page.substringAfter("://", "").split('/', ':', '?').first().takeIf { it.isNotEmpty() } ?: return null
        // a shared image host's icon (Google, Wikimedia, a CDN) isn't the station's
        val shared = listOf("google.", "gstatic.", "wikimedia.", "wikipedia.", "tunein.", "brightspotcdn.", "cloudfront.", "akamai", "imgur.", "githubusercontent.", "duckduckgo.", "bing.")
        if (shared.any { it in host } || social(page)) return null
        val icon = "https://www.google.com/s2/favicons?domain=$host&sz=128"
        return fetchBytes(icon)?.takeIf(::isImage)?.let { found(it, icon, false) }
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

/** The thumbnail of a track for a composable; loads on first use, null until it arrives. */
@Composable
fun rememberArt(t: Track, hi: Boolean = false): Art? {
    val size = if (hi) ArtCache.HI else 256
    val art by produceState(ArtCache.cached(t, size), t.key, hi) {
        // a new song keeps the old song's picture in `value`: reset it before loading
        value = ArtCache.cached(t, size)
        if (value == null || hi) ArtCache.get(t, size)?.let { value = it }
    }
    return art
}
