// The app's state and everything it does, outside the UI: the port of `App` in main.rs. Lives as
// long as the process, so playback, listening stats and the queue survive the screen closing.
package app.sonavelt

import android.content.Context
import androidx.annotation.OptIn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.graphics.Color
import androidx.media3.common.MediaItem
import androidx.media3.common.Metadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.extractor.metadata.icy.IcyInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import kotlin.math.exp
import kotlin.math.log10
import kotlin.math.max

val VERSION: String = BuildConfig.VERSION_NAME
val GENRES = listOf("lofi", "jazz", "house", "techno", "synthwave", "chillout", "hiphop", "rock", "classical", "ambient", "reggae", "kpop", "metal", "afrobeat")

sealed interface View {
    data object Home : View
    data object NowPlaying : View
    data object YouTube : View
    data object Radio : View
    data object Library : View
    data object Local : View
    data object Favorites : View
    data object Recent : View
    data object Heard : View
    data object Queue : View
    data object Settings : View
    data class Playlist(val name: String) : View
    /** A playlist made for you, by its place in `Home.mixes`. */
    data class Mix(val i: Int) : View
}

enum class Repeat { Off, All, One }

/** What the Search page shows: songs from YouTube, stations, or what's already yours. */
enum class SearchTab { Songs, Stations, Library }

/** Long-press menu for a song: where it came from decides what the menu offers. */
class TrackMenu(val list: List<Track>, val i: Int, val view: View, val removable: Boolean, val suggested: Boolean, val why: String?)

sealed interface RowAct {
    data class Play(val i: Int) : RowAct
    data class Fav(val i: Int) : RowAct
    data class Next(val i: Int) : RowAct
    data class Enqueue(val i: Int) : RowAct
    data class AddTo(val i: Int, val name: String) : RowAct
    data class Remove(val i: Int) : RowAct
    data class Hide(val i: Int) : RowAct
    data class HideArtist(val i: Int) : RowAct
}

@OptIn(UnstableApi::class)
class AppState(val ctx: Context) {
    val main = MainScope()
    val playback = Playback(ctx)
    val player get() = playback.player
    private val libFile = File(ctx.filesDir, "library.json")
    private val homeFile = File(ctx.cacheDir, "home-v1.json")
    private val raw = Library.load(libFile)
    private var dirty = false

    /** Bumped on every library change, so anything showing the library redraws. */
    var rev by mutableIntStateOf(0)
    val lib: Library get() { rev; return raw }

    val stack = mutableStateListOf<View>(View.Home)
    val view get() = stack.last()
    var viewSince by mutableStateOf(System.nanoTime())

    var local by mutableStateOf(emptyList<Track>())
    var yt by mutableStateOf(emptyList<Track>())
    var radios by mutableStateOf(curatedRadios())
    var radioLabel by mutableStateOf("Our picks")
    val busy = mutableStateMapOf<String, Unit>()
    var ytQuery by mutableStateOf("")
    var radioQuery by mutableStateOf("")
    var filter by mutableStateOf("")
    var sort by mutableStateOf<Pair<Sort, Boolean>?>(null)
    var stations by mutableStateOf(emptyList<Track>())
    var found by mutableStateOf(emptyList<Track>())
    var searchTab by mutableStateOf(SearchTab.Songs)
    /** The queue row being dragged, and how far, in pixels. */
    var queueDrag by mutableStateOf<Pair<Int, Float>?>(null)

