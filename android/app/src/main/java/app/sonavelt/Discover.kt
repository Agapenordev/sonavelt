// Discover: everything you listen to, as artists, songs and albums. Who sings a song, artist photos and
// artists like yours (Deezer's public catalog), and releases by the artists you play, with their songs
// from YouTube Music once opened. Port of discover.rs and the album and artist parts of sources.rs.
// The network functions block: call them from Dispatchers.IO.
package app.sonavelt

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.Serializable
import org.json.JSONObject
import java.io.File
import java.io.IOException

private val SEPARATORS = listOf(" x ", " & ", ", ", " feat. ", " feat ", " ft. ", " ft ", " vs ")

/** "A" of "A x B", "A & B", "A feat. B". */
fun mainName(who: String): String {
    val lower = who.lowercase()
    val cut = SEPARATORS.mapNotNull { lower.indexOf(it).takeIf { i -> i >= 0 } }.minOrNull()
    return (cut?.let { who.substring(0, it) } ?: who).trim()
}

/** Whether a name lists more than one artist. */
private fun credits(who: String) = who.lowercase().let { l -> SEPARATORS.any { it in l } }

/** The two sides of "A - B (extra)", B without what follows it. */
private fun dashed(title: String): Pair<String, String>? {
    val (a, b) = listOf(" - ", " – ", " — ").firstNotNullOfOrNull { d -> title.indexOf(d).takeIf { it >= 0 }?.let { title.substring(0, it) to title.substring(it + d.length) } } ?: return null
    val end = listOf(" // ", " (", " [", " {", " | ", " - ", " – ", " — ", " :").mapNotNull { b.indexOf(it).takeIf { i -> i >= 0 } }.minOrNull()
    return a.trim() to (end?.let { b.substring(0, it) } ?: b).trim()
}

/** How often each artist turns up in `songs`, before a title's dash or as the channel. */
fun singers(songs: List<Track>): Map<String, Int> {
    val known = HashMap<String, Int>()
    for (t in songs) {
        val (title, artist) = shown(t)
        for (name in listOfNotNull(dashed(title)?.first, artist)) known.merge(artistKey(mainName(name)), 1, Int::plus)
    }
    return known
}

/** Who sings a song: in "Lady Gaga - Applause (slowed)" on someone else's channel, the side of the dash
 *  that `known` names more often, else the channel. Only the main artist of "A x B" or "A feat. B". */
fun singer(t: Track, known: Map<String, Int> = emptyMap()): String {
    val (title, artist) = shown(t)
    fun seen(name: String) = known[artistKey(mainName(name))] ?: 0
    val named = dashed(title)?.let { (a, b) ->
        // "Con Calma - Daddy Yankee & Snow": with neither side known, the side with a credit is the artists
        if (seen(b) > seen(a) || (seen(b) == seen(a) && credits(b) && !credits(a))) b else a
    } ?: title.indexOf('-').takeIf { it >= 0 }?.let { title.substring(0, it).trim() }?.takeIf { seen(it) > 0 }
    val who = named?.takeIf { t.isYouTube && it.isNotEmpty() && it.codePointCount(0, it.length) <= 40 } ?: artist.trim()
    return mainName(who)
}

/** Group `songs` by `by` (key and name), biggest group first, keeping each group's songs in order. */
fun group(songs: List<Track>, by: (Track) -> Pair<String, String>?): List<Pair<String, List<Track>>> {
    val groups = LinkedHashMap<String, Pair<String, MutableList<Track>>>()
    for (t in songs) {
        val (key, name) = by(t) ?: continue
        groups.getOrPut(key) { name to mutableListOf() }.second += t
    }
    return groups.values.sortedByDescending { it.second.size }.map { it.first to it.second }
}

/** Each shelf's first song, then each one's second, and so on, without the ones in `have` or twice,
 *  nor long chart compilations, which are videos, not songs. */
fun fresh(shelves: List<List<Track>>, have: Set<String>): List<Track> {
    val seen = have.toHashSet()
    val longest = shelves.maxOfOrNull { it.size } ?: 0
    return (0 until longest).flatMap { i -> shelves.mapNotNull { it.getOrNull(i) } }
        .filter { !it.isRadio && (it.duration ?: 0.0) < 480 && seen.add(it.key) }
}

