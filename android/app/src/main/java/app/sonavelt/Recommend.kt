// Home page recommendations, modeled on how YouTube builds a home feed. Port of recommend.rs:
// interests from your listening, seeds per interest, YouTube Music's radio for every seed,
// ranking within each interest, then shelves. Cached, so Home opens instantly.
package app.sonavelt

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import java.io.File
import kotlin.math.ln
import kotlin.math.max
import kotlin.math.pow
import kotlin.math.roundToInt

private const val SONG_SEEDS = 5
private const val GENRE_SEEDS = 3
private const val MIX_LEN = 15
private const val MAX_AGE_SECS = 6 * 3600L
/** Seconds one play stands for in older history, recorded before listening time was. */
private const val PLAY_SECS = 180.0
/** A station needs this much listening before its genre becomes an interest. */
private const val STATION_SECS = 300.0

/** What a new library starts with: genres and what to search YouTube for, a few picked at random. */
private val STARTER_GENRES = listOf(
    "Pop" to "pop songs", "Hip hop" to "hip hop songs", "Rock" to "rock songs", "Indie" to "indie songs",
    "Dance & electronic" to "dance electronic songs", "R&B" to "r&b songs", "Latin" to "latin songs", "Soul" to "soul songs",
    "Jazz" to "jazz songs", "Lofi" to "lofi songs", "Synthwave" to "synthwave songs", "Country" to "country songs",
    "Afrobeats" to "afrobeats songs", "Reggae" to "reggae songs", "Metal" to "metal songs", "Classical" to "classical music",
)

/** Genre families: radio-browser tags that belong together. */
private val FAMILIES = listOf(
    "Dance & electronic" to setOf("dance", "electronic", "electronica", "electro", "house", "deep house", "edm", "techno", "trance", "bass", "club", "mashup", "#mashup", "remix", "dj"),
    "Chill & ambient" to setOf("chillout", "chill", "ambient", "downtempo", "lounge", "sensual vocals", "beach music", "atmospheric", "relax", "relaxing", "easy listening"),
    "Lofi" to setOf("lofi", "lo-fi", "lofi hip hop", "study", "beats"),
    "Jazz" to setOf("jazz", "smooth jazz", "swing", "bossa nova", "soul"),
    "Hip hop" to setOf("hiphop", "hip-hop", "hip hop", "rap", "trap", "rnb", "r&b"),
    "Rock" to setOf("rock", "alternative", "indie", "metal", "punk", "grunge"),
    "Synthwave" to setOf("synthwave", "retrowave", "darksynth", "chillsynth", "outrun", "80s"),
    "Classical" to setOf("classical", "orchestra", "piano", "baroque", "opera"),
    "Pop" to setOf("pop", "top 40", "top40", "hits", "charts", "dance pop"),
    "Latin" to setOf("latin", "latino", "reggaeton", "salsa", "bachata", "cumbia", "merengue"),
    "Country & folk" to setOf("country", "folk", "americana", "bluegrass"),
    "Reggae" to setOf("reggae", "dancehall", "ska", "dub"),
    "Oldies" to setOf("oldies", "60s", "70s", "classic hits", "golden oldies"),
)

@Serializable
data class Shelf(val title: String, val subtitle: String, val tracks: List<Track>)

@Serializable
data class Home(
    val madeAt: Long = 0,
    val shelves: List<Shelf> = emptyList(),
    /** Built from your listening (false: the starter page for a new library). */
    val seeded: Boolean = false,
    /** Why each pick is there, by track key ("Because you play Runaway"). */
    val why: Map<String, String> = emptyMap(),
    /** Playlists made for you, to play or save to your library. */
    val mixes: List<Shelf> = emptyList(),
) {
    fun stale() = shelves.isEmpty() || nowSecs() - madeAt > MAX_AGE_SECS
    fun newerThan(secs: Long) = nowSecs() - madeAt < secs
    /** Time for new picks: half an hour old, or made without a connection, which leaves only the stations. */
    fun due() = shelves.size <= 1 || !newerThan(1800)
    /** What to show after a rebuild: one that found only stations was offline, so the picks before it stay. */
    fun orKeep(old: Home) = if (shelves.size <= 1 && old.shelves.size > 1) old else this

    fun save(file: File) { runCatching { file.parentFile?.mkdirs(); file.writeText(Library.json.encodeToString(this)) } }

    companion object {
        fun load(file: File): Home = runCatching { Library.json.decodeFromString<Home>(file.readText()) }.getOrElse { Home() }
    }
}

