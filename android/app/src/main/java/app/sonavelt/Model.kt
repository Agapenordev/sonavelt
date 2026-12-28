// Tracks and the persisted user library (favorites, playlists, play counts). Port of library.rs.
package app.sonavelt

import kotlinx.serialization.Serializable
import kotlinx.serialization.Transient
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.jsonObject
import java.io.File
import java.io.IOException
import java.util.TreeMap
import kotlin.math.roundToLong

/** How many songs Recently played keeps, and as many of your files. */
const val RECENT = 50
/** How many videos the history keeps. */
const val WATCHED = 1000

/** `src` is the track's key and its source in one: "y:<video id>", "r:<stream url>", "l:<content uri>" or "s:<your server's id>". */
@Serializable
data class Track(
    val title: String,
    val artist: String,
    val src: String,
    val duration: Double? = null,
    /** Artwork: radio logo candidates, space-separated (listed logo, then the station's website), or a server's id for the cover. */
    val art: String? = null,
    /** The album, when known (Spotify albums you import, albums opened on Discover). */
    val album: String? = null,
) {
    val key get() = src
    val isRadio get() = src.startsWith("r:")
    val isYouTube get() = src.startsWith("y:")
    val isServer get() = src.startsWith("s:")
    /** Yours alone, a file or a song on your server: your other devices can't be sent it. */
    val isLocal get() = src.startsWith("l:") || isServer
    /** A picture standing in for a song: an artist's photo or a release's cover, by address. */
    val isPicture get() = src.startsWith("p:")
    /** A video's still, whole. */
    val isStill get() = src.startsWith("v:")
    /** Video id, stream url or content uri, without the prefix. */
    val ref get() = src.substring(2)
}

@Serializable enum class Background { Aura, BlurredCover, Solid }
@Serializable enum class Palette { Artwork, Midnight, Ember, Forest, Rose, Mono }
@Serializable enum class Eq { Off, Bass, Vocal, Bright }

/** The equalizer of an output that isn't used now. */
@Serializable
data class EqSetup(val on: Boolean, val gains: List<Float>)

@Serializable
data class Settings(
    val background: Background = Background.Aura,
    val palette: Palette = Palette.Artwork,
    val brightness: Float = 0.55f,
    val motion: Boolean = true,
    val beat: Boolean = true,
    val uiScale: Float = 1f,
    /** Your artists on Discover from A to Z, not those you play most first. */
    val artistsByName: Boolean = false,
    /** Even out loudness between songs. */
    val level: Boolean = true,
    /** The equalizer's preset, as 0.10 and before kept it: it holds until the bands or the switch are touched. */
    val eq: Eq = Eq.Off,
    /** Its ten bands, and whether it's on. */
    val eqCurve: List<Float>? = null,
    val eqOn: Boolean? = null,
    /** Presets of your own. */
    val eqSaved: Map<String, List<Float>> = emptyMap(),
    /** What evens out each pair of headphones, by the name it connects with. */
    val headphones: Map<String, Headphones> = emptyMap(),
    /** What the sound came out of last, "" for the phone's speaker, and the curves of the outputs used before. */
    val eqOutput: String? = null,
    val eqOutputs: Map<String, EqSetup> = emptyMap(),
    /** Jump over the parts of music videos that aren't music, as marked on SponsorBlock. */
    val skipOfftopic: Boolean = true,
    /** Playback speed for songs (pitch kept); stations always play at 1. */
    val speed: Float = 1f,
    /** When the queue ends, go on with similar songs. */
    val keepPlaying: Boolean = true,
    /** Ask Return YouTube Dislike how many disliked a video. */
    val dislikes: Boolean = true,
    /** Watch videos without keeping them in the history. */
    val pauseHistory: Boolean = false,
    /** Which sides are there; null until asked, and then both are. */
    val sides: Sides? = null,
    /** With both sides there, the app opens on YouTube instead of music. */
    val opensYoutube: Boolean = false,
) {
    val music get() = sides != Sides.YouTube
    val youtube get() = sides != Sides.Music
    val startsOnYoutube get() = youtube && (opensYoutube || !music)
    val equalizes get() = eqOn ?: (eq != Eq.Off)
    val gains get() = eqCurve?.takeIf { it.size == BANDS.size } ?: PRESETS.firstOrNull { it.first == eq.name }?.second ?: FLAT
    /** On, and not flat: something is different with it. */
    fun eqHeard(output: String?) = equalizes && (output in headphones || gains.any { it != 0f })

    /** The sound comes out of something else now: its own curve, as it was left there. One that's new keeps this one. */
    fun eqGoesTo(output: String?): Settings {
        val to = output.orEmpty()
        if (eqOutput == to) return this
        if (eqOutput == null) return copy(eqOutput = to)
        val kept = eqOutputs + (eqOutput to EqSetup(equalizes, gains))
        val new = kept[to] ?: EqSetup(equalizes, gains)
        return copy(eqOutput = to, eqOutputs = kept, eqOn = new.on, eqCurve = new.gains)
    }

    /** The equalizer in a few words: its preset, and your headphones. */
    fun eqSaid(output: String?): String {
        if (!eqHeard(output)) return ""
        val name = (PRESETS + eqSaved.toList()).firstOrNull { it.second == gains }?.first ?: "Custom"
        val pair = headphones[output]?.name ?: return name
        return if (name == "Flat") pair else "$name · $pair"
    }
}

