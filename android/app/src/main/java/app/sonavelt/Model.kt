// Tracks and the persisted user library (favorites, playlists, play counts). Port of library.rs.
package app.sonavelt

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.io.File
import java.util.TreeMap
import kotlin.math.roundToLong

/** `src` is the track's key and its source in one: "y:<video id>", "r:<stream url>" or "l:<content uri>". */
@Serializable
data class Track(
    val title: String,
    val artist: String,
    val src: String,
    val duration: Double? = null,
    /** Artwork: radio logo candidates, space-separated (listed logo, then the station's website). */
    val art: String? = null,
) {
    val key get() = src
    val isRadio get() = src.startsWith("r:")
    val isYouTube get() = src.startsWith("y:")
    val isLocal get() = src.startsWith("l:")
    /** Video id, stream url or content uri, without the prefix. */
    val ref get() = src.substring(2)
}

@Serializable enum class Background { Aura, BlurredCover, Solid }
@Serializable enum class Palette { Artwork, Midnight, Ember, Forest, Rose, Mono }
@Serializable enum class Eq { Off, Bass, Vocal, Bright }

@Serializable
data class Settings(
    val background: Background = Background.Aura,
    val palette: Palette = Palette.Artwork,
    val brightness: Float = 0.55f,
    val motion: Boolean = true,
    val beat: Boolean = true,
    val uiScale: Float = 1f,
    /** Even out loudness between songs. */
    val level: Boolean = true,
    val eq: Eq = Eq.Off,
    /** Jump over the parts of music videos that aren't music, as marked on SponsorBlock. */
    val skipOfftopic: Boolean = true,
    /** Playback speed for songs (pitch kept); stations always play at 1. */
    val speed: Float = 1f,
)

/** What you've told Sonavelt you don't want, so recommendations stop offering it. */
@Serializable
data class Feedback(
    val unliked: MutableList<Track> = mutableListOf(),
    val hidden: MutableList<String> = mutableListOf(),
    val hiddenArtists: MutableList<String> = mutableListOf(),
    val hiddenGenres: MutableList<String> = mutableListOf(),
    /** Times a song was skipped in its first 30 seconds. */
    val skips: MutableMap<String, Int> = mutableMapOf(),
    /** Times a pick was shown on Home. Picks you keep passing over fade, like on YouTube. */
    val impressions: MutableMap<String, Int> = mutableMapOf(),
)