    var current by mutableStateOf<Track?>(null)
    var queue by mutableStateOf(emptyList<Track>())
    var qpos by mutableIntStateOf(0)
    var playing by mutableStateOf(false)
    var buffering by mutableStateOf(false)
    /** Shuffle: play the list in random order. Only the list itself, nothing mixed in. */
    var shuffle by mutableStateOf(false)
    var repeat by mutableStateOf(Repeat.Off)
    /** Looked-up lyrics by track key; null: none found. */
    val lyrics = mutableStateMapOf<String, Lyrics?>()
    /** Song the current station is playing, from its stream metadata. */
    var radioNow by mutableStateOf<String?>(null)
    var toast by mutableStateOf<Pair<String, Long>?>(null)
    /** Private session: nothing played is remembered. Not saved, so it ends with the app. */
    var private by mutableStateOf(false)
    var home by mutableStateOf(Home.load(homeFile))
    var picker by mutableStateOf<String?>(null)
    var menu by mutableStateOf<TrackMenu?>(null)
    var level by mutableFloatStateOf(0f)
    val aura = Aura()
    var cacheBytes by mutableStateOf<Long?>(null)
    var update by mutableStateOf<Update>(Update.Idle)

    /** Every track handed to the player, by key, so its items map back to tracks. */
    private val registry = HashMap<String, Track>()
    private var fallbackTried = false
    private var pendingStart = false
    private var lastPos = 0.0
    private var sessionHeard = 0.0
    private var sessionCounted = false
    private val warming = HashSet<String>()
    /** Parts of YouTube videos without music, by video id. */
    private val offtopic = HashMap<String, List<Pair<Double, Double>>>()

    private val listener = Listener()

    init {
        YouTube.init()
        ArtCache.init(ctx)
        // saved stations keep the logo they had when saved; curated ones get today's link
        val curated = curatedRadios().associateBy { it.src }
        raw.allSaved().forEach { list -> list.replaceAll { t -> curated[t.src]?.let { c -> t.copy(art = c.art) } ?: t } }
        player.addListener(listener)
        // audio effects take 20-350 ms to set up: not before the first frame
        val session = player.audioSessionId
        main.launch(Dispatchers.Default) { playback.applySound(raw.settings, session) }
        if (home.stale()) refreshHome()
        // pick up where you left off: last song loaded, paused, ready to start at once
        raw.recent.firstOrNull()?.let { t ->
            setQueue(listOf(t), 0, (raw.resume * 1000).toLong())
            current = t
            fetchLyrics()
            warmUp(listOf(t))
        }
        warmHome()
        // once a day, every station list and its logos, saved so the Radio page opens ready
        if (radioListsStale(ctx.cacheDir)) main.launch(Dispatchers.IO) {
            (listOf("" to false) + GENRES.map { it to true }).forEach { (q, tag) -> runCatching { ArtCache.warmDisk(radioSearch(ctx.cacheDir, q, tag)) } }
        }
        main.launch { var n = 0; while (true) { delay(250); skipTick(); if (++n % 4 == 0) tick() } }
        checkUpdate(quiet = true)
    }

    // ---------- library and navigation ----------

    /** The library changed: redraw, and write it soon. */
    fun changed() { rev++; dirty = true }

    fun saveNow() {
        if (!dirty) return
        dirty = false
        val text = Library.json.encodeToString(raw)
        main.launch(Dispatchers.IO) {
            val tmp = File(libFile.path + ".tmp")
            // write-then-rename so a crash mid-write never corrupts the library
            runCatching { tmp.writeText(text); tmp.renameTo(libFile) }
        }
    }

    fun go(v: View) {
        if (view == v) return
        stack.add(v)
        viewSince = System.nanoTime()
        filter = ""
        sort = null
    }

    /** A bottom tab: its page on its own, like the desktop sidebar. */
    fun tab(v: View) {
        if (v == View.Home && !home.newerThan(60)) refreshHome() // the current picks stay up while new ones are found
        if (stack.size == 1 && view == v) return
        stack.clear(); stack.add(v)
        viewSince = System.nanoTime()
        filter = ""
        sort = null
    }

    fun back(): Boolean {
        if (stack.size <= 1) return false
        stack.removeAt(stack.lastIndex)
        viewSince = System.nanoTime()
        return true
    }

    fun toast(s: String) { toast = s to System.nanoTime() }

    private fun task(tag: String, work: suspend () -> Unit) {
        busy[tag] = Unit
        main.launch { try { work() } finally { busy.remove(tag) } }
    }