fun nowSecs() = System.currentTimeMillis() / 1000

class Interest(
    val title: String,
    val subtitle: String,
    /** Share of your listening, 0..1. */
    var weight: Double,
    /** Seeds with their strength (0.5 to 1). */
    val seeds: List<Pair<Track, Double>>,
    /** Genre interests: songs heard on these stations ("Artist - Song"), newest first. */
    val songs: List<String>,
    /** Genre interests: stream URLs of your stations, most listened first. */
    val stations: List<String>,
)

/** What the recommender needs from the library, copied so it can run on a worker thread. */
class Taste(
    val interests: List<Interest>,
    /** Songs never to recommend: already yours, hidden or un-hearted. */
    val known: Set<String>,
    /** The same, as `song` keys: another upload of a song you know is not new. */
    val knownSongs: Set<String>,
    /** Your songs are slowed or sped-up versions, so those versions are welcome in picks. */
    val variants: Boolean,
    val blocked: List<String>,
    val genres: List<String>,
    /** Artists of songs you un-hearted: still possible, but pushed down. */
    val cooled: List<String>,
    /** Times each pick was shown on Home. */
    val shown: Map<String, Int>,
    /** Artists you've actually played: showing them again is never "ignored". */
    val heard: Set<String>,
    val radioTag: String?,
    /** Writing systems of the songs you have (see `scripts`). */
    val scripts: Set<String>,
)

/** A song's name short enough for a playlist title: "1986 - Lost in Lights – Vaporwave Night Drive" -> "1986 - Lost in Lights". */
fun radioName(t: Track): String {
    val cut = listOf(" // ", " | ", " – ", " (", " [").map { t.title.indexOf(it) }.filter { it >= 0 }.minOrNull() ?: t.title.length
    val name = t.title.substring(0, cut).trim()
    return if (name.codePointCount(0, name.length) > 32) name.take(31).trimEnd() + "…" else name
}

/** Who a song is really by: the "Artist - Song" part of the title when there is one, else the channel. */
fun who(t: Track): String {
    val i = t.title.indexOf(" - ")
    if (i >= 0) {
        val a = t.title.substring(0, i)
        if (a.isNotBlank() && a.length < 40) return artistKey(a)
    }
    return artistKey(t.artist)
}

/** Words in titles that name an upload, not a song. */
private val NOISE = setOf("official", "video", "audio", "lyrics", "lyric", "visualizer", "hd", "4k", "mv", "slowed", "reverb", "nightcore", "8d")

private fun splitWords(s: String) = s.split(Regex("[^\\p{L}\\p{N}]")).filter { it.isNotEmpty() }

/** One key for every upload of a song: the artist and the title without "(Official Video)", "[Lyrics]" or "slowed + reverb". */
fun song(t: Track): String {
    var depth = 0
    val bare = StringBuilder()
    for (c in t.title) when (c) {
        '(', '[' -> depth++
        ')', ']' -> depth--
        else -> if (depth <= 0) bare.append(c)
    }
    val b = bare.toString()
    val name = (if (" - " in b) b.substringAfter(" - ") else b).lowercase().replace("sped up", "")
    return who(t) + "|" + splitWords(name).filter { it !in NOISE }.joinToString(" ")
}

/** Words that mark an upload as something other than a song: pranks, vlogs, podcasts... */
private val NOT_MUSIC = setOf(
    "prank", "pranks", "vlog", "reaction", "reacts", "podcast", "episode", "interview", "trailer", "gameplay", "tutorial",
    "unboxing", "challenge", "comedy", "funny", "shorts", "news", "asmr", "review", "documentary", "movie", "sermon", "skit",
)

/** A song, not a clip that a Mix or search drifted into. */
fun music(t: Track) = splitWords("${t.title} ${t.artist}".lowercase()).none { it in NOT_MUSIC }