// ---------- artists ----------

/** An artist as Deezer's public catalog knows them: the name as they write it and a photo. */
@Serializable
data class ArtistInfo(val name: String, val photo: String, val id: Long, val fans: Long)

fun ArtistInfo.photoTrack() = picture(photo, name, name)

/** Asks Deezer's public catalog; null when it didn't answer. Asked too often it says so for a few seconds, which must
 *  not pass for "nothing found". */
private fun deezer(url: String): JSONObject? {
    for (wait in listOf(2_000L, 4_000L, 0L)) {
        val body = fetchBytes(url, 10_000)?.let { runCatching { JSONObject(String(it)) }.getOrNull() } ?: return null
        if (body.optJSONArray("data") != null) return body
        if (body.optJSONObject("error")?.optInt("code") != 4) return null
        Thread.sleep(wait)
    }
    return null
}

/** So many artists are looked up at a time. */
private const val PHOTOS = 30

/** Photos for these artists, by `artistKey`; null for a name that isn't a known artist (a channel, an
 *  uploader). Kept in the cache folder; a failed lookup is tried again next time. The names left for the next time come too. */
fun artistPhotos(cache: File, names: List<String>): Pair<Map<String, ArtistInfo?>, List<String>> {
    fun read(name: String) = runCatching { Library.json.decodeFromString<Map<String, ArtistInfo?>>(File(cache, name).readText()) }.getOrNull()
    val file = File(cache, "artists-v3.json")
    // v2 also kept artists as unknown when Deezer had only been asked too often: those are asked for again
    val saved = (read(file.name) ?: read("artists-v2.json").orEmpty().filterValues { it != null }).toMutableMap()
    val unknown = names.filter { artistKey(it) !in saved }.distinctBy(::artistKey)
    val missing = unknown.take(PHOTOS)
    val found = runBlocking(Dispatchers.IO) {
        missing.chunked(6).flatMap { batch ->
            batch.map { name -> async { runCatching { artistKey(name) to findArtist(name) }.getOrNull() } }.awaitAll()
        }.filterNotNull()
    }
    if (found.isNotEmpty()) {
        saved += found
        runCatching { file.parentFile?.mkdirs(); file.writeText(Library.json.encodeToString(saved)) }
    }
    return names.map(::artistKey).filter { it in saved }.associateWith { saved[it] } to unknown.drop(PHOTOS)
}

/** Null for a name Deezer doesn't know; throws when it didn't answer. */
private fun findArtist(name: String): ArtistInfo? {
    fun find(q: String) = artistMatch(deezer(query("https://api.deezer.com/search/artist", "q" to q, "limit" to "5")) ?: throw IOException("Deezer didn't answer"), q)
    // as the channel calls itself Deezer finds nothing: "LanaDelReyVEVO"
    return find(name) ?: artistKey(name).takeIf { it != name.lowercase() }?.let(::find)
}

/** The best-known artist of exactly that name with a real photo; a stranger with the same name
 *  and a handful of fans would put the wrong face on the page. */
fun artistMatch(body: JSONObject, name: String): ArtistInfo? {
    fun same(a: String) = a.filter { it.isLetterOrDigit() }.lowercase()
    val data = body.optJSONArray("data") ?: return null
    return (0 until data.length()).mapNotNull { artistInfo(data.getJSONObject(it)) }.filter { same(it.name) == same(name) && it.fans >= 1000 }.maxByOrNull { it.fans }
}

fun artistInfo(a: JSONObject): ArtistInfo? {
    val photo = a.optString("picture_xl").ifEmpty { return null }
    // artists without a photo get Deezer's grey silhouette, whose address has no image id
    if ("/artist//" in photo) return null
    val name = a.optString("name").ifEmpty { return null }
    return ArtistInfo(name, photo, a.optLong("id").takeIf { it > 0 } ?: return null, a.optLong("nb_fan"))
}

/** Artists like yours, each with the one of yours that led to it: first those several of yours lead
 *  to, then the best known. `yours` is (Deezer id, name), most played first. */