    private suspend fun <T> io(f: () -> T): Result<T> = withContext(Dispatchers.IO) { runCatching(f) }

    // ---------- sources ----------

    fun scan() = task("local") { io { scanMusic(ctx) }.onSuccess { local = it } }

    fun searchYouTube() {
        val q = ytQuery.trim()
        if (q.isEmpty()) return
        task("yt") {
            io { YouTube.search(q, 24) }.onSuccess { yt = it; warmUp(it.take(6)) }.onFailure { toast("YouTube: ${it.message ?: "search failed"}") }
        }
    }

    /** One search for YouTube, stations and your own songs. */
    fun search(q: String = ytQuery) {
        val query = q.trim()
        ytQuery = query
        if (query.isEmpty()) return
        if (view != View.YouTube) tab(View.YouTube)
        searchYouTube()
        found = findIn(sequenceOf<List<Track>>(raw.favorites, raw.recent, local) + raw.playlists.values.asSequence(), query)
        stations = emptyList()
        if (!query.startsWith("http")) task("stations") { io { radioSearch(ctx.cacheDir, query, false) }.onSuccess { if (ytQuery == query) stations = it } }
        if (!private && raw.searched(query)) changed()
    }

    fun clearSearches() { raw.searches.clear(); changed() }

    fun importPlaylist(url: String) = task("import") {
        io { YouTube.playlist(url) }.onSuccess { (title, tracks) ->
            val base = title ?: "YouTube playlist"
            val name = generateSequence(1) { it + 1 }.map { if (it == 1) base else "$base $it" }.first { it !in raw.playlists }
            raw.playlists[name] = tracks.toMutableList()
            changed()
            toast("Saved ${tracks.size} songs to $name")
            go(View.Playlist(name))
        }.onFailure { toast("Couldn't load the playlist") }
    }

    fun searchRadio(q: String, byTag: Boolean, label: String) {
        radioLabel = label
        task("radio") {
            io { radioCached(ctx.cacheDir, q, byTag) }.getOrNull()?.let { if (radioLabel == label) radios = it }
            io { radioSearch(ctx.cacheDir, q, byTag) }
                .onSuccess { if (radioLabel == label) radios = it }
                .onFailure { toast("Radio directory unreachable: ${it.message}") }
        }
    }

    fun curated() { radios = curatedRadios(); radioLabel = "Our picks" }

    private fun fetchLyrics() {
        val t = current ?: return
        if (t.isRadio || t.key in lyrics) return
        task("lyrics") { lyrics[t.key] = io { lyrics(t) }.getOrNull() }
    }

    fun refreshHome() {
        if ("home" in busy) return
        val taste = taste(raw)
        task("home") {
            val built = buildHome(taste, ctx.cacheDir)
            val seen = raw.feedback.impressions
            // a pick counts as shown once per half hour, however often Home is reopened
            val shownLately = if (home.newerThan(1800)) home.shelves.flatMap { it.tracks }.map { it.key }.toSet() else emptySet()
            built.shelves.flatMap { it.tracks }.filter { it.key !in shownLately }.forEach { seen.merge(it.key, 1, Int::plus) }
            if (seen.size > 3000) seen.entries.removeAll { it.value <= 1 }
            changed()
            withContext(Dispatchers.IO) { built.save(homeFile) }
            home = built
            warmHome()
        }
    }

    /** Look up the audio addresses of YouTube songs likely to play next, so they start at once. */
    fun warmUp(tracks: List<Track>) {
        val ids = tracks.filter { it.isYouTube }.map { it.ref }.filter { !YouTube.fresh(it) && it !in warming }.take(6)
        // a few lookups at a time is plenty, and keeps YouTube from seeing a flood
        if (ids.isEmpty() || warming.size >= 12) return
        warming += ids
        main.launch(Dispatchers.IO) {
            ids.map { id -> async { runCatching { YouTube.audioUrl(id) } } }.awaitAll()
            withContext(Dispatchers.Main) { warming -= ids.toSet() }
        }
    }

