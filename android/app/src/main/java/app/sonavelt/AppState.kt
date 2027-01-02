// The app's state and everything it does, outside the UI: the port of `App` in main.rs. Lives as
// long as the process, so playback, listening stats and the queue survive the screen closing.
package app.sonavelt

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioManager
import android.net.ConnectivityManager
import android.net.Uri
import android.os.Build
import android.provider.Settings.Global
import android.util.Base64
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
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
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.exp
import kotlin.math.log10
import kotlin.math.max

val VERSION: String = BuildConfig.VERSION_NAME

/** What reading your own music needs. */
val FILES = if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_AUDIO else Manifest.permission.READ_EXTERNAL_STORAGE

fun unixNow() = System.currentTimeMillis() / 1000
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
    data object Downloads : View
    data object Settings : View
    data class Playlist(val name: String) : View
    /** A playlist made for you, by its place in `Home.mixes`. */
    data class Mix(val i: Int) : View
    /** Discover: your artists and ones like them, new songs, and albums by the artists you play. */
    data object Discover : View
    data class Artist(val name: String) : View
    data class Album(val name: String) : View
    data class SettingsCat(val cat: Category) : View
    data object Equalizer : View
    /** YouTube mode: its home page and search, what your channels put out, what you keep, a channel, and a video. */
    data object Videos : View
    data object VideoSearch : View
    data object Subscriptions : View
    data object Channels : View
    data object You : View
    data object Watched : View
    data object Later : View
    data object Liked : View
    data object VideoLists : View
    data class VideoList(val id: String) : View
    /** A playlist on YouTube, opened by its link. */
    data class LinkedList(val id: String) : View
    data class Channel(val id: String) : View
    data class Watch(val clip: Clip) : View

    /** On the YouTube side (true) or the music side; Settings and the equalizer belong to both. */
    val videos: Boolean? get() = when (this) {
        Settings, is SettingsCat, Equalizer -> null
        Videos, VideoSearch, Subscriptions, Channels, You, Watched, Later, Liked, VideoLists, is VideoList, is LinkedList, is Channel, is Watch -> true
        else -> false
    }
}

/** The bottom tabs, in the order they sit: a page slides in from the side its tab is on. */
val TABS = listOf(View.Home, View.YouTube, View.Discover, View.Radio, View.Library)
val VIDEO_TABS = listOf(View.Videos, View.Subscriptions, View.You)

enum class DiscoverTab { Artists, Songs, Albums }

enum class Category { Profile, Appearance, Music, YouTube, General }

/** How sync is going, for Settings. */
data class SyncStatus(
    /** Unix seconds of the last sync that left the relays agreeing with this device */
    val lastOk: Long = 0,
    /** Relays that answered the fetch and accepted any updates */
    val answered: Int = 0,
    val relays: Int = 0,
    val running: Boolean = false,
    val error: String? = null,
)

/** The line under Status in Settings > Profile. */
fun syncLine(status: SyncStatus, st: SyncState, asking: Boolean, now: Long): String {
    if (asking) return "Waiting for your answer"
    if (status.running) return "Syncing…"
    if (st.unsupported) return "Update Sonavelt to keep syncing"
    status.error?.let { return it }
    val ago = (now - st.lastSync).coerceAtLeast(0)
    var line = when {
        st.lastSync == 0L -> "Not synced yet"
        ago < 60 -> "Synced just now"
        ago < 3600 -> "Synced ${ago / 60} min ago"
        ago < 86400 -> "Synced ${ago / 3600} h ago"
        ago < 2 * 86400 -> "Synced yesterday"
        else -> "Synced ${ago / 86400} days ago"
    }
    if (status.answered > 0 && status.answered < status.relays) line += " · ${status.relays - status.answered} of ${status.relays} relays not answering"
    return line
}

/** When the next sync starts, in milliseconds of uptime: on coming to the foreground (at most once a minute, as some
 *  relays refuse quick reconnects), 5 s after a synced change, and every 5 min while the app is open. */
class SyncClock {
    var due: Long? = null
        private set
    private var last: Long? = null
    /** The due time is the 5-minute poll, which only runs while the app is open. */
    private var poll = false

    fun opened(now: Long) {
        val last = last
        if (last == null || now - last >= 60_000) at(now)
        // back within the minute: the poll that closing stopped picks up again
        else if (due == null) { due = last + 300_000; poll = true }
    }
    fun closed() { if (poll) due = null }
    fun edited(now: Long) = at(now + 5_000)
    fun at(t: Long) { due = t; poll = false }
    fun started(now: Long, open: Boolean) { last = now; due = if (open) now + 300_000 else null; poll = open }
    fun ready(now: Long) = due.let { it != null && now >= it }
}

/** After a merge the library reaches the disk first: a snapshot ahead of the file would turn the songs the file lacks
 *  into removals. The error to show when a save fails; nothing after it is saved. */
suspend fun saveInOrder(library: suspend () -> Throwable?, state: suspend () -> Throwable?): String? {
    library()?.let { return "Couldn't save your library: ${why(it)}" }
    state()?.let { return "Couldn't save sync state: ${why(it)}" }
    return null
}

fun why(e: Throwable) = e.message ?: e.javaClass.simpleName

/** A sync that would remove `n` songs from every device, held with what it fetched until you answer. */
class SyncAsk(val st: SyncState, val remote: Nostr.Fetched, val n: Int)

/** An import on its way into Your library: its name once known, how many songs and how many are looked up. */
class Importing(val name: String, val total: Int, val cover: String? = null) {
    val done = AtomicInteger()
}

/** What to do about a song or station that stopped with an error. */
enum class Recover { Wait, Again, Move, Tell }

/** A dropped connection isn't a station that's gone: it's asked again first, and not while the phone is offline. */
fun recover(t: Track, online: Boolean, retries: Int) = when {
    t.isLocal && !t.isServer -> Recover.Tell
    !online -> Recover.Wait
    retries == 0 -> Recover.Again
    t.isRadio && retries == 1 -> Recover.Move
    else -> Recover.Tell
}

/** The next song of the queue that can play without a connection. */
fun nextOffline(queue: List<Track>, at: Int, plays: (Track) -> Boolean): Int? = (at + 1 until queue.size).firstOrNull { plays(queue[it]) }