@Serializable
class Library(
    var settings: Settings = Settings(),
    val favorites: MutableList<Track> = mutableListOf(),
    var playlists: MutableMap<String, MutableList<Track>> = TreeMap(),
    val plays: MutableMap<String, Int> = mutableMapOf(),
    val recent: MutableList<Track> = mutableListOf(),
    var feedback: Feedback = Feedback(),
    /** Seconds actually listened, per song or station: the strongest taste signal. */
    val listened: MutableMap<String, Double> = mutableMapOf(),
    /** Songs your stations played while you listened, newest first: (station key, "Artist - Song"). */
    val radioSongs: MutableList<Pair<String, String>> = mutableListOf(),
    /** Per song: seconds to show synced lyrics later (negative: earlier). */
    /** Where the last song (`recent[0]`) was when Sonavelt went to the background, in seconds. */
    var resume: Double = 0.0,
    /** Where you stopped in long mixes and sets, in seconds, so they pick up there. */
    val positions: MutableMap<String, Double> = mutableMapOf(),
    /** Your last searches, newest first. */
    val searches: MutableList<String> = mutableListOf(),
) {
    fun isFav(t: Track) = favorites.any { it.src == t.src }

    fun toggleFav(t: Track) {
        val fb = feedback
        if (isFav(t)) {
            favorites.removeAll { it.src == t.src }
            // un-hearting is a signal too: stop building on this song
            if (fb.unliked.none { it.src == t.src }) fb.unliked.add(t)
        } else {
            favorites.add(0, t)
            fb.unliked.removeAll { it.src == t.src }
            fb.hidden.remove(t.key)
            fb.hiddenArtists.remove(artistKey(t.artist))
        }
    }

    fun hide(t: Track) { feedback.hidden.add(t.key) }
    fun hideArtist(t: Track) { feedback.hiddenArtists.add(artistKey(t.artist)) }
    fun skipped(t: Track) { feedback.skips.merge(t.key, 1, Int::plus) }

    /** Marked "Not interested", un-hearted, or by an artist or genre you asked not to see. */
    fun dismissed(t: Track): Boolean {
        val fb = feedback
        return t.key in fb.hidden || fb.unliked.any { it.src == t.src } ||
            fb.hiddenArtists.any { byArtist(t, it) } || fb.hiddenGenres.any { inGenre(t, it) }
    }

    /** A song started: into the history. It only counts as a play once you've listened (`listenedTo`). */
    fun played(t: Track) {
        recent.removeAll { it.src == t.src }
        recent.add(0, t)
        while (recent.size > 50) recent.removeAt(recent.lastIndex)
    }

    /** Remove a song from your history and everything it taught the recommendations. */
    fun forget(t: Track) {
        recent.removeAll { it.src == t.src }
        plays.remove(t.key)
        listened.remove(t.key)
        positions.remove(t.key)
    }

    /** Remember a search, newest first, once each; links aren't searches. False when nothing changed. */
    fun searched(q: String): Boolean {
        if (q.startsWith("http")) return false
        searches.removeAll { it.equals(q, ignoreCase = true) }
        searches.add(0, q)
        while (searches.size > 8) searches.removeAt(searches.lastIndex)
        return true
    }

    /** You listened long enough for it to count, like Spotify's 30 seconds. */
    fun listenedTo(t: Track) { plays.merge(t.key, 1, Int::plus) }

    /** Every saved copy of a track, to fix a moved station everywhere. */
    fun allSaved(): Sequence<MutableList<Track>> = sequenceOf(favorites, recent) + playlists.values.asSequence()

    companion object {
        val json = Json { ignoreUnknownKeys = true; encodeDefaults = true; coerceInputValues = true }

        fun load(file: File): Library {
            val lib = runCatching { json.decodeFromString<Library>(file.readText()) }.getOrElse { Library() }
            lib.playlists = TreeMap(lib.playlists) // sorted by name, like the desktop's BTreeMap
            return lib
        }
    }
}

/** Small-capital look-alikes for A..Z (`x` has none, so a NUL placeholder keeps the order). */
private const val SMALL_CAPS = "ᴀʙᴄᴅᴇꜰɢʜɪᴊᴋʟᴍɴᴏᴘǫʀꜱᴛᴜᴠᴡ\u0000ʏᴢ"

/** Map "fancy" Unicode letters (𝘴𝘭𝘰𝘸𝘦𝘥, 𝐁𝐎𝐋𝐃 …) that YouTube titles love back to plain ASCII. */
fun plainText(s: String): String {
    val out = StringBuilder()
    var i = 0
    while (i < s.length) {
        val cp = s.codePointAt(i)
        i += Character.charCount(cp)
        when (cp) {
            in 0x1D400..0x1D6A3 -> { val k = (cp - 0x1D400) % 52; out.append(if (k < 26) 'A' + k else 'a' + (k - 26)) }
            in 0x1D7CE..0x1D7FF -> out.append('0' + (cp - 0x1D7CE) % 10)
            in 0xFF01..0xFF5E -> out.append((cp - 0xFEE0).toChar()) // fullwidth Ａ
            else -> {
                val sc = if (cp < 0x10000) SMALL_CAPS.indexOf(cp.toChar()) else -1
                if (sc >= 0 && cp != 0) out.append('A' + sc) else out.appendCodePoint(cp)
            }
        }
    }
    return out.toString()
}

/** Lowercased artist without what YouTube channels add ("Samara Officiel", "X - Topic", "XVEVO", "Official X"). */
fun artistKey(a: String): String {
    var s = a.lowercase().trim()
    s.removePrefix("official ").let { if (it != s) s = it.trim() }
    for (suffix in listOf(" - topic", "vevo", " officiel", " official", " music", " tv")) {
        if (s.endsWith(suffix)) s = s.removeSuffix(suffix).trim()
    }
    return s
}

private fun words(s: String) = " " + s.lowercase().map { if (it.isLetterOrDigit()) it else ' ' }.joinToString("").split(' ').filter { it.isNotEmpty() }.joinToString(" ") + " "