    private fun warmHome() = warmUp(home.shelves.firstOrNull()?.tracks?.take(6).orEmpty())

    /** A song heard on the radio, looked up on YouTube: played, or hearted. */
    fun heard(song: String, fav: Boolean) = task("heard") {
        val found = io { YouTube.search(song, 3).firstOrNull { songLength(it) } }.getOrNull()
        when {
            found == null -> toast("Couldn't find $song on YouTube")
            fav -> { if (!raw.isFav(found)) { raw.toggleFav(found); changed() }; toast("Added to favorites: ${found.title}") }
            else -> playNow(found)
        }
    }

    // ---------- playback ----------

    private fun setQueue(list: List<Track>, i: Int, startMs: Long = 0) {
        list.forEach { registry[it.key] = it }
        player.setMediaItems(list.map(::mediaItem), i, startMs)
    }

    /** Play a whole list (library, favorites, playlist) starting at `i`. */
    fun playList(list: List<Track>, i: Int) {
        if (list.isEmpty()) return
        if (shuffle && !list[i].isRadio) {
            val rest = list.filterIndexed { k, _ -> k != i }.shuffled()
            setQueue(listOf(list[i]) + rest, 0)
        } else setQueue(list, i)
        start()
    }

    fun shufflePlay(list: List<Track>) {
        if (list.isEmpty()) return
        setQueue(list.shuffled(), 0)
        start()
    }

    /** Play one track now (search results, stations) without replacing the queue. */
    fun playNow(t: Track) {
        if (current == null || player.mediaItemCount == 0) {
            setQueue(listOf(t), 0)
        } else {
            registry[t.key] = t
            val at = (player.currentMediaItemIndex + 1).coerceAtMost(player.mediaItemCount)
            player.addMediaItem(at, mediaItem(t))
            player.seekTo(at, 0)
        }
        start()
    }

    /** Songs at your speed, stations at 1 (a live stream can't run ahead). */
    private fun applySpeed() = player.setPlaybackSpeed(if (current?.isRadio == false) raw.settings.speed else 1f)

    /** Keep the spot in a long mix or set, to pick up there next time. */
    private fun rememberPosition(t: Track, at: Double) {
        val d = t.duration ?: return
        if (private || t.isRadio || d < LONG) return
        if (at > 60 && at < d - 60) raw.positions[t.key] = at else raw.positions.remove(t.key)
        dirty = true
    }

    /** Jump over a part of a music video without music. */
    private fun skipTick() {
        val t = current?.takeIf { it.isYouTube && raw.settings.skipOfftopic && player.isPlaying } ?: return
        val pos = position()
        val part = offtopic[t.ref]?.firstOrNull { (a, b) -> pos >= a && pos < b - 1 } ?: return
        toast("Skipped a part without music")
        if (duration()?.let { part.second >= it - 1 } == true) next() else seek(part.second)
    }

    private fun start() {
        fallbackTried = false
        player.prepare()
        player.play()
    }

    fun togglePlay() {
        when {
            player.mediaItemCount == 0 -> current?.let { playNow(it) }
            player.isPlaying -> player.pause()
            else -> {
                if (player.playbackState == Player.STATE_IDLE) player.prepare()
                if (player.playbackState == Player.STATE_ENDED) player.seekTo(0)
                player.play()
            }
        }
    }

    fun next() {
        if (player.hasNextMediaItem()) player.seekToNextMediaItem() else player.pause()
    }

    fun prev() = player.seekToPrevious()

    fun seek(secs: Double) {
        if (current?.isRadio == false) player.seekTo((secs.coerceAtLeast(0.0) * 1000).toLong())
    }

    fun position(): Double = player.currentPosition / 1000.0
    fun duration(): Double? = player.duration.takeIf { it > 0 && current?.isRadio == false }?.div(1000.0) ?: current?.duration