/** The non-Latin writing systems a text uses. */
fun scripts(s: String): Set<String> = (0 until s.length).map { s[it].code }.mapNotNull { c ->
    when (c) {
        in 0x0370..0x03FF -> "greek"
        in 0x0400..0x052F -> "cyrillic"
        in 0x0590..0x05FF -> "hebrew"
        in 0x0600..0x06FF, in 0x0750..0x077F -> "arabic"
        in 0x0900..0x0DFF -> "indic"
        in 0x0E00..0x0E7F -> "thai"
        in 0x1100..0x11FF, in 0xAC00..0xD7AF -> "korean"
        in 0x3040..0x30FF -> "japanese"
        in 0x4E00..0x9FFF -> "chinese"
        else -> null
    }
}.toSet()

/** Written in a script none of your songs use: a language you don't listen to. */
private fun foreign(t: Track, taste: Taste) = scripts("${t.title} ${t.artist}").any { it !in taste.scripts }

/** Slowed, sped-up and other remakes of a song. */
private fun variant(t: Track) = t.title.lowercase().let { title -> listOf("slowed", "reverb", "sped up", "nightcore", "8d", "karaoke", "instrumental").any { it in title } }

/** Seconds you really listened. Older history only has play counts: those count from three up. */
private fun listened(lib: Library, t: Track): Double = lib.listened[t.key] ?: (lib.plays[t.key] ?: 0).let { if (it >= 3) it * PLAY_SECS else 0.0 }

/** Name a song interest after the style its seeds share, the way YouTube labels a mix. */
private fun styleOf(seeds: List<Pair<Track, Double>>): String {
    fun share(words: List<String>) = seeds.count { (t, _) -> words.any { it in t.title.lowercase() } } * 2 > seeds.size
    return when {
        share(listOf("slowed", "reverb")) -> "Slowed + reverb"
        share(listOf("sped up", "nightcore")) -> "Sped up"
        share(listOf("lofi", "lo-fi")) -> "Lofi"
        share(listOf("remix", "mashup")) -> "Remixes"
        else -> "Like what you play"
    }
}

private fun short(t: Track) = t.title.split(" (").first().trim()