/** What Sonavelt is used for: a side that isn't is out of sight and does nothing. */
@Serializable enum class Sides { Both, Music, YouTube }

/** Your name and picture (a small square JPEG in base64), the same on every device you sync. */
@Serializable
data class Profile(val name: String = "", val picture: String = "")

/** A playlist of videos. */
@Serializable
data class VideoList(val id: String, val name: String = "", val clips: List<Clip> = emptyList())

/** What you've told Sonavelt you don't want, so recommendations stop offering it. */
@Serializable
data class Feedback(
    val unliked: MutableList<Track> = mutableListOf(),
    val hidden: MutableList<String> = mutableListOf(),
    val hiddenArtists: MutableList<String> = mutableListOf(),
    val hiddenGenres: MutableList<String> = mutableListOf(),
    val hiddenVideos: MutableList<String> = mutableListOf(),
    /** Channels whose videos aren't recommended, by id. */
    val hiddenChannels: MutableList<String> = mutableListOf(),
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
    /** The same on the YouTube side. */
    val videoSearches: MutableList<String> = mutableListOf(),
    /** Videos you watched, newest first. */
    val watched: MutableList<Clip> = mutableListOf(),
    /** Videos saved for later and ones you liked, newest first. */
    val watchLater: MutableList<Clip> = mutableListOf(),
    val liked: MutableList<Clip> = mutableListOf(),
    val disliked: MutableList<String> = mutableListOf(),
    /** Your playlists of videos, newest first. */
    val videoLists: MutableList<VideoList> = mutableListOf(),
    /** Channels you subscribed to, newest first. */
    val channels: MutableList<Channel> = mutableListOf(),
    /** The subtitles you turned on ("en", or "en:auto" for those YouTube heard), empty when they're off. */
    var videoSubtitles: String = "",
    /** The picture quality you chose (720 for 720p); 0 for the usual. */
    var videoQuality: Int = 0,
    /** Set for a new library; the first-run tour clears it. */
    var tourPending: Boolean = false,
    /** The button that switches between music and YouTube was pointed out. */
    var switchShown: Boolean = false,
    /** The version whose "What's new" was opened; a newer build shows its notes as unread. */
    var seenVersion: String = "",
    /** A playlist's own picture, by playlist name: the cover of an imported Spotify playlist. */
    val covers: MutableMap<String, String> = mutableMapOf(),
    /** Each playlist's sync id, by playlist name. */
    var playlistIds: MutableMap<String, String> = TreeMap(),
    /** Playlists pinned on a desktop. No pins here: kept so a sync doesn't unpin them there. */
    var pinned: MutableSet<String> = mutableSetOf(),
    var profile: Profile = Profile(),
    /** Songs to keep on this phone, to play offline: here once they have a file (`Downloads`). */
    val downloads: MutableList<Track> = mutableListOf(),
) {
    /** The file was there but couldn't be read: sync must not take this empty library for yours nor save over the file, until it is set aside. */
    @Volatile @Transient var loadFailed = false
    /** Synced fields `library.json` doesn't have at all, not even empty: a Sonavelt from before them saved it. */
    @Transient var dropped = emptySet<String>()

    /** What a playlist's tile shows: its own picture, else its first four songs' covers. */
    fun playlistCovers(name: String): List<Track> =
        covers[name]?.let { listOf(picture(it, name)) } ?: playlists[name].orEmpty().take(4)

    /** The playlist of videos with this name, made when there is none. */
    fun videoList(name: String): VideoList = videoLists.firstOrNull { it.name == name } ?: VideoList(newPlaylistId(), name).also { videoLists.add(0, it) }

    fun changeList(id: String, change: (VideoList) -> VideoList) { videoLists.replaceAll { if (it.id == id) change(it) else it } }

    /** Adds what a file brought, without what's here already. */
    fun bring(b: Brought) {
        channels += b.channels.filter { c -> channels.none { it.id == c.id } }
        // the first of the file ends up first
        for ((name, clips) in b.lists.asReversed()) changeList(videoList(name).id) { l -> l.copy(clips = (l.clips + clips).distinctBy { it.id }) }
        for ((to, new) in listOf(watchLater to b.later, liked to b.liked, watched to b.watched)) to.map { it.id }.toSet().let { known -> to += new.filter { it.id !in known } }
        val seen = b.watched.associate { it.id to it.seen }
        watched.replaceAll { c -> if (c.seen == 0L) c.copy(seen = seen[c.id] ?: 0) else c }
        val all = byTime(watched)
        watched.clear()
        watched += all.take(WATCHED)
    }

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

    /** Gone with everything kept by its name, so a new playlist with that name starts afresh. */
    /** The new name, or null when it's empty or taken. */
    fun renamePlaylist(from: String, to: String): String? {
        val name = to.trim()
        if (name.isEmpty() || name in playlists) return null
        playlists[name] = playlists.remove(from) ?: return null
        covers.remove(from)?.let { covers[name] = it }
        if (pinned.remove(from)) pinned.add(name)
        playlistIds.remove(from)?.let { playlistIds[name] = it }
        return name
    }

    fun deletePlaylist(name: String) {
        playlists.remove(name)
        covers.remove(name)
        pinned.remove(name)
        playlistIds.remove(name)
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
        // your files count apart: they don't sync, and shouldn't push out what does
        val kept = HashMap<Boolean, Int>()
        recent.removeAll { kept.merge(it.isLocal, 1, Int::plus)!! > RECENT }
    }

    /** Remove a song from your history and everything it taught the recommendations. */
    fun forget(t: Track) {
        recent.removeAll { it.src == t.src }
        plays.remove(t.key)
        listened.remove(t.key)
        positions.remove(t.key)
        feedback.skips.remove(t.key)
    }

    /** Remember a search, newest first, once each; links aren't searches. False when nothing changed. */
    fun searched(q: String, kept: MutableList<String> = searches): Boolean {
        if (q.startsWith("http")) return false
        kept.removeAll { it.equals(q, ignoreCase = true) }
        kept.add(0, q)
        while (kept.size > 8) kept.removeAt(kept.lastIndex)
        return true
    }

    /** You listened long enough for it to count, like Spotify's 30 seconds. */
    fun listenedTo(t: Track) { plays.merge(t.key, 1, Int::plus) }

    /** Every saved copy of a track, to fix a moved station everywhere. */
    fun allSaved(): Sequence<MutableList<Track>> = sequenceOf(favorites, recent) + playlists.values.asSequence()

    companion object {
        val json = Json { ignoreUnknownKeys = true; encodeDefaults = true; coerceInputValues = true }

        fun load(file: File): Library {
            val lib = if (!file.exists()) Library()
            else runCatching {
                val saved = json.parseToJsonElement(file.readText()).jsonObject
                json.decodeFromJsonElement<Library>(saved).apply { dropped = setOf("pinned", "profile", "channels") - saved.keys }
            }.getOrElse { Library().apply { loadFailed = true } }
            lib.playlists = TreeMap(lib.playlists) // sorted by name, like the desktop's BTreeMap
            return lib
        }
    }
}