    /** Waiting for the first audio: a lookup, a stream starting up, a station connecting. */
    fun loading() = buffering && player.playWhenReady

    fun toggleShuffle() {
        shuffle = !shuffle
        val from = player.currentMediaItemIndex + 1
        if (shuffle && from < player.mediaItemCount) {
            val rest = queue.drop(from).shuffled()
            player.replaceMediaItems(from, player.mediaItemCount, rest.map(::mediaItem))
        }
    }

    fun cycleRepeat() {
        repeat = Repeat.entries[(repeat.ordinal + 1) % 3]
        player.repeatMode = when (repeat) { Repeat.Off -> Player.REPEAT_MODE_OFF; Repeat.All -> Player.REPEAT_MODE_ALL; Repeat.One -> Player.REPEAT_MODE_ONE }
    }

    fun toggleFav(t: Track) {
        raw.toggleFav(t)
        changed()
        if (!raw.isFav(t)) refreshHome() // un-hearted: rebuild picks without it
    }

    fun togglePrivate() {
        private = !private
        toast(if (private) "Private session on. Nothing you play is remembered" else "Private session off")
    }

    /** On going to the background: remember how far into the last song you were. */
    fun savePosition() {
        val c = current
        c?.let { rememberPosition(it, position()) }
        val at = if (c != null && !c.isRadio && raw.recent.firstOrNull()?.src == c.src) position() else 0.0
        // a song that was ending starts over next time instead of finishing at once
        raw.resume = if (duration()?.let { at > it - 5 } == true) 0.0 else at
        dirty = true
        saveNow()
    }

    fun apply(act: RowAct, list: List<Track>, from: View) {
        when (act) {
            is RowAct.Play -> when {
                from == View.Queue -> { player.seekTo(act.i, 0); start() }
                from in listOf(View.YouTube, View.Radio, View.NowPlaying) || list[act.i].isRadio -> playNow(list[act.i])
                else -> playList(list, act.i)
            }
            is RowAct.Fav -> toggleFav(list[act.i])
            is RowAct.Hide -> { raw.hide(list[act.i]); changed(); toast("Hidden from your picks") }
            is RowAct.HideArtist -> { raw.hideArtist(list[act.i]); changed(); toast("No more ${list[act.i].artist} in your picks") }
            is RowAct.Next -> {
                val t = list[act.i]
                registry[t.key] = t
                player.addMediaItem(if (current != null) (player.currentMediaItemIndex + 1).coerceAtMost(player.mediaItemCount) else 0, mediaItem(t))
                toast("Playing next: ${t.title}")
            }
            is RowAct.Enqueue -> {
                val t = list[act.i]
                registry[t.key] = t
                player.addMediaItem(mediaItem(t))
                toast("Added to queue: ${t.title}")
            }
            is RowAct.AddTo -> {
                raw.playlists.getOrPut(act.name) { mutableListOf() }.add(list[act.i])
                changed()
                toast("Added to ${act.name}")
            }
            is RowAct.Remove -> when (from) {
                View.Queue -> player.removeMediaItem(act.i)
                // by song, not place: the list on screen may be sorted or filtered
                is View.Playlist -> { raw.playlists[from.name]?.let { pl -> pl.indexOfFirst { it.src == list[act.i].src }.takeIf { it >= 0 }?.let(pl::removeAt) }; changed() }
                View.Favorites -> toggleFav(list[act.i])
                View.Recent -> { raw.forget(list[act.i]); changed() }
                else -> {}
            }
        }
    }

    fun newPlaylist(name: String) {
        raw.playlists.getOrPut(name) { mutableListOf() }
        changed()
        go(View.Playlist(name))
    }

    fun deletePlaylist(name: String) {
        raw.playlists.remove(name)
        changed()
        back()
    }

    fun updateSettings(f: (Settings) -> Settings) {
        val before = raw.settings
        raw.settings = f(before)
        if (raw.settings.eq != before.eq || raw.settings.level != before.level) playback.applySound(raw.settings)
        if (raw.settings.speed != before.speed) applySpeed()
        changed()
    }