fun relatedArtists(yours: List<Pair<Long, String>>): List<Pair<ArtistInfo, String>> {
    val lists = runBlocking(Dispatchers.IO) {
        yours.take(12).map { (id, _) ->
            async {
                val data = deezer("https://api.deezer.com/artist/$id/related?limit=12")?.optJSONArray("data")
                data?.let { d -> (0 until d.length()).mapNotNull { artistInfo(d.getJSONObject(it)) } }.orEmpty()
            }
        }.awaitAll()
    }
    return rankRelated(lists, yours)
}

fun rankRelated(lists: List<List<ArtistInfo>>, yours: List<Pair<Long, String>>): List<Pair<ArtistInfo, String>> {
    data class Tally(val a: ArtistInfo, val because: String, var n: Int)
    val tally = mutableListOf<Tally>()
    for ((list, mine) in lists.zip(yours)) for (a in list) {
        if (yours.any { it.first == a.id }) continue
        tally.firstOrNull { it.a.id == a.id }?.let { it.n++ } ?: tally.add(Tally(a, mine.second, 1))
    }
    return tally.sortedWith(compareByDescending<Tally> { it.n }.thenByDescending { it.a.fans }).take(24).map { it.a to it.because }
}

// ---------- albums ----------

/** A release by one of the artists you play: from Deezer's catalog, with its songs from YouTube Music once opened. */
@Serializable
data class AlbumPick(
    val title: String,
    val artist: String,
    val tracks: List<Track> = emptyList(),
    /** "Album", "EP" or "Single" */
    val kind: String = "Album",
    val cover: String? = null,
    val year: String = "",
) {
    fun coverTrack() = cover?.let { picture(it, title, artist) }
}

/** One artist's releases, and when they were asked for. */
@Serializable
private class SavedAlbums(val at: Long, val albums: List<AlbumPick>)

/** How many artists' albums are asked for at once. */
private const val ALBUM_ARTISTS = 10

/** Albums for you: everything these artists released, from Deezer, ten artists at once. Each artist's are kept in the cache
 *  folder, so when who you play changes only the new ones are asked for; what's kept stands in when Deezer can't be reached.
 *  With it, whether there are artists left to ask for: a few come at a time, so a page can fill in. */
fun albumsFor(cache: File, artists: List<String>): Pair<List<AlbumPick>, Boolean> {
    val file = File(cache, "albums-v5.json")
    val kept = runCatching { Library.json.decodeFromString<Map<String, SavedAlbums>>(file.readText()) }.getOrDefault(emptyMap()).toMutableMap()
    val now = System.currentTimeMillis()
    // a day for who you play most, whose new ones you'd miss first, and a week for the others
    val due = artists.filterIndexed { n, a -> kept[artistKey(a)].let { it == null || now - it.at >= if (n < ALBUM_ARTISTS) DAY_MS else 7 * DAY_MS } }
    val some = due.take(ALBUM_ARTISTS)
    val known = artistPhotos(cache, some).first
    val found = runBlocking(Dispatchers.IO) {
        known.map { (key, a) ->
            async {
                // one Deezer doesn't know has none, which is worth keeping too
                if (a == null) return@async key to SavedAlbums(now, emptyList())
                deezer("https://api.deezer.com/artist/${a.id}/albums?limit=300")?.takeIf { it.has("data") }?.let { key to SavedAlbums(now, releasesFrom(it, a.name)) }
            }
        }.awaitAll().filterNotNull()
    }
    if (found.isNotEmpty()) {
        kept += found
        kept.values.removeAll { now - it.at > 30 * DAY_MS }
        runCatching { file.parentFile?.mkdirs(); file.writeText(Library.json.encodeToString<Map<String, SavedAlbums>>(kept)) }
    }
    // artists you play less come below, so what's on the page stays where it is while they arrive
    val albums = artists.chunked(ALBUM_ARTISTS).flatMap { few -> mixArtists(few.mapNotNull { kept[artistKey(it)]?.albums }) }
    return albums.distinctBy { it.title.lowercase() } to (due.size > some.size && found.size == some.distinctBy(::artistKey).size)
}

const val DAY_MS = 24 * 3600_000L

/** An artist's albums, EPs and singles from a Deezer artist/albums page, best known first; editions of one
 *  release count once, compilations not at all. */