fun taste(lib: Library): Taste {
    val fb = lib.feedback
    val inPlaylist = lib.playlists.values.flatten().map { it.key }.toSet()

    // songs: what counts is how much you listened, like watch time on YouTube. Starting a song says nothing.
    val recency = LinkedHashMap<String, Pair<Track, Double>>()
    lib.recent.forEachIndexed { i, t -> recency.getOrPut(t.key) { t to 0.9.pow(i) } }
    (lib.favorites + lib.playlists.values.flatten()).forEach { t -> recency.getOrPut(t.key) { t to 0.0 } }
    val songs = recency.values.filter { (t, _) -> !t.isRadio && !lib.dismissed(t) }.mapNotNull { (t, recent) ->
        val len = max(t.duration ?: 200.0, 60.0)
        val skips = (fb.skips[t.key] ?: 0).toDouble()
        // full listens, each skip taking one away
        val listens = max((listened(lib, t) - skips * len) / len, 0.0)
        val fav = lib.isFav(t)
        val pl = t.key in inPlaylist
        val s = 2.0 * ln(1.0 + listens) * (0.5 + 0.5 * recent) + (if (fav) 2.5 else 0.0) + (if (pl) 1.0 else 0.0)
        // about one whole listen, a heart or a playlist: anything less is not a taste yet
        if (fav || pl || listens >= 0.9) t to s else null
    }.sortedWith(compareByDescending<Pair<Track, Double>> { it.second }.thenBy { it.first.title })
    val artists = HashSet<String>()
    val picked = songs.filter { artists.add(who(it.first)) }.take(SONG_SEEDS)
    val top = picked.firstOrNull()?.second ?: 1.0
    val songSeeds = picked.map { (t, s) -> t to 0.5 + 0.5 * s / top }
    val songTime = songSeeds.sumOf { max(listened(lib, it.first), PLAY_SECS) }

    // stations: listening time per genre family, from their radio-browser tags
    val familyTime = DoubleArray(FAMILIES.size)
    val familyStations = List(FAMILIES.size) { mutableListOf<Pair<Double, Track>>() }
    val tagTime = HashMap<String, Double>()
    val seenStations = HashSet<String>()
    for (t in (lib.recent + lib.favorites).filter { it.isRadio && !lib.dismissed(it) && seenStations.add(it.key) }) {
        // tuned in for a moment: not an interest; a hearted station is one however long you listened
        val secs = if (lib.isFav(t)) max(listened(lib, t), STATION_SECS) else listened(lib, t)
        if (secs < STATION_SECS) continue
        val list = t.artist.substringAfterLast(" · ", "").takeIf { " · " in t.artist } ?: continue
        val tags = list.split(',').map { it.trim().lowercase() }.filter { it.isNotEmpty() }
        tags.forEach { tagTime.merge(it, secs, Double::plus) }
        FAMILIES.forEachIndexed { f, (_, familyTags) ->
            if (tags.any { it in familyTags }) { familyTime[f] += secs; familyStations[f] += secs to t }
        }
    }

    val interests = mutableListOf<Interest>()
    if (songSeeds.isNotEmpty()) {
        interests += Interest(styleOf(songSeeds), "Because you play ${songSeeds[0].first.title.split(" (").first()}", songTime, songSeeds, emptyList(), emptyList())
    }
    FAMILIES.forEachIndexed { f, (name, _) ->
        if (familyTime[f] > 0) {
            val stations = familyStations[f].sortedByDescending { it.first }
            val keys = stations.map { it.second.key }.toSet()
            val seen = HashSet<String>()
            val heardSongs = lib.radioSongs.filter { (k, s) -> k in keys && seen.add(s.lowercase()) }.map { it.second }.take(GENRE_SEEDS)
            interests += Interest(name, "From the songs on your ${name.lowercase()} stations", familyTime[f], emptyList(), heardSongs, stations.map { it.second.ref }.take(GENRE_SEEDS))
        }
    }
    interests.sortByDescending { it.weight }
    val kept = interests.take(4)
    val total = kept.sumOf { it.weight }
    kept.forEach { it.weight /= max(total, 1.0) }

    val mine = lib.recent + lib.favorites + lib.playlists.values.flatten()
    val known = (mine + fb.unliked).map { it.key }.toSet() + fb.hidden
    val loved = lib.favorites.map { artistKey(it.artist) }.toSet()
    return Taste(
        interests = kept,
        known = known,
        knownSongs = (mine + fb.unliked).map(::song).toSet(),
        variants = kept.firstOrNull()?.title in setOf("Slowed + reverb", "Sped up"),
        blocked = fb.hiddenArtists.toList(),
        genres = fb.hiddenGenres.toList(),
        cooled = fb.unliked.map { artistKey(it.artist) }.filter { it !in loved },
        shown = HashMap(fb.impressions),
        heard = (lib.recent + lib.favorites).map(::who).toSet(),
        radioTag = tagTime.entries.maxWithOrNull(compareBy<Map.Entry<String, Double>> { it.value }.thenByDescending { it.key })?.key,
        scripts = mine.flatMap { scripts("${it.title} ${it.artist}") }.toSet(),
    )
}

/** Songs only, no hour-long compilations or 20-second clips. */
fun songLength(t: Track) = t.duration?.let { it in 60.0..600.0 } == true

/** Combine one interest's weighted mixes into ranked new songs, each with the seed that pointed to it most strongly. */
fun rank(mixes: List<Triple<Double, String, List<Track>>>, taste: Taste): List<Pair<Track, String>> {
    // unfamiliar artists: the most times any of their songs was shown to you without a play
    val artistShown = HashMap<String, Int>()
    for (t in mixes.flatMap { it.third }) {
        val a = who(t)
        if (a !in taste.heard) artistShown[a] = max(artistShown[a] ?: 0, taste.shown[t.key] ?: 0)
    }
    // scored per song, so its uploads add up and show once, as the artist's own upload if possible
    val score = LinkedHashMap<String, Pair<Track, Double>>()
    val why = HashMap<String, Pair<Double, String>>()
    fun better(t: Track) = (if (artistKey(t.artist) == who(t)) 2 else 0) + (if (!variant(t)) 1 else 0)
    for ((weight, reason, mix) in mixes) {
        mix.take(MIX_LEN).forEachIndexed { pos, t ->
            val key = song(t)
            if (t.key in taste.known || key in taste.knownSongs || !songLength(t) || !music(t) || foreign(t, taste) ||
                taste.blocked.any { byArtist(t, it) } || taste.genres.any { inGenre(t, it) }
            ) return@forEachIndexed
            val cooled = if (taste.cooled.any { byArtist(t, it) }) 0.3 else 1.0
            // shown and passed over: the song fades fast, an unfamiliar artist a little slower
            val ignored = 0.6.pow(taste.shown[t.key] ?: 0) * 0.8.pow(artistShown[who(t)] ?: 0)
            val remake = if (variant(t) && !taste.variants) 0.4 else 1.0
            val s = weight * cooled * ignored * remake / (1.0 + 0.12 * pos)
            val entry = score.getOrPut(key) { t to 0.0 }
            score[key] = (if (better(t) > better(entry.first)) t else entry.first) to entry.second + s
            if (s > (why[key]?.first ?: 0.0)) why[key] = s to reason
            else if (key !in why) why[key] = 0.0 to reason
        }
    }
    val ranked = score.values.sortedWith(compareByDescending<Pair<Track, Double>> { it.second }.thenBy { it.first.title })
    // artists you already play get one slot, so most picks are artists new to you
    val perArtist = HashMap<String, Int>()
    return ranked.filter { (t, _) ->
        val a = who(t)
        val n = (perArtist[a] ?: 0) + 1
        perArtist[a] = n
        n <= if (a in taste.heard) 1 else 2
    }.map { (t, _) -> t to (why[song(t)]?.second ?: "") }.take(28)
}

/** Made for you: picks from every interest in proportion to its weight, interleaved. */
fun blend(ranked: List<Pair<Double, List<Track>>>, n: Int): List<Track> {
    val quotas = ranked.map { (w, _) -> max((w * n).roundToInt(), 2) }.toMutableList()
    val cursors = IntArray(ranked.size)
    val out = mutableListOf<Track>()
    val seen = HashSet<String>()
    while (out.size < n && quotas.any { it > 0 }) {
        ranked.forEachIndexed { i, (_, list) ->
            if (quotas[i] == 0) return@forEachIndexed
            val skip = list.drop(cursors[i]).indexOfFirst { it.key !in seen }
            if (skip < 0) { quotas[i] = 0; return@forEachIndexed }
            val t = list[cursors[i] + skip]
            cursors[i] += skip + 1
            seen += t.key
            out += t
            quotas[i]--
        }
    }
    return out.take(n)
}

/** Build the Home shelves. Networked: many YouTube lookups run at once. */
suspend fun buildHome(taste: Taste, cache: File): Home = withContext(Dispatchers.IO) {
    val shelves = mutableListOf<Shelf>()
    var homeWhy = emptyMap<String, String>()
    val mixes = mutableListOf<Shelf>()
    val seeded = taste.interests.isNotEmpty()
    if (!seeded) {
        // nothing to go on yet: a few genres picked at random, a different few each time, until your listening says more
        val ok = { t: Track -> songLength(t) && music(t) && !foreign(t, taste) && taste.blocked.none { byArtist(t, it) } && taste.genres.none { inGenre(t, it) } }
        val picks = STARTER_GENRES.filter { (name, _) -> taste.genres.none { name.lowercase().contains(it) } }.shuffled().take(4)
        val found = coroutineScope {
            picks.map { (name, q) -> async { name to runCatching { YouTube.search("$q official audio", 20) }.getOrDefault(emptyList()).filter(ok) } }.awaitAll()
        }
        val seen = HashSet<String>()
        found.map { (name, tracks) -> name to tracks.filter { seen.add(it.key) }.shuffled().take(12) }.filter { it.second.size >= 6 }.forEachIndexed { i, (name, tracks) ->
            shelves += Shelf(name, if (i == 0) "Heart a few songs or listen a while and this page learns your taste" else "A few to try", tracks)
        }
    } else {
        // every interest's seeds and mixes, all in parallel
        data class Picked(val weight: Double, val ranked: List<Pair<Track, String>>, val radios: List<Shelf>)
        val picked = coroutineScope {
            taste.interests.map { interest ->
                async {
                    val seeds = interest.seeds.map { (t, w) -> Triple(t, w, "Because you play ${short(t)}") }.toMutableList()
                    if (interest.stations.isNotEmpty()) {
                        val family = interest.title.lowercase()
                        seeds += stationSeeds(interest).map { Triple(it, 0.8, "Because your $family stations played ${short(it)}") }
                    }
                    val mixList = seeds.map { (t, w, why) -> async { Triple(w, why, mixFor(t, MIX_LEN)) } }.awaitAll()
                    // a radio of each of your top songs: its own mix, cleaned like every pick
                    val radios = interest.seeds.take(3).zip(mixList).mapNotNull { (seed, mix) ->
                        val tracks = rank(listOf(Triple(1.0, "", mix.third)), taste).map { it.first }
                        if (tracks.size >= 8) Shelf("${radioName(seed.first)} radio", "Songs like ${short(seed.first)} by ${seed.first.artist}", tracks) else null
                    }
                    Picked(interest.weight, rank(mixList, taste), radios)
                }
            }.awaitAll()
        }
        homeWhy = picked.flatMap { it.ranked }.filter { it.second.isNotEmpty() }.associate { (t, r) -> t.key to r }
        val ranked = picked.map { it.weight to it.ranked.map { r -> r.first } }
        val made = blend(ranked, 16)
        val used = made.map { it.key }.toMutableSet()
        if (made.isNotEmpty()) shelves += Shelf("Made for you", "A mix of everything you listen to", made)
        // playlists: one per interest, holding all its picks, then the song radios
        taste.interests.zip(ranked).forEach { (interest, r) ->
            if (r.second.size >= 10) {
                val title = if (interest.title == "Like what you play") "Your mix" else "${interest.title} mix"
                mixes += Shelf(title, interest.subtitle, r.second)
            }
        }
        mixes += picked.flatMap { it.radios }
        taste.interests.zip(ranked).forEach { (interest, r) ->
            val rest = r.second.filter { used.add(it.key) }.take(12)
            if (rest.size >= 6) shelves += Shelf(interest.title, interest.subtitle, rest)
        }
    }
    val stations = taste.radioTag?.let { tag ->
        runCatching { radioSearch(cache, tag, true) }.getOrNull()?.let { Shelf("Stations", "Because you listen to $tag", it.take(12)) }
    }
    shelves += stations ?: Shelf("Stations to try", "Hand-picked internet radio", curatedRadios())
    Home(nowSecs(), shelves, seeded, homeWhy, mixes)
}

/** Seed songs for a genre interest: songs heard on its stations, topped up with what they play now, looked up on YouTube. */
private suspend fun stationSeeds(interest: Interest): List<Track> = coroutineScope {
    val titles = interest.songs.toMutableList()
    if (titles.size < GENRE_SEEDS) {
        val live = interest.stations.map { async { radioNow(it) } }.awaitAll().filterNotNull()
        live.forEach { t -> if (titles.none { it.equals(t, ignoreCase = true) }) titles += t }
    }
    titles.take(GENRE_SEEDS).map { title ->
        async { runCatching { YouTube.search(title, 3) }.getOrNull()?.firstOrNull { songLength(it) && music(it) } }
    }.awaitAll().filterNotNull()
}

/** A seed's mix; songs from your files are looked up on YouTube first. */
private fun mixFor(seed: Track, n: Int): List<Track> = runCatching {
    val id = if (seed.isYouTube) seed.ref else YouTube.search("${seed.artist} ${seed.title}", 1).firstOrNull()?.ref
    id?.let { YouTube.mix(it, n) }.orEmpty()
}.getOrDefault(emptyList())

/** Songs like this one, for the queue to go on with. */
fun similar(seed: Track): List<Track> =
    mixFor(seed, 40).ifEmpty { if (who(seed).isEmpty()) emptyList() else YouTube.search("${who(seed)} official audio", 20) }

/** What to add to the queue from a mix: songs you haven't just heard, aren't about to hear and
 *  haven't said no to, from more than a couple of artists. */
fun followUps(mix: List<Track>, lib: Library, queue: List<Track>): List<Track> {
    val seen = (queue + lib.recent.take(30)).mapTo(mutableSetOf(), ::song)
    val by = mutableMapOf<String, Int>()
    return mix.filter { songLength(it) && music(it) && !lib.dismissed(it) && seen.add(song(it)) }
        .filter { by.merge(who(it), 1, Int::plus)!! <= 3 }
        .take(20)
}