    fun resetFeedback() {
        // keep blocked genres: that's a setting, not something the picks learned
        raw.feedback = Feedback(hiddenGenres = raw.feedback.hiddenGenres)
        changed()
        refreshHome()
        toast("Recommendations reset")
    }

    fun setGenres(genres: List<String>) {
        raw.feedback.hiddenGenres.clear()
        raw.feedback.hiddenGenres += genres
        changed()
        refreshHome()
    }

    fun measureCache() = main.launch { cacheBytes = io { playback.cacheBytes() }.getOrNull() }

    // ---------- updates ----------

    /** Ask GitHub for a newer release. Quiet (at launch): a toast if there is one, nothing when offline. */
    fun checkUpdate(quiet: Boolean) {
        if (update is Update.Checking || update is Update.Installing) return
        update = Update.Checking
        main.launch {
            update = io { Updater.check() }.fold(
                { r -> r?.let { if (quiet) toast("Sonavelt ${it.version} is available. Update it from Settings"); Update.Available(it) } ?: Update.UpToDate },
                { e -> if (quiet) Update.Idle else Update.Failed(e.message ?: "Couldn't reach GitHub") },
            )
        }
    }

    /** Download the new APK and open the system installer on it. */
    fun installUpdate() {
        val r = (update as? Update.Available)?.release ?: return
        update = Update.Installing(r.version)
        main.launch {
            io { Updater.download(ctx, r) }.fold(
                // stays available: if the install is cancelled, the button is still there
                { apk -> Updater.install(ctx, apk); update = Update.Available(r) },
                { e -> update = Update.Failed(e.message ?: "Download failed") },
            )
        }
    }

    fun clearCache() = main.launch {
        io { playback.clearCache() }
        cacheBytes = 0
        toast("Cleared YouTube downloads")
    }

    fun savePlaylistOf(title: String, tracks: List<Track>) {
        raw.playlists[title] = tracks.toMutableList()
        changed()
        toast("Saved $title to your playlists")
    }

    fun moveQueue(from: Int, to: Int) { if (from != to) player.moveMediaItem(from, to) }

    fun addToPlaylist(name: String, t: Track) {
        raw.playlists.getOrPut(name) { mutableListOf() }.add(t)
        changed()
    }

    // ---------- per-second and per-frame logic ----------

    private var saveClock = 0

    private fun tick() {
        val t = current
        if (t != null && !private && player.isPlaying) {
            raw.listened.merge(t.key, 1.0, Double::plus)
            dirty = true
            // a play counts after 30 s, or half of a shorter song; a quick test listen doesn't
            sessionHeard += 1.0
            if (!sessionCounted && sessionHeard >= (t.duration?.let { minOf(it / 2, 30.0) } ?: 30.0)) {
                sessionCounted = true
                raw.listenedTo(t)
                changed()
            }
        }
        lastPos = position()
        if (++saveClock % 15 == 0) saveNow()
    }

    /** Each frame the background draws: the beat level and the aura's colors. */
    fun frame(dt: Float) {
        val s = raw.settings
        val rms = if (playing && s.beat) playback.scope.rms() else 0f
        val target = if (s.beat && playing) ((20 * log10(max(rms, 1e-5f)) + 36) / 30).coerceIn(0f, 1f) else 0f
        level += (target - level) * (1 - exp(-dt / 0.08f))
        val art = current?.let { ArtCache.cached(it) }
        val (grid, accent) = if (art != null && s.palette == Palette.Artwork) art.grid to art.accent else palette(s.palette)
        aura.update(grid, accent, dt)
    }

    val accent: Color get() = aura.accent

    // ---------- player events ----------

    private fun syncQueue() {
        queue = (0 until player.mediaItemCount).mapNotNull { registry[player.getMediaItemAt(it).mediaId] }
        qpos = player.currentMediaItemIndex
    }