fun releasesFrom(body: JSONObject, artist: String): List<AlbumPick> {
    val data = body.optJSONArray("data") ?: return emptyList()
    val all = (0 until data.length()).map { data.getJSONObject(it) }.mapNotNull { r ->
        val kind = when (r.optString("record_type")) { "album" -> "Album"; "ep" -> "EP"; "single" -> "Single"; else -> return@mapNotNull null }
        val title = r.optString("title").ifEmpty { return@mapNotNull null }
        val cover = r.optString("cover_xl").takeIf { it.startsWith("https://") }
        r.optLong("fans") to AlbumPick(withoutEdition(title), artist, kind = kind, cover = cover, year = r.optString("release_date").take(4))
    }.sortedByDescending { it.first }
    val picks = mutableListOf<AlbumPick>()
    for ((_, a) in all) if (picks.none { it.title.equals(a.title, ignoreCase = true) }) picks += a
    return picks
}

/** "Born This Way (International Special Edition Version)" is Born This Way. */
fun withoutEdition(title: String): String {
    var t = title.trim()
    while (true) {
        val open = when {
            t.endsWith(')') -> t.lastIndexOf('(')
            t.endsWith(']') -> t.lastIndexOf('[')
            else -> -1
        }
        if (open <= 0) return t
        t = t.substring(0, open).trimEnd()
    }
}

/** Each artist's best release, then each one's second, and so on, so every artist shows near the top; each title once. */
fun mixArtists(found: List<List<AlbumPick>>): List<AlbumPick> {
    val ranked = found.flatMapIndexed { who, list -> list.mapIndexed { order, a -> Triple(order, who, a) } }.sortedWith(compareBy({ it.first }, { it.second }))
    val albums = mutableListOf<AlbumPick>()
    for ((_, _, a) in ranked) if (albums.none { it.title.equals(a.title, ignoreCase = true) }) albums += a
    return albums
}

/** The release of that name by that artist, else one with an edition after its name ("Harlequin (Deluxe)"), else one of the
 *  same name and year whose artist is spelled a little differently ("Fairuz", "Fairouz") or a soundtrack's "Various
 *  Artists". Else none: another album would play the wrong songs. */
fun closestRelease(found: List<Release>, album: AlbumPick): Release? {
    fun plain(t: String) = t.filter { it.isLetterOrDigit() }.lowercase()
    fun sounds(t: String) = plain(t).filter { it !in "aeiouy" }
    val want = plain(album.title).ifEmpty { return null }
    val key = artistKey(album.artist)
    return found.mapNotNull { r ->
        val edition = plain(r.title) != want
        if (edition && plain(withoutEdition(r.title)) != want) return@mapNotNull null
        val theirs = artistKey(r.artist) == key || r.artist.split(',', '&').any { artistKey(it) == key }
        val alike = r.year == album.year && (r.artist == "Various Artists" || sounds(r.artist) == sounds(album.artist))
        if (theirs || alike) Triple(!theirs, edition, r.kind != album.kind) to r else null
    }.minWithOrNull(compareBy({ it.first.first }, { it.first.second }, { it.first.third }))?.second
}

/** The songs of a release, from the YouTube Music album of that name; none when it isn't there. Kept in the cache folder. */
fun albumTracks(cache: File, album: AlbumPick): List<Track> {
    val file = File(cache, "album-songs.json")
    val saved = runCatching { Library.json.decodeFromString<Map<String, List<Track>>>(file.readText()) }.getOrDefault(emptyMap()).toMutableMap()
    val key = "${artistKey(album.artist)}/${album.title.lowercase()}"
    saved[key]?.let { return it }
    val release = closestRelease(Videos.releases("${album.artist} ${album.title}"), album) ?: return emptyList()
    val tracks = Videos.playlist(release.list).second.map { c ->
        // some of an artist's songs are under their name and label: "Ice Cube / Cubevision"
        Track(c.title, if (c.channel.startsWith(album.artist, ignoreCase = true)) album.artist else c.channel, "y:${c.id}", c.length, album = album.title)
    }
    if (tracks.isNotEmpty()) {
        saved[key] = tracks
        runCatching { file.parentFile?.mkdirs(); file.writeText(Library.json.encodeToString(saved)) }
    }
    return tracks
}