/** Writes `text` to a temporary file, then renames it over `file`, so a crash mid-write never leaves half a file,
 * and a phone that dies right after never an empty one. */
fun writeAtomic(file: File, text: String) {
    val tmp = File(file.path + ".tmp")
    try {
        tmp.outputStream().use { it.write(text.toByteArray()); it.fd.sync() }
        if (!tmp.renameTo(file)) throw IOException("Couldn't replace ${file.name}")
    } catch (e: Exception) {
        tmp.delete()
        throw e
    }
}

/** Moves a file that couldn't be read to a free name beside it, so an older copy stays: `library.unreadable.json`, then `library.unreadable-2.json`. */
fun keepUnreadable(file: File): Boolean {
    val name = file.nameWithoutExtension + ".unreadable"
    return file.renameTo(generateSequence(1) { it + 1 }.map { File(file.parentFile, if (it == 1) "$name.json" else "$name-$it.json") }.first { !it.exists() })
}

/** After `lib` failed to load from `file`: saves an empty sync snapshot with `resetSnapshot`, then moves the file to
 *  `library.unreadable.json`, in that order, so no launch can find an empty library beside a full snapshot, which would
 *  remove every song from your other devices. Clears `loadFailed` only when both worked; else the next launch tries again. */
fun setAsideUnreadable(lib: Library, file: File, resetSnapshot: () -> Throwable?): Throwable? {
    lib.loadFailed = true
    resetSnapshot()?.let { return it }
    if (file.exists() && !keepUnreadable(file)) return IOException("Couldn't move ${file.name} aside")
    lib.loadFailed = false
    return null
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
    // "Artist - Song", also with others beside the artist ("A ft. B - Song"): "Blue Monday" isn't by "blue"
    val credit = listOf(" - ", " – ", " — ", ": ").map { title.indexOf(it) }.filter { it >= 0 }.minOrNull()?.let { title.take(it) }.orEmpty()
    val rest = if (credit.startsWith(a)) credit.drop(a.length) else null
    val named = rest != null && (rest.isEmpty() || listOf(" ft", " feat", " (", " & ", ", ", " x ", " and ", " with ").any { rest.startsWith(it) })
    return artistKey(t.artist) == a || named ||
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

/** A picture (an artist's photo, a release's cover) as a track the artwork cache can load. */
fun picture(url: String, title: String, artist: String = "") = Track(title, artist, "p:$url")

/** A song to find on YouTube: title, artist and length in seconds when known. */
data class Wanted(val title: String, val artist: String, val secs: Double?)

/** The 11-character video id in a YouTube link (watch, youtu.be, shorts). */
fun youtubeId(url: String): String? {
    // the host decides: a `v=` in another site's link (a station's `?dev=`) is not a video
    val rest = url.substringAfter("://", url)
    val raw = rest.takeWhile { it !in "/?#" }
    val host = raw.lowercase()
    val after = rest.substring(raw.length)
    val part = when {
        host == "youtu.be" -> after.removePrefix("/")
        host != "youtube.com" && !host.endsWith(".youtube.com") -> return null
        after.startsWith("/shorts/") -> after.removePrefix("/shorts/")
        else -> after.substringAfter('?', "").split('&').firstOrNull { it.startsWith("v=") }?.removePrefix("v=") ?: return null
    }
    val id = part.split('&', '?', '#', '/').first()
    return id.takeIf { it.length == 11 && it.all { c -> c.isLetterOrDigit() && c.code < 128 || c == '-' || c == '_' } }
}

/** An M3U playlist: YouTube links and stations as they are; files, which only the computer that made it can
 *  open, as songs to look up on YouTube by their name. */
fun fromM3u(text: String): Pair<List<Track>, List<Wanted>> {
    val tracks = mutableListOf<Track>()
    val wanted = mutableListOf<Wanted>()
    var pending: Wanted? = null
    for (raw in text.lines()) {
        val line = raw.trim()
        if (line.isEmpty()) continue
        if (line.startsWith("#EXTINF:")) {
            val info = line.removePrefix("#EXTINF:")
            val rest = info.substringAfter(',', "")
            val dur = info.substringBefore(',').trim().toDoubleOrNull()?.takeIf { it > 0 }
            pending = if (" - " in rest) Wanted(rest.substringAfter(" - ").trim(), rest.substringBefore(" - ").trim(), dur) else Wanted(rest.trim(), "", dur)
            continue
        }
        if (line.startsWith('#')) continue
        val p = pending
        pending = null
        val id = youtubeId(line)
        when {
            id != null -> tracks += Track(p?.title?.ifEmpty { null } ?: line, p?.artist.orEmpty(), "y:$id", p?.secs)
            line.startsWith("http://") || line.startsWith("https://") -> tracks += Track(p?.title?.ifEmpty { null } ?: line, p?.artist.orEmpty(), "r:$line")
            else -> wanted += p?.takeIf { it.title.isNotEmpty() } ?: Wanted(line.substringAfterLast('/').substringAfterLast('\\').substringBeforeLast('.'), "", null)
        }
    }
    return tracks to wanted
}

/** One CSV line, with quoted fields and doubled quotes inside them. */
fun parseCsvRow(line: String): List<String> {
    val fields = mutableListOf<String>()
    val cur = StringBuilder()
    var quoted = false
    var i = 0
    while (i < line.length) {
        val c = line[i++]
        when {
            quoted && c == '"' && line.getOrNull(i) == '"' -> { cur.append('"'); i++ }
            quoted && c == '"' -> quoted = false
            quoted -> cur.append(c)
            c == '"' -> quoted = true
            c == ',' -> { fields += cur.toString(); cur.clear() }
            else -> cur.append(c)
        }
    }
    fields += cur.toString()
    return fields
}

/** The songs of a Spotify playlist export (Exportify and the like): title, artist and length. */
fun fromSpotifyCsv(text: String): List<Wanted> {
    val lines = text.lines().map { it.trim() }.filter { it.isNotEmpty() }
    val header = lines.firstOrNull() ?: return emptyList()
    val cols = parseCsvRow(header.trimStart('\uFEFF')).map { it.lowercase() }
    fun col(vararg names: String) = cols.indexOfFirst { c -> names.any { it in c } }.takeIf { it >= 0 }
    val titleI = col("track name", "title", "song") ?: return emptyList()
    val artistI = col("artist name", "artist")
    val durI = col("duration (ms)", "duration_ms")
    return lines.drop(1).mapNotNull { line ->
        val row = parseCsvRow(line)
        val title = row.getOrNull(titleI)?.trim()?.takeIf { it.isNotEmpty() } ?: return@mapNotNull null
        val artist = artistI?.let { row.getOrNull(it) }?.replace(";", ", ")?.trim().orEmpty()
        val dur = durI?.let { row.getOrNull(it) }?.trim()?.toDoubleOrNull()?.takeIf { it > 0 }?.div(1000)
        Wanted(title, artist, dur)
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