    /** A song really started: into the history, lyrics looked up, the next ones warmed up. */
    private fun started(t: Track) {
        pendingStart = false
        if (!private) { raw.played(t); changed() }
        sessionHeard = 0.0
        sessionCounted = false
        // the starter page gives way to real picks once there's some listening to go on
        if (!home.seeded && raw.recent.count { !it.isRadio } >= 3) refreshHome()
        warmUp(queue.drop(qpos + 1).take(3))
    }

    private inner class Listener : Player.Listener {
        override fun onMediaItemTransition(item: MediaItem?, reason: Int) {
            val before = current
            // skipping ahead in the first 30 seconds says you didn't want it
            if (reason == Player.MEDIA_ITEM_TRANSITION_REASON_SEEK && before != null && !private && !before.isRadio && playing && lastPos < 30 &&
                queue.indexOfFirst { it.src == before.src } < player.currentMediaItemIndex
            ) { raw.skipped(before); changed() }
            if (before != null && before.src != item?.mediaId) rememberPosition(before, lastPos)
            syncQueue()
            current = item?.let { registry[it.mediaId] }
            applySpeed()
            current?.let { t ->
                // a long mix picks up where you stopped, unless something already chose where to start
                raw.positions[t.key]?.takeIf { player.currentPosition < 5000 && t.src != before?.src }?.let { at ->
                    player.seekTo((at * 1000).toLong())
                    toast("Picking up at ${fmtTime(at)}")
                }
                if (t.isYouTube && raw.settings.skipOfftopic && t.ref !in offtopic) main.launch { offtopic[t.ref] = io { offtopic(t.ref) }.getOrDefault(emptyList()) }
            }
            radioNow = null
            lastPos = 0.0
            fallbackTried = false
            fetchLyrics()
            current?.let { if (player.playWhenReady) started(it) else pendingStart = true }
        }

        override fun onTimelineChanged(timeline: Timeline, reason: Int) = syncQueue()

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            playing = isPlaying
            if (isPlaying && pendingStart) current?.let(::started)
        }

        override fun onPlaybackStateChanged(state: Int) {
            buffering = state == Player.STATE_BUFFERING
        }

        override fun onMetadata(metadata: Metadata) {
            val t = current?.takeIf { it.isRadio } ?: return
            for (i in 0 until metadata.length()) {
                val song = (metadata[i] as? IcyInfo)?.title?.let(::cleanIcy) ?: continue
                if (song == radioNow) continue
                if (!private) {
                    raw.radioSongs.add(0, t.key to song)
                    while (raw.radioSongs.size > 200) raw.radioSongs.removeAt(raw.radioSongs.lastIndex)
                    changed()
                }
                radioNow = song
            }
        }

        override fun onPlayerError(error: PlaybackException) {
            val t = current
            when {
                // YouTube refuses an address now and then: look it up again, once
                t != null && t.isYouTube && !fallbackTried -> {
                    fallbackTried = true
                    YouTube.forget(t.ref)
                    player.prepare()
                }
                // a station stopped answering: look for where it moved, once per play
                t != null && t.isRadio && !fallbackTried -> {
                    fallbackTried = true
                    task("moved") {
                        val moved = io { stationMoved(t.title, t.ref) }.getOrNull()
                        if (moved == null || current?.src != t.src) { if (moved == null) toast("This station is offline right now"); return@task }
                        // fix it everywhere it's saved, so it keeps working
                        raw.allSaved().forEach { list -> list.replaceAll { if (it.src == t.src) it.copy(src = moved.src, art = it.art ?: moved.art) else it } }
                        changed()
                        val fixed = t.copy(src = moved.src)
                        registry[fixed.key] = fixed
                        player.replaceMediaItem(player.currentMediaItemIndex, mediaItem(fixed))
                        player.prepare()
                        player.play()
                        fallbackTried = true // one move per play
                    }
                }
                else -> toast("Can't play: ${error.cause?.message ?: error.errorCodeName}")
            }
        }
    }
}