/** Is `t` in genre `g`? Whole words in its title and artist line ("phonk" matches "Brazilian Phonk Mix", not "Phonky Town"). */
fun inGenre(t: Track, g: String): Boolean {
    val w = words(g)
    return w.trim().length >= 2 && words("${t.title} ${t.artist}").contains(w)
}

/** Is `t` by the artist with key `a`? Checks the channel and the "Artist - Song" title. */
fun byArtist(t: Track, a: String): Boolean {
    if (a.length < 3) return false
    val title = t.title.lowercase()
    return artistKey(t.artist) == a || title.startsWith("$a ") ||
        listOf("- ", ", ", "& ", "ft. ", "feat. ", "x ").any { title.contains("$it$a") }
}

/** A playlist as an M3U file other players open: YouTube and radio by URL, files by their content address. */
fun toM3u(tracks: List<Track>): String = buildString {
    append("#EXTM3U\n")
    for (t in tracks) {
        val at = if (t.isYouTube) "https://www.youtube.com/watch?v=${t.ref}" else t.ref
        val secs = t.duration?.roundToLong() ?: -1 // -1: unknown length, per the format
        append("#EXTINF:$secs,${t.artist} - ${t.title}\n$at\n")
    }
}

/** Long enough to be a mix or a set: these pick up where you stopped. */
const val LONG = 20 * 60.0

/** Notes about the upload, not the song: "(Official Video)" goes, "(Remix)" or "(feat. X)" stays. */
private val NOTES = setOf("official", "video", "audio", "lyrics", "lyric", "visualizer", "hd", "4k", "mv", "officiel", "clip")

/** Title and artist as shown: YouTube's "Artist - Song (Official Video)" by "ArtistVEVO" becomes "Song" by "Artist". Port of main.rs's `shown`. */
fun shown(t: Track): Pair<String, String> {
    if (!t.isYouTube) return t.title to t.artist
    val artist = t.artist.removeSuffix(" - Topic")
    val title = StringBuilder()
    var rest = t.title
    while (true) {
        val open = rest.indexOfAny(charArrayOf('(', '[')).takeIf { it >= 0 } ?: break
        val close = rest.indexOfAny(charArrayOf(')', ']'), open).takeIf { it >= 0 } ?: break
        val note = rest.substring(open + 1, close).lowercase().split(Regex("[^\\p{L}\\p{N}]+")).any { it in NOTES }
        title.append(rest, 0, if (note) open else close + 1)
        rest = rest.substring(close + 1)
    }
    title.append(rest)
    val clean = title.split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")
    fun same(a: String) = a.isNotBlank() && artistKey(a) == artistKey(artist)
    // "Artist - Song", and the other way round ("Numb – Linkin Park"), with any dash
    val parts = listOf(" - ", " – ", " — ").firstNotNullOfOrNull { d -> clean.indexOf(d).takeIf { it >= 0 }?.let { clean.substring(0, it) to clean.substring(it + d.length) } }
    return when {
        parts != null && same(parts.first) && parts.second.isNotBlank() -> parts.second.trim() to parts.first.trim()
        parts != null && same(parts.second) && parts.first.isNotBlank() -> parts.first.trim() to parts.second.trim()
        clean.isEmpty() -> t.title to artist
        else -> clean to artist
    }
}

/** Library songs whose title or artist contains `q`, once each. */
fun findIn(lists: Sequence<List<Track>>, q: String): List<Track> {
    val needle = q.lowercase()
    val seen = HashSet<String>()
    return lists.flatten().filter { !it.isRadio && "${it.title} ${it.artist}".lowercase().contains(needle) && seen.add(it.key) }.take(50).toList()
}

enum class Sort { Title, Artist, Time }

/** Indices of `list` in the order a sort asks for; null keeps the list's own order. */
fun sortIdx(list: List<Track>, idx: List<Int>, sort: Pair<Sort, Boolean>?): List<Int> {
    val (by, desc) = sort ?: return idx
    val sorted = when (by) {
        Sort.Title -> idx.sortedBy { shown(list[it]).first.lowercase() }
        Sort.Artist -> idx.sortedBy { shown(list[it]).second.lowercase() }
        Sort.Time -> idx.sortedBy { list[it].duration ?: 0.0 }
    }
    return if (desc) sorted.reversed() else sorted
}