fun count(n: Int, word: String) = if (n == 1) "1 $word" else "$n ${word}s"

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
    data class Similar(val i: Int) : RowAct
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
    private val avatarFile = File(ctx.filesDir, "avatar.png")
    private val firstRun = !libFile.exists()
    private val raw = Library.load(libFile).also { if (firstRun) it.tourPending = true }
    private var dirty = false
    /** One file write at a time, in the order asked: the library and the sync state never overtake each other. */
    private val disk = Dispatchers.IO.limitedParallelism(1)

    /** Bumped on every library change, so anything showing the library redraws. */
    var rev by mutableIntStateOf(0)
    val lib: Library get() { rev; return raw }

    val stack = mutableStateListOf(if (raw.settings.startsOnYoutube) View.Videos else View.Home)
    val view get() = stack.last()
    /** The page behind the open video, or the one that's open. */
    val page get() = pageUnder(stack)
    /** The YouTube side is on screen. The other side's pages wait in `aside`. */
    val onVideos get() = stack.first().videos == true
    /** When the sides were last switched, for the button to change its icon. */
    var swapped = 0L; private set
    private var aside = listOf(if (raw.settings.startsOnYoutube) View.Home else View.Videos)
    val tube = Tube(this)
    /** What the notification and headset buttons act on: the music or the video, whichever was started last. */
    val leading: Player get() = tube.player?.takeIf { tube.lead } ?: player
    var viewSince by mutableStateOf(System.nanoTime())
    /** Which side the page came in from: 1 from the right, -1 from the left. */
    var pageDir by mutableIntStateOf(0)
    /** The page is open for the first time this session: it plays its opening, later it shows at once. */
    var firstOpen by mutableStateOf(true)
    private val opened = HashSet<String>()
    /** Counts page changes: a new page comes in with its entrance. */
    var navs by mutableIntStateOf(0)
    /** The page a video opened over. It stays as it is behind the video, and is there when that goes. */
    private var behind: View? = null

    var discoverTab by mutableStateOf(DiscoverTab.Artists)
    /** Artist photos by `artistKey`; null for a name Deezer doesn't know as an artist. */
    val artistPhotos = mutableStateMapOf<String, ArtistInfo?>()
    /** Artists like yours, each with the one of yours that led to it. */
    var artistIdeas by mutableStateOf(emptyList<Pair<ArtistInfo, String>>())
    var albumPicks by mutableStateOf(emptyList<AlbumPick>())
    /** Who they were asked for, and when */
    private var albumsOf: Pair<List<String>, Long>? = null
    /** A release whose songs couldn't be read, and why */
    var albumProblem by mutableStateOf<Pair<String, String>?>(null)
    /** An artist's songs from YouTube, by `artistKey`. */
    val artistTracks = mutableStateMapOf<String, List<Track>>()
    var importing by mutableStateOf<Importing?>(null)
    var avatar by mutableStateOf<ImageBitmap?>(null)
    /** Sheets: Notifications, and New playlist or import. */
    var notices by mutableStateOf(false)
    var adding by mutableStateOf(false)
    /** The playlist (or Favorites) whose options are open */
    var listMenu by mutableStateOf<View?>(null)
    /** When the songs, stations and radio lists on screen arrived, for their entrance */
    var ytAt = 0L
    var stationsAt = 0L
    var radiosAt = 0L
    private var bellSeen by mutableStateOf(false)
    /** The tour's step while it runs, and where the places it lights up are on screen. */
    var tour by mutableStateOf<Int?>(null)
    /** The tour is only of the button that switches sides, for those who get no tour or not yet. */
    var hint = false; private set
    val marks = mutableStateMapOf<String, Rect>()

    var local by mutableStateOf(emptyList<Track>())
    var yt by mutableStateOf(emptyList<Track>())
    var radios by mutableStateOf(curatedRadios())
    var radioLabel by mutableStateOf("Our picks")
    val busy = mutableStateMapOf<String, Unit>()
    var ytQuery by mutableStateOf("")
    var radioQuery by mutableStateOf("")
    var filter by mutableStateOf("")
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
    /** Songs that followed the last one on their own, by key: they give way to what you pick yourself. */
    var added by mutableStateOf(emptySet<String>()); private set
    var finding by mutableStateOf(false); private set
    /** The music ran out before the similar songs came: play the first one when it's here. */
    private var waiting by mutableStateOf(false)
    /** Counts what was played, to ask for similar songs once per play. */
    private var plays = 0
    private var asked = 0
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
    /** The video whose menu is open */
    var clipMenu by mutableStateOf<Clip?>(null)
    /** The video being put in playlists */
    var savingClip by mutableStateOf<Clip?>(null)
    /** The playlist of videos getting a name, by id; empty for a new one */
    var namingList by mutableStateOf<String?>(null)
    /** The playlist that's playing is shown as a list */
    var lineOpen by mutableStateOf(false)
    /** The channel whose own words are open, and the one whose videos are getting another order. */
    var aboutChannel by mutableStateOf<String?>(null)
    var orderingChannel by mutableStateOf<String?>(null)
    /** The search filters are open. */
    var filtering by mutableStateOf(false)
    /** Import from YouTube is open, with what was found in the chosen file or what was wrong with it. */
    var bringing by mutableStateOf(false)
    var bringOnly: String? = null; private set
    var brought by mutableStateOf<Brought?>(null); private set
    var bringProblem by mutableStateOf<String?>(null); private set
    var level by mutableFloatStateOf(0f)
    val aura = Aura()
    var cacheBytes by mutableStateOf<Long?>(null)
    /** What you listen through, by its name; null for the phone's speaker. */
    var output by mutableStateOf<String?>(null); private set
    var headphoneModels by mutableStateOf<Result<List<HeadphoneModel>>?>(null); private set
    var update by mutableStateOf<Update>(Update.Idle)

    private val syncFile = File(ctx.filesDir, "sync.json")
    private val hadSync = syncFile.exists()
    /** Sync's key, relays and last agreed state; null while sync is off. */
    var sync by mutableStateOf(SyncState.load(syncFile))
        private set
    var syncStatus by mutableStateOf(SyncStatus(relays = sync?.relays?.size ?: 0))
        private set
    /** Many songs would go from every device: syncs wait until you answer. */
    var syncAsk by mutableStateOf<SyncAsk?>(null)
        private set
    /** Joins the group of a link that would replace this device's key, once you say yes. */
    var syncReplace by mutableStateOf<(() -> Unit)?>(null)
    val listens = Listens(this)
    val server = MusicServer(this)
    val downloads = Downloads(this)
    /** Asks before these downloads go. */
    var dropping by mutableStateOf<List<Track>?>(null)
    /** Without a connection: what isn't on the phone can't play. */
    var offline by mutableStateOf(false); private set
    private val syncClock = SyncClock()
    /** What another device was playing, as the relays have it; how far this one's own is there, and on its way there. */
    private var elsewhere by mutableStateOf<Playing?>(null)
    private var sent = 0L
    private var sending = 0L
    /** The library's sync fingerprint, and the `rev` and uptime it was taken at. */
    private var syncPrint = if (sync != null) fingerprint(raw) else 0L
    private var printRev = rev
    private var printAt = 0L
    /** The app is on screen. */
    private var open = false

    /** Every track handed to the player, by key, so its items map back to tracks. */
    private val registry = HashMap<String, Track>()
    /** How often what plays has been started again since it last played well, and when. */
    private var retries = 0
    private var retriedAt = 0L
    /** It stopped because the phone was offline: it goes on once it's back. */
    private var waitsForNet = false
    private var pendingStart = false
    private var lastPos = 0.0
    private var sessionHeard = 0.0
    private var sessionCounted = false
    private val warming = HashSet<String>()
    /** Two lookups at a time: YouTube refuses most of a flood. */
    private val warmers = Dispatchers.IO.limitedParallelism(2)
    /** Parts of YouTube videos without music, by video id. */
    private val offtopic = HashMap<String, List<Pair<Double, Double>>>()

    private val listener = Listener()

    init {
        sync?.let { restoreDropped(raw, it.snapshot) }
        YouTube.init()
        main.launch(Dispatchers.IO) { runCatching { YouTube.visitorId() } }
        ArtCache.init(ctx)
        // saved stations keep the logo they had when saved; curated ones get today's link
        val curated = curatedRadios().associateBy { it.src }
        raw.allSaved().forEach { list -> list.replaceAll { t -> curated[t.src]?.let { c -> t.copy(art = c.art) } ?: t } }
        player.addListener(listener)
        // audio effects take 20-350 ms to set up: not before the first frame
        val session = player.audioSessionId
        main.launch(Dispatchers.Default) { playback.evenOut(raw.settings.level, session) }
        Sound.apply(raw.settings, output)
        // told at once what's connected, and then of every change
        ctx.getSystemService(AudioManager::class.java).registerAudioDeviceCallback(object : AudioDeviceCallback() {
            override fun onAudioDevicesAdded(added: Array<AudioDeviceInfo>) = heardThrough()
            override fun onAudioDevicesRemoved(removed: Array<AudioDeviceInfo>) = heardThrough()
        }, null)
        downloads.find(raw.downloads, sure = !raw.loadFailed)
        // pick up where you left off: last song loaded, paused, ready to start at once
        if (raw.settings.music) raw.recent.firstOrNull()?.let { t ->
            setQueue(listOf(t), 0, (raw.resume * 1000).toLong())
            current = t
            fetchLyrics()
            warmUp(listOf(t))
        } ?: warmHome()
        wakeMusic()
        if (onVideos) tube.freshFeed() // opened on it, so nothing went there
        if (server.now != null && raw.settings.music) main.launch { readFiles(); server.refresh() }
        main.launch { var n = 0; while (true) { delay(250); skipTick(); if (++n % 4 == 0) tick() } }
        main.launch {
            // before syncing profiles, the picture was a file of its own; one there now was chosen in that older version
            if ((raw.profile.picture.isEmpty() || "profile" in raw.dropped) && !raw.loadFailed) io { BitmapFactory.decodeFile(avatarFile.path)?.let(::pictureText) }.getOrNull()?.let {
                raw.profile = raw.profile.copy(picture = it)
                if (saveLibrary() == null) avatarFile.delete()
                changed()
            }
            showAvatar()
        }
        offerTour()
        if (raw.loadFailed || (firstRun && sync != null)) setAside()
        if (hadSync && sync == null) toast("Couldn't read the sync key, so sync is off. Join again from your other device")
        checkUpdate(quiet = true)
    }

    /** What the music side reads ahead, so its pages open ready. Nothing while it isn't used. */
    private fun wakeMusic() {
        if (!raw.settings.music) return
        if (home.stale()) refreshHome()
        main.launch { delay(2000); findAlbums() }
        // once a day, every station list and its logos
        if (radioListsStale(ctx.cacheDir)) main.launch(Dispatchers.IO) {
            (listOf("" to false) + GENRES.map { it to true }).forEach { (q, tag) -> runCatching { ArtCache.warmDisk(radioSearch(ctx.cacheDir, q, tag)) } }
        }
    }

    /** Only this side, or both. A side that goes stops playing, and Settings stays open. */
    fun use(sides: Sides) {
        val before = raw.settings
        updateSettings { it.copy(sides = sides) }
        val now = raw.settings
        if (if (onVideos) !now.youtube else !now.music) {
            if (onVideos) tube.close() else if (playing) togglePlay()
            val settings = stack.filter { it.videos == null }
            aside = listOf(if (onVideos) View.Videos else View.Home)
            val root = if (onVideos) View.Home else View.Videos
            stack.clear(); stack.addAll(listOf(root) + settings)
            pageDir = 0
            entered()
        }
        if (now.music && (before.sides == null || !before.music)) wakeMusic()
        if (before.sides == null && raw.tourPending) { if (now.music) offerTour() else { raw.tourPending = false; changed() } }
    }

    /** A new library starts with the tour, once a page of the music side, which it is of, is up. */
    private fun offerTour() {
        if (raw.tourPending && raw.settings.sides != null) main.launch { delay(700); if (raw.tourPending && !onVideos && tour == null) { hint = false; tour = 0 } }
    }

    /** Points out the button that switches sides, once, when it's on screen. */
    suspend fun hintSwitch() {
        delay(900)
        if (raw.switchShown || raw.settings.sides == null || tour != null || raw.tourPending && !onVideos) return
        hint = true
        tour = 0
    }

    // ---------- library and navigation ----------

    /** The library changed: redraw, and write it soon. */
    fun changed() { rev++; dirty = true }

    fun saveNow() {
        // an unreadable library.json is replaced only once it is set aside
        if (!dirty || raw.loadFailed) return
        dirty = false
        val text = Library.json.encodeToString(raw)
        main.launch(disk) { runCatching { writeAtomic(libFile, text) } }
    }

    /** `saveNow`, waiting for the disk and saying what went wrong: sync must not record a state the file doesn't hold. */
    private suspend fun saveLibrary(): Throwable? {
        if (raw.loadFailed) return IOException("Your library couldn't be read")
        dirty = false
        val text = Library.json.encodeToString(raw)
        return withContext(disk) { runCatching { writeAtomic(libFile, text) }.exceptionOrNull() }?.also { dirty = true }
    }

    fun go(v: View) {
        if (view == v || (if (v.videos == true) !raw.settings.youtube else v.videos == false && !raw.settings.music)) return
        if (v.videos == !onVideos) { swap(); if (view == v) return entered() }
        stack.add(v)
        pageDir = 1
        entered()
    }

    /** Between Music and YouTube: each side is as you left it. */
    fun side(videos: Boolean) { if (videos != onVideos) { swap(); entered(); offerTour() } }

    private fun swap() {
        val there = aside
        aside = stack.toList()
        stack.clear(); stack.addAll(there)
        pageDir = 0
        swapped = System.nanoTime()
    }

    /** Another page in place of this one. */
    fun replace(v: View) {
        if (view == v) return
        stack[stack.lastIndex] = v
        pageDir = 1
        entered()
    }

    /** The video was closed: its page goes, or coming back to it would start it again. */
    fun leaveVideo() {
        aside = aside.filter { it !is View.Watch }
        if (stack.removeAll { it is View.Watch }) entered()
    }

    /** The next video of a playlist plays: the page of the one before, open or not, is that one's now. */
    fun watching(c: Clip) {
        aside.indexOfLast { it is View.Watch }.let { at -> aside = aside.mapIndexed { i, v -> if (i == at) View.Watch(c) else v } }
        stack.indexOfLast { it is View.Watch }.let { if (it >= 0) stack[it] = View.Watch(c) }
    }

    /** Started last, and so the one you hear: the other one pauses. */
    fun lead(video: Boolean) {
        if (video) player.pause() else tube.pause()
        tube.lead = video
        showPicture()
        PlaybackService.follow(leading)
    }

    /** A bottom tab: its page on its own, like the desktop sidebar. */
    fun tab(v: View) {
        side(videos = v.videos == true)
        // Home again from Home: back to the top, with new picks
        if (v == View.Videos && view == v) { tube.topic = null; tube.refresh() }
        if (v == View.Home && !home.newerThan(60)) refreshHome() // the current picks stay up while new ones are found
        if (stack.size == 1 && view == v) return
        val tabs = if (onVideos) VIDEO_TABS else TABS
        pageDir = (tabs.indexOf(v) - tabs.indexOf(stack.first())).coerceIn(-1, 1).takeIf { it != 0 } ?: -1
        stack.clear(); stack.add(v)
        entered()
    }

    /** From a video to the page it was found on, past the videos before it. */
    fun down() {
        while (stack.size > 2 && stack[stack.lastIndex - 1] is View.Watch) stack.removeAt(stack.lastIndex - 1)
        back()
    }

    fun back(): Boolean {
        if (stack.size <= 1) return false
        stack.removeAt(stack.lastIndex)
        pageDir = -1
        entered()
        return true
    }

    /** A page opened: start what it needs looking up. */
    private fun entered() {
        viewSince = System.nanoTime()
        val video = view is View.Watch
        if (!video && page != behind) {
            navs++
            firstOpen = opened.add(view::class.simpleName.orEmpty())
        }
        behind = page.takeIf { video }
        filter = ""
        showPicture()
        when (val v = view) {
            is View.Watch -> tube.play(v.clip)
            View.Videos -> tube.freshFeed()
            is View.Channel -> tube.channel(v.id)
            is View.LinkedList -> if (tube.linked[v.id]?.isSuccess != true) tube.openLinked(v.id)
            View.Discover -> discover(discoverTab)
            is View.Artist -> {
                findArtistPhotos(listOf(v.name))
                val key = artistKey(v.name)
                if (key !in artistTracks) task("artist") { io { YouTube.search("${v.name} official audio", 24) }.onSuccess { artistTracks[key] = it } }
            }
            is View.Album -> findAlbumSongs(v.name)
            is View.Playlist -> warmUp(raw.playlists[v.name].orEmpty().take(6))
            View.Favorites -> warmUp(raw.favorites.take(6))
            View.Recent -> warmUp(raw.recent.take(6))
            is View.Mix -> warmUp(home.mixes.getOrNull(v.i)?.tracks.orEmpty().take(6))
            else -> {}
        }
    }

    // ---------- Discover ----------

    fun discover(t: DiscoverTab) {
        if (discoverTab != t) { discoverTab = t; viewSince = System.nanoTime() }
        when (t) {
            DiscoverTab.Artists -> { findArtistPhotos(artistNames()); findArtistIdeas() }
            DiscoverTab.Albums -> findAlbums()
            DiscoverTab.Songs -> {}
        }
    }

    private val onAlbums get() = view == View.Discover && discoverTab == DiscoverTab.Albums || view is View.Album

    /** Asks for the albums of who you play, when that changed or they're a day old. What's there stays meanwhile. Until the
     *  page is opened it's only the ones you play most. */
    private fun findAlbums() {
        val artists = topArtists(if (onAlbums) 100 else 10)
        if (artists.isEmpty() || "albums" in busy || albumsOf?.let { (of, at) -> of == artists && System.currentTimeMillis() - at < DAY_MS } == true) return
        task("albums") {
            do {
                val (found, more) = io { albumsFor(ctx.cacheDir, artists) }.getOrNull() ?: break
                if (found.isEmpty()) break
                // the one on screen stays, also when its artist isn't among them anymore
                val open = (view as? View.Album)?.let { v -> albumPicks.firstOrNull { it.title == v.name } }
                albumPicks = found.filter { it.title != open?.title } + listOfNotNull(open)
                albumsOf = if (more) null else artists to System.currentTimeMillis()
            } while (more && onAlbums)
        }
    }

    /** Every song in your library, once: favorites, playlists, history and your files. */
    fun yourSongs(): List<Track> = songsAndSingers().first

    /** How often each artist turns up in your songs, for telling who sings an upload. */
    fun knownSingers(): Map<String, Int> = songsAndSingers().second

    // worked out again only when the library or your files change, not on every frame of a page
    private var songsMemo: Triple<Int, List<Track>, Pair<List<Track>, Map<String, Int>>>? = null

    private fun songsAndSingers(): Pair<List<Track>, Map<String, Int>> {
        val (r, files) = rev to local
        songsMemo?.let { (mr, mf, v) -> if (mr == r && mf === files) return v }
        val seen = HashSet<String>()
        val songs = (lib.favorites.asSequence() + lib.playlists.values.asSequence().flatten() + lib.recent + files).filter { !it.isRadio && seen.add(it.key) }.toList()
        return (songs to singers(songs)).also { songsMemo = Triple(r, files, it) }
    }

    /** Songs you haven't got yet, from the picks made for you: a song from each shelf in turn. */
    fun newSongs(): List<Track> = fresh((home.shelves + home.mixes).map { it.tracks }, yourSongs().map { it.key }.toSet())

    /** The artists you play most, most first; channels and uploaders left out once Deezer says so. */
    fun topArtists(n: Int): List<String> {
        val known = knownSingers()
        val plays = HashMap<String, Pair<String, Int>>()
        for (t in (lib.recent + lib.favorites + lib.playlists.values.flatten()).filter { !it.isRadio }) {
            val name = singer(t, known)
            val key = artistKey(name)
            if (name.isNotBlank() && !(key in artistPhotos && artistPhotos[key] == null)) plays[key] = name to (plays[key]?.second ?: 0) + 1
        }
        return plays.values.sortedWith(compareByDescending<Pair<String, Int>> { it.second }.thenBy { it.first }).take(n).map { it.first }
    }

    /** Everyone on the Artists page. */
    fun artistNames(): List<String> {
        val songs = yourSongs()
        val known = knownSingers()
        // most songs first, as on the page
        return songs.map { singer(it, known) }.filter { it.isNotBlank() }.groupBy(::artistKey).values.sortedByDescending { it.size }.map { it.first() }
    }

    fun artistPhoto(name: String): ArtistInfo? = artistPhotos[artistKey(name)]

    private fun findArtistPhotos(names: List<String>) {
        val missing = names.filter { artistKey(it) !in artistPhotos }
        if (missing.isEmpty() || "photos" in busy) return
        task("photos") {
            var left = missing
            val onPage = { view == View.Discover && discoverTab == DiscoverTab.Artists }
            // a few seconds' worth at a time, so a page with hundreds of artists fills in from the top
            do {
                val (found, later) = io { artistPhotos(ctx.cacheDir, left) }.getOrNull() ?: break
                artistPhotos.putAll(found)
                left = later
                if (onPage()) findArtistIdeas()
            } while (left.isNotEmpty() && onPage())
            // an artist opened meanwhile, whose turn hadn't come
            (view as? View.Artist)?.name?.takeIf { artistKey(it) !in artistPhotos }?.let { n -> io { artistPhotos(ctx.cacheDir, listOf(n)) }.onSuccess { artistPhotos.putAll(it.first) } }
        }
    }

    /** Artists like yours, once the photos say which of the names you play are artists. */
    private fun findArtistIdeas() {
        if (artistIdeas.isNotEmpty() || "ideas" in busy) return
        val yours = topArtists(40).mapNotNull(::artistPhoto).map { it.id to it.name }
        if (yours.isNotEmpty()) task("ideas") { io { relatedArtists(yours) }.onSuccess { artistIdeas = it } }
    }

    /** An album's songs: from your files when you have it there, else all that are on it, not only the ones you played. */
    fun albumSongs(name: String): List<Track> {
        val own = yourSongs().filter { it.album == name }
        val pick = albumPicks.firstOrNull { it.title == name }
        return if (pick != null && own.all { it.isYouTube }) pick.tracks else own
    }

    fun findAlbumSongs(name: String) {
        val a = albumPicks.firstOrNull { it.title == name && it.tracks.isEmpty() } ?: return
        if (albumSongs(name).isNotEmpty() || "album $name" in busy) return
        albumProblem = null
        task("album $name") {
            io { albumTracks(ctx.cacheDir, a) }.onSuccess { found -> albumPicks = albumPicks.map { if (it.title == name) it.copy(tracks = found) else it } }
                .onFailure { albumProblem = name to why(it) }
        }
    }

    // ---------- your picture, notifications, the tour ----------

    /** A picture from the phone as your profile picture: the middle square, kept small. */
    fun setAvatar(uri: Uri) = main.launch {
        io {
            val src = ImageDecoder.createSource(ctx.contentResolver, uri)
            val bmp = ImageDecoder.decodeBitmap(src) { d, info, _ ->
                d.setTargetSampleSize(maxOf(1, minOf(info.size.width, info.size.height) / 512))
                d.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
            val side = minOf(bmp.width, bmp.height)
            val square = Bitmap.createScaledBitmap(Bitmap.createBitmap(bmp, (bmp.width - side) / 2, (bmp.height - side) / 2, side, side), 256, 256, true)
            pictureText(square)
        }.onSuccess { setProfile(raw.profile.copy(picture = it)) }.onFailure { toast("Couldn't use that picture") }
    }

    fun setProfile(p: Profile) {
        val redraw = p.picture != raw.profile.picture
        raw.profile = p
        changed()
        if (redraw) main.launch { showAvatar() }
    }

    private fun pictureText(b: Bitmap): String =
        ByteArrayOutputStream().also { b.compress(Bitmap.CompressFormat.JPEG, 85, it) }.toByteArray().let { Base64.encodeToString(it, Base64.NO_WRAP) }

    private suspend fun showAvatar() {
        val picture = raw.profile.picture
        val shown = io { Base64.decode(picture, Base64.DEFAULT).let { BitmapFactory.decodeByteArray(it, 0, it.size) }?.asImageBitmap() }.getOrNull()
        if (picture == raw.profile.picture) avatar = shown
    }

    /** A new version to get, or this one's notes not opened yet. */
    val unread get() = (update is Update.Available && !bellSeen) || (lib.seenVersion != VERSION && Updater.whatsNew.isNotEmpty())

    fun openNotices() {
        notices = true
        bellSeen = true
        if (raw.seenVersion != VERSION) { raw.seenVersion = VERSION; changed() }
    }

    fun startTour() { tab(View.Home); hint = false; tour = 0 }

    fun endTour() {
        tour = null
        if (!hint) raw.tourPending = false
        if (raw.settings.youtube) raw.switchShown = true
        changed()
    }

    fun toast(s: String) { toast = s to System.nanoTime() }

    fun task(tag: String, work: suspend () -> Unit) {
        busy[tag] = Unit
        main.launch { try { work() } finally { busy.remove(tag) } }
    }

    fun online() = ctx.getSystemService(ConnectivityManager::class.java).activeNetwork != null
    /** On mobile data, or a Wi-Fi that counts what you use. */
    fun metered() = ctx.getSystemService(ConnectivityManager::class.java).isActiveNetworkMetered

    fun playsOffline(t: Track) = t.isLocal && !t.isServer || downloads.has(t) || t.isYouTube && playback.replayed(t.ref) != null

    suspend fun <T> io(f: () -> T): Result<T> = withContext(Dispatchers.IO) { runCatching(f) }

    // ---------- sources ----------

    fun scan() = task("local") { readFiles() }

    suspend fun readFiles() {
        val may = ctx.checkSelfPermission(FILES) == PackageManager.PERMISSION_GRANTED
        io { inNameOrder((if (may) scanMusic(ctx) else emptyList()) + server.songs()) }.onSuccess { local = it }
    }

    /** For the car: your own songs with these words, then YouTube's. */
    suspend fun lookFor(words: String): List<Track> {
        val own = findIn(sequenceOf<List<Track>>(raw.favorites, raw.recent, local) + raw.playlists.values.asSequence(), words).take(10)
        return (own + io { YouTube.search(words, 24) }.getOrDefault(emptyList())).distinctBy { it.key }
    }

    fun searchYouTube() {
        val q = ytQuery.trim()
        if (q.isEmpty()) return
        task("yt") {
            io { YouTube.search(q, 24) }.onSuccess { yt = it; ytAt = System.nanoTime(); warmUp(it.take(6)) }.onFailure { toast("YouTube: ${it.message ?: "search failed"}") }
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
        if (!query.startsWith("http")) task("stations") { io { radioSearch(ctx.cacheDir, query, false) }.onSuccess { if (ytQuery == query) { stations = it; stationsAt = System.nanoTime() } } }
        if (!private && raw.searched(query)) changed()
    }

    fun clearSearches() { raw.searches.clear(); changed() }
    fun forgetSearch(q: String) { raw.searches.remove(q); changed() }
    fun searchedVideos(q: String) { if (!private && raw.searched(q, raw.videoSearches)) changed() }
    /** One of the video searches, or all of them. */
    fun forgetVideoSearches(q: String?) { if (q == null) raw.videoSearches.clear() else raw.videoSearches.remove(q); changed() }

    fun watchedVideo(c: Clip) {
        if (private || raw.settings.pauseHistory) return
        val old = raw.watched.firstOrNull { it.id == c.id }
        raw.watched.remove(old)
        // a trace of it being opened, also when it's left at once
        raw.watched.add(0, c.copy(stopped = maxOf(old?.stopped ?: 0.0, 0.1), seen = unixNow()))
        while (raw.watched.size > WATCHED) raw.watched.removeAt(raw.watched.lastIndex)
        changed()
    }

    /** Where a video in the history was left. True when that's news. */
    fun stoppedAt(id: String, at: Double, length: Double): Boolean {
        if (private || raw.settings.pauseHistory) return false
        val i = raw.watched.indexOfFirst { it.id == id && kotlin.math.abs(it.stopped - at) > 1 }
        if (i < 0) return false
        // the player's length is a little off the one lists show
        raw.watched[i] = raw.watched[i].let { it.copy(stopped = at, length = if (it.length > 0) it.length else length) }
        changed()
        return true
    }

    /** One of the videos you watched, saved or liked, or all of them. */
    fun forgetClip(list: MutableList<Clip>, id: String?) { if (id == null) list.clear() else list.removeAll { it.id == id }; changed() }

    fun like(c: Clip) {
        raw.disliked.remove(c.id)
        if (!raw.liked.removeAll { it.id == c.id }) raw.liked.add(0, c)
        changed()
    }

    fun dislike(c: Clip) {
        raw.liked.removeAll { it.id == c.id }
        if (!raw.disliked.remove(c.id)) raw.disliked.add(0, c.id)
        changed()
    }

    fun later(c: Clip, quiet: Boolean = false) {
        val had = raw.watchLater.removeAll { it.id == c.id }
        if (!had) raw.watchLater.add(0, c)
        if (!quiet) toast(if (had) "Removed from Watch later" else "Saved to Watch later")
        changed()
    }

    fun subscribed(id: String) = lib.channels.any { it.id == id }

    fun subscribe(c: Channel) {
        val had = raw.channels.removeAll { it.id == c.id }
        if (!had) raw.channels.add(0, c)
        toast(if (had) "Unsubscribed from ${c.name}" else "Subscribed to ${c.name}")
        changed()
        tube.channelsChanged()
    }

    // ---------- playlists of videos ----------

    /** What a page of videos is called and holds. */
    fun kept(v: View): Pair<String, List<Clip>>? = when (v) {
        // copied: the library changes its lists in place
        View.Later -> "Watch later" to lib.watchLater.toList()
        View.Liked -> "Liked videos" to lib.liked.toList()
        View.Watched -> "History" to lib.watched.toList()
        is View.VideoList -> lib.videoLists.firstOrNull { it.id == v.id }?.let { it.name to it.clips }
        is View.LinkedList -> tube.linked[v.id]?.getOrNull()
        else -> null
    }

    private fun changeList(id: String, change: (List<Clip>) -> List<Clip>) { raw.changeList(id) { it.copy(clips = change(it.clips)) }; changed() }

    /** Into the playlist, or out of it again. */
    fun putIn(id: String, c: Clip) = changeList(id) { all -> if (all.any { it.id == c.id }) all.filter { it.id != c.id } else all + c }

    fun putInNew(name: String, c: Clip) = changeList(raw.videoList(name).id) { all -> if (all.any { it.id == c.id }) all else all + c }

    /** A video to where another one is. */
    fun moveClip(list: String, id: String, to: String) = changeList(list) { all ->
        val at = all.indexOfFirst { it.id == to }
        val c = all.firstOrNull { it.id == id }
        if (c == null || at < 0) all else all.filter { it.id != id }.toMutableList().apply { add(at, c) }
    }

    /** Names a playlist, or makes one when there's no `id`. False when the name is taken. */
    fun nameVideoList(id: String, name: String): Boolean {
        if (raw.videoLists.any { it.name == name && it.id != id }) { toast("You already have a playlist called $name"); return false }
        if (id.isEmpty()) go(View.VideoList(raw.videoList(name).id)) else raw.changeList(id) { it.copy(name = name) }
        changed()
        return true
    }

    fun deleteVideoList(l: VideoList) {
        raw.videoLists.removeAll { it.id == l.id }
        if (view == View.VideoList(l.id)) back()
        stack.removeAll { it == View.VideoList(l.id) }
        toast("Deleted ${l.name}")
        changed()
    }

    /** Keep a playlist that was opened by its link. */
    fun keepLinked(name: String, clips: List<Clip>) {
        val own = raw.videoList(name).id
        changeList(own) { all -> (all + clips).distinctBy { it.id } }
        toast("Saved $name")
        replace(View.VideoList(own))
    }

    /** What's now known of videos that came as ids alone, or without a length. */
    fun nameClips(found: Map<String, Clip>) {
        fun named(c: Clip) = if (c.title.isEmpty()) found[c.id]?.copy(stopped = c.stopped) ?: c else c
        raw.watchLater.replaceAll(::named)
        raw.liked.replaceAll(::named)
        raw.videoLists.replaceAll { it.copy(clips = it.clips.map(::named)) }
        raw.watched.replaceAll { c -> found[c.id]?.takeIf { c.length <= 0 }?.copy(stopped = c.stopped, seen = c.seen) ?: c }
        changed()
    }

    /** A moment awake with the screen off, for the next video to be looked up. */
    fun stayAwake() {
        ctx.getSystemService(android.os.PowerManager::class.java).newWakeLock(android.os.PowerManager.PARTIAL_WAKE_LOCK, "sonavelt:next").apply { setReferenceCounted(false) }.acquire(20_000)
    }

    /** `only` one of what a file can hold, or all of it. */
    fun openBring(only: String? = null) { bringOnly = only; brought = null; bringing = true }

    fun closeBring() { bringing = false; brought = null; bringProblem = null }

    /** Look through a file with what you have on YouTube or in another app. */
    fun readKept(uri: Uri, name: String) {
        bringProblem = null
        task("bring-file") {
            io { (ctx.contentResolver.openInputStream(uri) ?: throw IOException("Couldn't open the file")).use { readTakeout(name, it) } }
                .onSuccess { if (bringing) brought = it }.onFailure { bringProblem = if (it is IOException) why(it) else "Couldn't open the file" }
        }
    }

    /** The playlists of a channel, by its address. */
    fun readChannel(link: String) {
        bringProblem = null; bringOnly = null
        task("bring-file") { io { Brought(lists = Videos.playlistsOf(link)) }.onSuccess { if (bringing) brought = it }.onFailure { bringProblem = why(it) } }
    }

    fun bring(b: Brought) {
        raw.bring(b)
        closeBring()
        changed()
        tube.channelsChanged()
        toast("Imported")
        go(if (b.lists.isNotEmpty()) View.VideoLists else if (b.channels.isNotEmpty()) View.Subscriptions else if (b.later.isNotEmpty()) View.Later else if (b.liked.isNotEmpty()) View.Liked else View.Watched)
    }

    fun hideVideo(c: Clip, wholeChannel: Boolean) {
        val fb = raw.feedback
        if (wholeChannel) {
            if (c.channelId !in fb.hiddenChannels) fb.hiddenChannels.add(0, c.channelId)
            toast("${c.channel.ifEmpty { "This channel" }} won't be recommended")
        } else {
            fb.hiddenVideos.add(0, c.id)
            while (fb.hiddenVideos.size > 500) fb.hiddenVideos.removeAt(fb.hiddenVideos.lastIndex)
            toast("Video hidden")
        }
        changed()
        tube.leaveOutHidden()
    }

    /** A Spotify or YouTube playlist link, saved as a playlist of the same songs. */
    fun importLink(url: String) {
        val u = url.trim()
        when {
            spotifyLink(u) != null -> importSpotify(u)
            u.startsWith("http") && "list=" in u -> importYouTube(u)
            else -> toast("Paste a Spotify or YouTube playlist link")
        }
    }

    private fun startImport(job: Importing): Boolean {
        if ("import" in busy) { toast("Still importing the last one"); return false }
        importing = job
        return true
    }

    /** A public Spotify playlist or album, saved as a playlist of the same songs found on YouTube. */
    private fun importSpotify(url: String) {
        if (!startImport(Importing("Spotify playlist", 0))) return
        task("import") {
            io { spotifyList(url) }.onSuccess { list ->
                val job = Importing(list.name, list.songs.size, list.cover)
                importing = job
                val tracks = io { findOnYouTube(list.songs, job.done) }.getOrDefault(emptyList())
                imported(list.name, if (list.album) tracks.map { it.copy(album = list.name) } else tracks)
            }.onFailure { importing = null; toast(it.message ?: "Couldn't read that playlist") }
        }
    }

    /** A YouTube playlist link, saved under its own name. */
    private fun importYouTube(url: String) {
        if (!startImport(Importing("YouTube playlist", 0))) return
        task("import") {
            io { YouTube.playlist(url) }.onSuccess { (title, tracks) -> imported(title, tracks) }.onFailure { importing = null; toast("Couldn't load the playlist") }
        }
    }

    /** An .m3u playlist or a Spotify export .csv; songs only on another computer are looked up on YouTube. */
    fun importFile(uri: Uri, fileName: String) {
        val text = runCatching { ctx.contentResolver.openInputStream(uri)!!.use { it.bufferedReader().readText() } }.getOrElse { toast("Couldn't read that file"); return }
        val stem = fileName.substringBeforeLast('.').ifBlank { "Imported" }
        val (tracks, wanted) = if (fileName.endsWith(".csv", ignoreCase = true)) emptyList<Track>() to fromSpotifyCsv(text).take(150) else fromM3u(text)
        if (tracks.isEmpty() && wanted.isEmpty()) return toast("No songs found in that file")
        if (wanted.isEmpty()) return imported(stem, tracks, tracks.size)
        val job = Importing(stem, tracks.size + wanted.size)
        if (!startImport(job)) return
        job.done.set(0)
        task("import") { imported(stem, tracks + io { findOnYouTube(wanted, job.done) }.getOrDefault(emptyList())) }
    }

    private fun imported(title: String?, tracks: List<Track>, wanted: Int = importing?.total ?: 0) {
        val job = importing
        importing = null
        if (tracks.isEmpty()) return toast("None of those songs were found on YouTube")
        val base = title ?: "YouTube playlist"
        val name = generateSequence(1) { it + 1 }.map { if (it == 1) base else "$base $it" }.first { it !in raw.playlists }
        toast(if (wanted > tracks.size) "Added $name · found ${tracks.size} of $wanted songs" else "Added $name · ${count(tracks.size, "song")}")
        job?.cover?.let { raw.covers[name] = it }
        raw.playlists[name] = tracks.toMutableList()
        changed()
        go(View.Playlist(name))
    }

    fun searchRadio(q: String, byTag: Boolean, label: String) {
        radioLabel = label
        task("radio") {
            io { radioCached(ctx.cacheDir, q, byTag) }.getOrNull()?.let { if (radioLabel == label) arrived(it) }
            io { radioSearch(ctx.cacheDir, q, byTag) }
                .onSuccess { if (radioLabel == label) arrived(it) }
                .onFailure { toast("Radio directory unreachable: ${it.message}") }
        }
    }

    private fun arrived(list: List<Track>) {
        if (list.map { it.src } != radios.map { it.src }) radiosAt = System.nanoTime()
        radios = list
    }

    fun curated() { arrived(curatedRadios()); radioLabel = "Our picks" }

    private fun fetchLyrics() {
        val t = current ?: return
        if (t.isRadio || t.key in lyrics) return
        task("lyrics") {
            val l = io { lyrics(t) }.getOrNull()
            lyrics[t.key] = l
            // then line them up with this upload by its sound, when there's a recording to compare it with
            if (l == null || !t.isYouTube || l.length <= 0 || l.raw.isEmpty()) return@task
            val fit = io { lyricFit(ctx.cacheDir, t, l) }.getOrNull()
            if (fit == null) {
                // the words alone rather than a line lit seconds too early or late
                if (speedEdit(t.title) && lyrics[t.key] === l) lyrics[t.key] = Lyrics(false, l.lines)
                return@task
            }
            if (lyrics[t.key] === l) lyrics[t.key] = Lyrics(true, l.raw.map { (ts, s) -> ts * fit.ratio + fit.offset to s }, l.raw, l.length, l.artist, l.title, fit, l.words, fit.ratio)
        }
    }

    private var homeTried = 0L
    /** A sync brought songs the picks should follow: rebuild Home as soon as it's on screen and not being built already. */
    private var homeAgain = false
    /** The next sync was asked for with the refresh button. */
    private var syncAsked = false

    fun refreshHome() {
        if ("home" in busy || !raw.settings.music) return
        homeTried = nowSecs()
        val taste = taste(raw)
        task("home") {
            val built = buildHome(taste, ctx.cacheDir).orKeep(home)
            if (built === home) return@task
            val seen = raw.feedback.impressions
            // a pick counts as shown once per half hour, however often Home is reopened
            val shownLately = if (home.newerThan(1800)) home.shelves.flatMap { it.tracks }.map { it.key }.toSet() else emptySet()
            built.shelves.flatMap { it.tracks }.filter { it.key !in shownLately }.forEach { seen.merge(it.key, 1, Int::plus) }
            if (seen.size > 3000) seen.entries.removeAll { it.value <= 1 }
            changed()
            withContext(Dispatchers.IO) { built.save(homeFile) }
            home = built
            PlaybackService.newPicks()
            warmHome()
        }
    }

    /** Look up the audio addresses of YouTube songs likely to play next, so they start at once. */
    fun warmUp(tracks: List<Track>, heads: Int = 3) {
        val ids = tracks.filter { it.isYouTube && !downloads.has(it) }.map { it.ref }.filter { !YouTube.fresh(it) && it !in warming }.take(2) // asked for many at once, YouTube refuses
        if (ids.isEmpty() || warming.size >= 6 || YouTube.refusedLately) return
        warming += ids
        main.launch(warmers) {
            // the addresses, and the first seconds of the likeliest: enough to start on, without spending much data
            ids.mapIndexed { i, id -> async { runCatching { YouTube.audioUrl(id) }.onSuccess { if (i < heads) playback.precache(id) } } }.awaitAll()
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

    /** Whether similar songs are to follow the last one in the queue. */
    private fun keepsPlaying() = raw.settings.keepPlaying && repeat == Repeat.Off && current?.isRadio == false

    /** Look up songs like the one playing, to go on with when the queue ends. */
    private fun findSimilar() {
        val t = current?.takeIf { !it.isRadio } ?: return
        val play = plays
        asked = play
        finding = true
        task("similar") {
            val mix = io { similar(t) }.getOrDefault(emptyList())
            if (play != plays) return@task // you've moved on
            finding = false
            val songs = followUps(mix, raw, queue)
            val go = waiting
            waiting = false
            if (songs.isEmpty()) { if (go) toast("No similar songs found"); return@task }
            added = added + songs.map { it.key }
            songs.forEach { registry[it.key] = it }
            player.addMediaItems(songs.map(::mediaItem))
            if (go) { player.seekToNextMediaItem(); start() } else warmUp(songs.take(1))
        }
    }

    /** Start from one song and go on with songs like it, in place of the queue. */
    fun playSimilar(t: Track) {
        val i = player.currentMediaItemIndex
        if (current?.src == t.src && (player.playbackState == Player.STATE_READY || player.playbackState == Player.STATE_BUFFERING)) {
            player.removeMediaItems(i + 1, player.mediaItemCount)
            player.removeMediaItems(0, i)
            added = emptySet()
            player.play()
        } else playList(listOf(t), 0)
        toast("Finding similar songs")
        findSimilar()
    }

    private fun setQueue(list: List<Track>, i: Int, startMs: Long = 0) = player.setMediaItems(items(list), i, startMs)

    /** A list as the player takes it, in place of the queue. */
    private fun items(list: List<Track>): List<MediaItem> {
        added = emptySet()
        list.forEach { registry[it.key] = it }
        return list.map(::mediaItem)
    }

    /** With shuffle on, a list plays in random order after the one you picked. */
    private fun inOrder(list: List<Track>, i: Int): Pair<List<Track>, Int> =
        if (shuffle && !list[i].isRadio) listOf(list[i]) + list.filterIndexed { k, _ -> k != i }.shuffled() to 0 else list to i

    /** `playList` for the car, whose controller puts the songs in the player itself. */
    fun lineUp(list: List<Track>, i: Int): Pair<List<MediaItem>, Int> {
        lead(video = false)
        waiting = false
        return inOrder(list, i).let { (line, first) -> items(line) to first }
    }

    /** Play a whole list (library, favorites, playlist) starting at `i`. */
    fun playList(list: List<Track>, i: Int) {
        if (list.isEmpty()) return
        inOrder(list, i).let { (line, first) -> setQueue(line, first) }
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
            // the songs that were to follow belong to the one you're leaving
            queue.withIndex().filter { (i, q) -> i > player.currentMediaItemIndex && q.key in added }.reversed().forEach { player.removeMediaItem(it.index) }
            added = added - t.key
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

    /** When a synced lyric line should show in this upload: fitted lines already are in its time, apart from
     *  parts without music after the stretch that was compared. */
    fun lyricTime(t: Track, ts: Double): Double {
        val parts = if (t.isYouTube) offtopic[t.ref].orEmpty() else emptyList()
        val until = lyrics[t.key]?.fit?.until ?: return lyricTime(ts, parts)
        return lyricTime(ts, parts.filter { it.first >= until })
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
        retries = 0
        waitsForNet = false
        player.prepare()
        player.play()
    }

    fun togglePlay() {
        waiting = false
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
        if (player.hasNextMediaItem()) return player.seekToNextMediaItem()
        if (!finding && keepsPlaying()) findSimilar()
        waiting = finding
        player.pause()
    }

    fun prev() = player.seekToPrevious()

    fun seek(secs: Double) {
        if (current?.isRadio == false) player.seekTo((secs.coerceAtLeast(0.0) * 1000).toLong())
    }

    fun position(): Double = player.currentPosition / 1000.0
    fun duration(): Double? = player.duration.takeIf { it > 0 && current?.isRadio == false }?.div(1000.0) ?: current?.duration

    /** Waiting for the first audio: a lookup, a stream starting up, a station connecting. */
    fun loading() = waiting || buffering && player.playWhenReady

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
                !online() && !list[act.i].isRadio && !playsOffline(list[act.i]) -> toast("Not downloaded. It plays again once you're online")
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
                added = added - t.key
                player.addMediaItem(if (current != null) (player.currentMediaItemIndex + 1).coerceAtMost(player.mediaItemCount) else 0, mediaItem(t))
                toast("Playing next: ${t.title}")
            }
            is RowAct.Enqueue -> {
                val t = list[act.i]
                registry[t.key] = t
                val at = queue.withIndex().firstOrNull { (i, q) -> i > qpos && q.key in added }?.index ?: player.mediaItemCount
                added = added - t.key
                player.addMediaItem(at, mediaItem(t))
                toast("Added to queue: ${t.title}")
            }
            is RowAct.Similar -> playSimilar(list[act.i])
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
                View.Downloads -> downloads.remove(listOf(list[act.i]))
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
        if (view == View.Playlist(name)) back()
        raw.deletePlaylist(name)
        changed()
    }

    /** False when the name is empty or taken. */
    fun renamePlaylist(from: String, to: String): Boolean {
        val name = raw.renamePlaylist(from, to) ?: return false
        stack.replaceAll { if (it == View.Playlist(from)) View.Playlist(name) else it }
        changed()
        return true
    }

    fun updateSettings(f: (Settings) -> Settings) {
        val before = raw.settings
        raw.settings = f(before)
        if (raw.settings.level != before.level) playback.evenOut(raw.settings.level)
        if (raw.settings.run { listOf(eqCurve, equalizes, headphones) } != before.run { listOf(eqCurve, equalizes, headphones) }) Sound.apply(raw.settings, output)
        if (raw.settings.speed != before.speed) applySpeed()
        changed()
    }

    // ---------- equalizer ----------

    private fun heardThrough() {
        val now = listeningThrough(ctx.getSystemService(AudioManager::class.java).getDevices(AudioManager.GET_DEVICES_OUTPUTS))
        if (now == output && raw.settings.eqOutput != null) return
        output = now
        updateSettings { it.eqGoesTo(now) }
        Sound.apply(raw.settings, now)
    }

    fun loadHeadphones() {
        if (headphoneModels?.isSuccess == true || "headphones" in busy) return
        headphoneModels = null
        task("headphones") { headphoneModels = io { allHeadphones(ctx.cacheDir) } }
    }

    /** Even out this pair: remembered for whenever it's connected. */
    fun correct(output: String, m: HeadphoneModel) = task("correction") {
        io { correction(m) }.onSuccess { h -> updateSettings { it.copy(headphones = it.headphones + (output to h), eqOn = true) } }.onFailure { toast(why(it)) }
    }

    /** What's playing, video or song, for the equalizer's bars. */
    fun scopeHeard(): Scope? = if (tube.playing) tube.scope else playback.scope.takeIf { playing }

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
                { r -> r?.let { if (quiet) toast("Sonavelt ${it.version} is available. See Notifications"); Update.Available(it) } ?: Update.UpToDate },
                { e -> if (quiet) Update.Idle else Update.Failed(e.message ?: "Couldn't reach GitHub") },
            )
        }
    }

    /** Download the new APK and open the system installer on it. */
    fun installUpdate() {
        val r = (update as? Update.Available)?.release ?: return
        update = Update.Installing(r.version)
        main.launch {
            io { Updater.download(ctx, r).let { it to Updater.refusal(ctx, it) } }.fold(
                // stays available: if the install is cancelled, the button is still there. Android has the last word on a refusal too
                { (apk, why) -> Updater.install(ctx, apk); update = why?.let { Update.Failed(it) } ?: Update.Available(r) },
                { e -> update = Update.Failed(e.message ?: "Download failed") },
            )
        }
    }

    fun clearCache() = main.launch {
        io { playback.clearCache() }
        cacheBytes = 0
        toast("Cleared the replay cache")
    }

    /** The heart of an album or a mix: keeps it in your library as a playlist, or lets go of it. One you changed is yours: it's opened. */
    fun keep(title: String, tracks: List<Track>) {
        val kept = raw.playlists[title]
        if (kept != null && kept.map { it.key } != tracks.map { it.key }) return go(View.Playlist(title))
        if (kept != null) raw.deletePlaylist(title) else raw.playlists[title] = tracks.toMutableList()
        changed()
        toast(if (kept != null) "Removed $title from your library" else "Saved $title to your library")
    }

    fun moveQueue(from: Int, to: Int) {
        if (from == to) return
        queue.getOrNull(from)?.let { added = added - it.key } // placed by you now
        player.moveMediaItem(from, to)
    }

    fun addToPlaylist(name: String, t: Track) {
        raw.playlists.getOrPut(name) { mutableListOf() }.add(t)
        changed()
    }

    // ---------- sync ----------

    /** The app came to the foreground: sync, unless one started less than a minute ago. */
    fun opened() {
        open = true
        showPicture()
        if (sync != null) syncClock.opened(SystemClock.elapsedRealtime())
        lookedElsewhere = 0
    }

    /** The picture is on the video's page and in the mini player, which Now playing has no room for. */
    private fun showPicture() = tube.picture(open && (view is View.Watch || tube.lead && page != View.NowPlaying))

    /** Off screen: the 5-minute poll stops; a sync for a change just made still goes out. */
    fun closed() {
        open = false
        showPicture()
        tube.keepPlace()
        saveNow()
        syncClock.closed()
    }

    /** Something sync carries that isn't worth a sync of its own while it changes all along: a video was paused. */
    fun syncSoon() { if (sync != null) syncClock.edited(SystemClock.elapsedRealtime()) }

    /** Starts a sync when one is due, and notices changes to what sync carries. */
    private fun syncTick() {
        if (sync == null || raw.loadFailed) return
        val now = SystemClock.elapsedRealtime()
        if (rev != printRev && now - printAt >= 2_000) {
            printRev = rev
            printAt = now
            val print = fingerprint(raw)
            if (print != syncPrint) syncClock.edited(now)
            syncPrint = print
        }
        if (syncClock.ready(now) && "sync" !in busy && syncAsk == null) syncStart()
    }

    /** A missing or unreadable library must not be treated as deletions. Reset the sync snapshot before saving again. */
    private fun setAside() {
        raw.loadFailed = true
        val st = sync
        st?.snapshot = Docs()
        val text = st?.encode()
        task("sync-key") {
            val failed = withContext(disk) {
                setAsideUnreadable(raw, libFile) { text?.let { SyncState.save(syncFile, it).exceptionOrNull() } }
            }
            failed?.let { syncStatus = syncStatus.copy(error = "Your library couldn't be read, so sync is paused: ${why(it)}") }
            if (failed != null || !firstRun) main.launch {
                delay(900)
                toast(if (failed == null) "Couldn't read your library. A copy was kept" else "Couldn't read your library. Changes won't be saved")
            }
        }
    }

    private fun identity(st: SyncState) = Nostr.Identity.fromNsec(st.nsec) ?: throw IllegalArgumentException(NOT_A_SYNC_LINK)

    private fun syncStart() {
        val st = sync ?: return
        val relays = st.relays.toList()
        syncClock.started(SystemClock.elapsedRealtime(), open)
        syncStatus = syncStatus.copy(running = true, relays = relays.size)
        task("sync") {
            val fetched = io { Nostr.read(relays, identity(st)) }
            syncStatus = syncStatus.copy(running = false)
            if (sync !== st) return@task
            val remote = fetched.getOrElse { syncStatus = syncStatus.copy(error = why(it)); return@task }
            syncStatus = syncStatus.copy(answered = remote.answered.size)
            if (remote.answered.isEmpty()) syncStatus = syncStatus.copy(error = "Waiting for a connection") else syncRun(st, remote, null)
        }
    }

    /** Merges what the relays hold into the library, saves both, and sends the docs the relays lack to the relays that
     *  answered: one that didn't may hold a doc from a newer Sonavelt. */
    private suspend fun syncRun(st: SyncState, remote: Nostr.Fetched, agreed: Int?) {
        if (raw.loadFailed) return
        val now = unixNow()
        val full = fullDue(st, now)
        // Relay edits can save st while the library write is pending. Keep its previous snapshot until success.
        val next = st.copy()
        val picture = raw.profile.picture
        val taste = SyncTaste(raw)
        val channels = raw.channels.map { it.id }
        // a Confirm changes nothing, so the removals are counted afresh here; an answer covers only that same count
        var outcome = cycle(raw, next, remote.docs, now, false)
        if (outcome is Cycle.Confirm && outcome.n == agreed) outcome = cycle(raw, next, remote.docs, now, true)
        val publish = when (val c = outcome) {
            is Cycle.Confirm -> { syncAsk = SyncAsk(st, remote, c.n); return }
            is Cycle.Done -> c.publish
        }
        changed()
        if (raw.profile.picture != picture) main.launch { showAvatar() }
        if (raw.channels.map { it.id } != channels) tube.channelsChanged()
        if (taste.wantsNewPicks(SyncTaste(raw), syncAsked)) homeAgain = true
        syncAsked = false
        // the merge's own changes aren't edits to sync again
        syncPrint = fingerprint(raw)
        printRev = rev
        val error = saveInOrder({ saveLibrary() }, {
            st.snapshot = next.snapshot
            st.unsupported = next.unsupported
            saveSync(st)
        })
        if (sync !== st) return
        if (error != null) { syncStatus = syncStatus.copy(error = error); return }
        val own = sharePlaying(st, remote.docs)
        if (publish.isEmpty() && own == null) {
            st.lastSync = now
            syncStatus = syncStatus.copy(lastOk = now, error = null)
            return
        }
        val docs = publish.mapNotNull { name -> st.snapshot.docJson(name, now)?.let { name to it } } + listOfNotNull(own?.let { PLAYING to it })
        syncStatus = syncStatus.copy(running = true)
        val accepted = io {
            val id = identity(st)
            Nostr.publish(remote.answered, docs.flatMap { (name, json) -> Nostr.seal(id, name, json, remote.stamp(now)) })
        }.getOrDefault(emptyList())
        syncStatus = syncStatus.copy(running = false)
        if (sync !== st) return
        syncStatus = syncStatus.copy(answered = accepted.size)
        if (accepted.isEmpty()) {
            // the relays still differ, so the next sync sends the same docs again
            syncStatus = syncStatus.copy(error = "No relay took the changes")
            return
        }
        val done = unixNow()
        st.lastSync = done
        sent = maxOf(sent, sending)
        if (full) st.lastFull = done
        syncStatus = syncStatus.copy(lastOk = done, error = saveSync(st)?.let { "Couldn't save sync state: ${why(it)}" })
    }

    /** Writes sync.json, unless sync was turned off or given another key meanwhile: that would bring the old key back. */
    private suspend fun saveSync(st: SyncState): Throwable? {
        if (sync !== st) return null
        val text = st.encode()
        return withContext(disk) { SyncState.save(syncFile, text) }.exceptionOrNull()
    }

    /** The answer to "Remove n songs from all your devices?", run against what the asking sync fetched. */
    fun answerSync(remove: Boolean) {
        val ask = syncAsk ?: return
        syncAsk = null
        val st = sync?.takeIf { it === ask.st } ?: return
        if (!remove) {
            keepRemoved(raw, st.snapshot, unixNow())
            changed()
        }
        task("sync") { syncRun(st, ask.remote, ask.n.takeIf { remove }) }
    }

    /** Turns sync on with this key and these relays, from nothing on this device, and syncs right away. Null when it
     *  worked, else what went wrong. */
    private suspend fun syncBegin(nsec: String, relays: List<String>): String? {
        val st = SyncState(nsec, relays)
        val text = st.encode()
        withContext(disk) { SyncState.save(syncFile, text) }.exceptionOrNull()?.let { return "Couldn't save the sync key: ${why(it)}" }
        sync = st
        syncAsk = null
        syncStatus = SyncStatus(relays = relays.size, error = if (raw.loadFailed) "Your library couldn't be read, so sync is paused" else null)
        syncPrint = fingerprint(raw)
        printRev = rev
        syncClock.at(SystemClock.elapsedRealtime())
        return null
    }

    fun turnOnSync() {
        if ("sync-key" in busy) return
        task("sync-key") { syncBegin(withContext(Dispatchers.IO) { Nostr.Identity.generate().nsec() }, Nostr.DEFAULT_RELAYS)?.let(::toast) }
    }

    /** Joins with a pasted or scanned link; what went wrong goes to `note`, null when it worked. */
    fun joinSync(text: String, replace: Boolean = false, note: (String?) -> Unit) {
        if ("sync-key" in busy) return
        task("sync-key") {
            // checking the key is elliptic-curve math
            val (nsec, relays) = withContext(Dispatchers.IO) { parsePair(text) } ?: return@task note(NOT_A_SYNC_LINK)
            if (sync?.nsec == nsec) return@task note("This device already syncs with that link")
            // switching groups is a choice to confirm
            if (sync != null && !replace) {
                syncReplace = { joinSync(text, replace = true, note) }
                return@task
            }
            val error = syncBegin(nsec, relays)
            if (error == null) toast("Joined your other device")
            note(error)
        }
    }

    /** The refresh button: a sync now instead of at the next change or check. */
    fun syncNow() { syncAsked = true; syncClock.at(SystemClock.elapsedRealtime()) }

    /** What another device played last, when that's news here. */
    fun offered(): Playing? = sync?.let { st -> elsewhere?.takeIf { !playing && it.offered(st.device, st.heard, unixNow()) } }

    fun takeOver(p: Playing) {
        current?.let { rememberPosition(it, position()) }
        shuffle = false
        setQueue(p.tracks(), p.index, (p.place(unixNow()) * 1000).toLong())
        start()
    }

    /** As if heard here: it comes back only when the other device plays again. */
    fun passOver(p: Playing) {
        val st = sync ?: return
        st.heard = p.at
        sent = p.at
        elsewhere = null
        main.launch { saveSync(st) }
    }

    private var lookedElsewhere = 0L

    /** Asks for what plays elsewhere alone, between the syncs, while Home is in front of you with nothing playing. */
    private fun lookElsewhere() {
        val st = sync ?: return
        val now = SystemClock.elapsedRealtime()
        if (!open || playing || onVideos || view != View.Home || "elsewhere" in busy || lookedElsewhere > 0 && now - lookedElsewhere < 20_000) return
        lookedElsewhere = now
        val relays = st.relays.toList()
        task("elsewhere") {
            val found = io { Nostr.readOne(relays, identity(st), PLAYING)?.let(Playing::read) }.getOrNull() ?: return@task
            if (sync === st && found.at > (elsewhere?.at ?: 0)) elsewhere = found
        }
    }

    /** Takes in what the relays hold, and gives this device's own to send when it was heard later. */
    private fun sharePlaying(st: SyncState, docs: Map<String, String>): String? {
        elsewhere = docs[PLAYING]?.let(Playing::read)
        val heard = st.heard
        if (private || heard <= sent || (elsewhere?.at ?: 0) >= heard) return null
        if (st.device.isEmpty()) st.device = newPlaylistId()
        val name = listOf(Global.getString(ctx.contentResolver, "device_name"), Build.MODEL).firstOrNull { it != null && isName(it) } ?: "your phone"
        val own = Playing.of(queue, qpos, position()) ?: return null
        sending = heard
        return own.copy(device = st.device, name = name, at = heard, going = playing).json()
    }

    /** Forgets the key and the relays; the library stays as it is. Sync stays on when the key file can't be removed,
     *  since it would come back at the next launch. */
    fun stopSync() {
        if ("sync-key" in busy) return
        val st = sync ?: return
        // off at once, so a sync still running can't write the key back after it is removed
        sync = null
        task("sync-key") {
            withContext(disk) { SyncState.forget(syncFile) }.exceptionOrNull()?.let {
                if (sync == null) sync = st
                syncStatus = syncStatus.copy(error = "Couldn't turn off sync: ${why(it)}")
                return@task
            }
            syncAsk = null
            syncStatus = SyncStatus()
            toast("Sync is off")
        }
    }

    /** Saves the relays typed one per line; `note` gets what went wrong, or null and the cleaned list when saved. */
    fun saveRelays(text: String, note: (String?, String?) -> Unit) {
        val st = sync ?: return
        val relays = relayLines(text)
        if (relays.isEmpty()) return note("Add at least one address that starts with wss://", null)
        val old = st.relays
        st.relays = relays
        val saved = st.encode()
        main.launch {
            withContext(disk) { SyncState.save(syncFile, saved) }.exceptionOrNull()?.let {
                if (st.relays === relays) st.relays = old
                return@launch note("Couldn't save the relays: ${why(it)}", null)
            }
            // what was kept: lines that weren't wss:// addresses, and any past 8, are gone
            note(null, relays.joinToString("\n"))
            if (sync === st) {
                syncStatus = syncStatus.copy(relays = relays.size)
                syncClock.at(SystemClock.elapsedRealtime())
            }
        }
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
                server.played(t)
                changed()
            }
        }
        listens.tick(t.takeIf { !private && player.isPlaying }, sessionHeard)
        // in a private session the queue is that session's, so what came before it stays unsent too
        sync?.let { if (private) sent = it.heard else if (player.isPlaying) it.heard = unixNow() }
        if (waitsForNet && player.playWhenReady && online()) {
            waitsForNet = false
            retries = 0
            if (current?.isRadio == true) player.seekToDefaultPosition()
            player.prepare()
        }
        lookElsewhere()
        lastPos = position()
        tube.tick(open)
        if (++saveClock % 15 == 0) saveNow()
        offline = !online()
        if (saveClock % 10 == 0) downloads.tick()
        syncTick()
        if (asked != plays && lastPos >= 1 && player.isPlaying && !player.hasNextMediaItem() && keepsPlaying()) findSimilar()
        // Home has no reload button: while the app is on screen it brings new picks itself
        if (open && "home" !in busy && (homeAgain || home.due() && nowSecs() - homeTried >= 300)) { homeAgain = false; refreshHome() }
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
        listens.begin()
        // the starter page gives way to real picks once there is a taste to go on, from songs or stations
        if (!home.seeded && "home" !in busy && taste(raw).interests.isNotEmpty()) refreshHome()
        warmUp(queue.drop(qpos + 1).take(3))
    }

    private inner class Listener : Player.Listener {
        override fun onMediaItemTransition(item: MediaItem?, reason: Int) {
            val before = current
            plays++
            finding = false
            waiting = false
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
                // fetched even when not skipping: lyrics line up after the parts without music
                if (t.isYouTube && t.ref !in offtopic) main.launch { offtopic[t.ref] = io { offtopic(t.ref) }.getOrDefault(emptyList()) }
            }
            radioNow = null
            lastPos = 0.0
            retries = 0
            fetchLyrics()
            current?.let { if (player.playWhenReady) started(it) else pendingStart = true }
        }

        override fun onTimelineChanged(timeline: Timeline, reason: Int) = syncQueue()

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) { if (playWhenReady) lead(video = false) }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            playing = isPlaying
            if (!isPlaying && !player.playWhenReady && !private) syncSoon()
            // begun again after a while: the other devices hear of it soon, not with the next song
            if (isPlaying && !private && sync?.let { unixNow() - it.heard > 60 } == true) syncSoon()
            if (isPlaying && pendingStart) current?.let(::started)
        }

        override fun onPlaybackStateChanged(state: Int) {
            buffering = state == Player.STATE_BUFFERING
            if (state == Player.STATE_ENDED && finding) waiting = true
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
            val t = current ?: return
            val now = SystemClock.elapsedRealtime()
            if (now - retriedAt > 60_000) retries = 0
            retriedAt = now
            val why = error.cause?.message ?: error.errorCodeName
            when (recover(t, online(), retries++)) {
                Recover.Wait -> {
                    // about to begin: a downloaded song further down can play now. One that stopped halfway goes on later
                    val at = if (position() < 1) nextOffline(queue, qpos, ::playsOffline) else null
                    if (at != null) { player.seekTo(at, 0); player.prepare() } else waitsForNet = true
                    toast(if (at != null) "Offline: playing what's downloaded" else "No internet connection")
                }
                Recover.Again -> {
                    if (t.isYouTube) YouTube.forget(t.ref)
                    // a station goes on from now, not from where it stopped: that part is gone
                    if (t.isRadio) player.seekToDefaultPosition()
                    player.prepare()
                }
                Recover.Move -> task("moved") {
                    val moved = io { stationMoved(t.title, t.ref) }.getOrNull()
                    if (current?.src != t.src) return@task
                    if (moved == null) {
                        val gone = io { streamAlive(t.ref) }.getOrNull() == false
                        return@task toast(if (gone) "This station is offline right now" else "Can't play this station: $why")
                    }
                    // fix it everywhere it's saved, so it keeps working
                    raw.allSaved().forEach { list -> list.replaceAll { if (it.src == t.src) it.copy(src = moved.src, art = it.art ?: moved.art) else it } }
                    changed()
                    val fixed = t.copy(src = moved.src)
                    registry[fixed.key] = fixed
                    player.replaceMediaItem(player.currentMediaItemIndex, mediaItem(fixed))
                    player.prepare()
                    player.play()
                    retries = 2 // one move per play
                }
                Recover.Tell -> toast(if (t.isServer) "Your music server can't play this right now" else "Can't play: $why")
            }
        }
    }
}
