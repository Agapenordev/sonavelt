// YouTube mode: finding videos and watching them, with a player of their own. Port of tube.rs. The music
// side keeps its songs, queue and history; starting one pauses the other.
package app.sonavelt

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.net.Uri
import android.os.SystemClock
import android.view.TextureView
import androidx.activity.compose.BackHandler
import androidx.annotation.OptIn
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.VectorConverter
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.withLink
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Tracks
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.VideoSize
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.hls.HlsMediaSource
import androidx.media3.exoplayer.source.MergingMediaSource
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import java.io.File
import kotlinx.coroutines.delay
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.rememberScrollState
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.RoundRect
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.round

/** YouTube sends a file asked for in one go hardly faster than it plays, and a part of it at full speed: this asks
 *  for one part after another. */
@OptIn(UnstableApi::class)
class Parts(private val http: DataSource) : DataSource by http {
    private var spec: DataSpec? = null
    private var at = 0L
    private var end = 0L
    private var partEnd = 0L

    override fun open(dataSpec: DataSpec): Long {
        val size = dataSpec.uri.getQueryParameter("clen")?.toLongOrNull()
        spec = dataSpec
        at = dataSpec.position
        end = when {
            dataSpec.length != C.LENGTH_UNSET.toLong() -> at + dataSpec.length
            size != null && size > at -> size
            else -> { partEnd = Long.MAX_VALUE; end = Long.MAX_VALUE; return http.open(dataSpec) }
        }
        next()
        return end - at
    }

    private fun next() {
        partEnd = minOf(at + PART, end)
        http.open(spec!!.buildUpon().setPosition(at).setLength(partEnd - at).build())
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (at >= end) return C.RESULT_END_OF_INPUT
        if (at >= partEnd) { http.close(); next() }
        return http.read(buffer, offset, length).also { if (it > 0) at += it }
    }

    private companion object { const val PART = 4_000_000L }
}

/** A list of videos to pick from. */
sealed interface Listing {
    data object Feed : Listing
    data class Topic(val name: String) : Listing
    data class Search(val words: String, val filter: Filter = Filter()) : Listing
    /** A channel's videos, in the order at this place among those they come in */
    data class Of(val channel: String, val order: Int) : Listing
    /** A channel's videos about some words */
    data class Within(val channel: String, val words: String) : Listing
}

/** What a list holds so far, or why it holds nothing, and how far down it you were. */
class Held(val clips: List<Clip> = emptyList(), val more: String? = null, val problem: String? = null, val channels: List<Channel> = emptyList(), val scroll: LazyListState = LazyListState(), val orders: List<Pair<String, String>> = emptyList())

/** What a channel's page shows: one of its parts, the order of its videos, or those about some words. */
data class Shown(val tab: ChannelTab, val order: Int = 0, val words: String = "")

/** Whether a video may be offered to you. */
fun wanted(lib: Library, c: Clip) = c.id !in lib.feedback.hiddenVideos && c.channelId !in lib.feedback.hiddenChannels && c.id !in lib.disliked

/** Whether a watched video says what you like: not a Short, which you're shown and don't choose, nor one you left at once.
 *  One without a length may be a Short: it doesn't count until that's known. */
private fun telling(c: Clip) = c.length > 0 && !c.isShort && !(c.stopped > 0 && c.stopped < 30 && c.stopped < c.length * 0.1)

/** The new videos of your channels for the start of the feed: the newest, those of channels you watch most sooner. */
fun newsFor(new: List<Clip>, close: Map<String, Double>, now: Long): List<Clip> {
    fun days(c: Clip) = maxOf(now - c.published, 0) / 86400.0
    return new.filter { !it.isShort && days(it) < 60 }.sortedBy { (days(it) + 1) / (0.2 + (close[it.channelId] ?: 0.0)) }.take(16)
}

/** How much of each channel you watch, up to 1; one you subscribed to starts higher. */
fun closeness(lib: Library): Map<String, Double> {
    val close = HashMap<String, Double>()
    fun add(id: String, much: Double) { if (id.isNotEmpty()) close[id] = minOf((close[id] ?: 0.0) + much, 1.0) }
    (lib.watched.filter(::telling).take(300) + lib.liked).forEach { add(it.channelId, 0.15) }
    lib.channels.forEach { add(it.id, 0.4) }
    return close
}

/** The videos to look around for the feed, those in `from` left out: the one you watched last, others from lately and from
 *  long ago, one you liked or kept for later and new ones of your channels, a different few each time. */
fun seeds(lib: Library, new: List<Clip>, from: Set<String>): List<String> {
    val watched = lib.watched.filter(::telling)
    val last = watched.firstOrNull()?.id
    val lists = listOf(watched.take(15), watched.drop(15), (lib.liked + lib.watchLater).filter { !it.isShort }.take(100), new)
        .map { l -> l.map { it.id }.filter { it !in from && it !in lib.disliked }.shuffled().sortedBy { it != last }.toMutableList() }
    val out = LinkedHashSet<String>()
    while (out.size < 5 && lists.any { it.isNotEmpty() }) for (i in listOf(0, 0, 1, 2, 3)) if (out.size < 5) lists[i].removeFirstOrNull()?.let(out::add)
    return out.toList()
}

/** Where to go on with a video, in seconds: from the start when you had hardly begun or were nearly through. */
fun resumeAt(c: Clip) = if (c.stopped < 10 || c.stopped > c.length * 0.97 || c.stopped > c.length - 15) 0.0 else c.stopped

/** The chapter a moment is in. */
fun chapterAt(all: List<Chapter>, at: Double) = all.lastOrNull { it.start <= at }

@OptIn(UnstableApi::class)
class Tube(private val app: AppState) {
    // ---------- finding ----------

    var query by mutableStateOf("")
    /** What the search is narrowed to. */
    var filter by mutableStateOf(Filter()); private set
    /** The topic picked on the home page; null for the feed. */
    var topic by mutableStateOf<String?>(null)
    val lists = mutableStateMapOf<Listing, Held>()
    private val asked = mutableStateMapOf<Listing, Unit>()
    fun asking(list: Listing) = list in asked
    /** When the feed was made, in milliseconds of uptime; 0 to make it anew when it's next opened. */
    private var fedAt = 0L

    fun search(q: String) {
        val text = q.trim()
        query = text
        if (text.isEmpty()) return
        playlistId(text)?.let { query = ""; return app.go(View.LinkedList(it)) }
        videoId(text)?.let { query = ""; return open(Clip(it)) }
        app.searchedVideos(text)
        filter = Filter()
        find(Listing.Search(text))
    }

    fun narrow(f: Filter) {
        filter = f
        Listing.Search(query.trim(), f).let { if (it !in lists) find(it) }
    }

    /** Channel pages by id, or why there is none, and what each shows. */
    val pages = mutableStateMapOf<String, Result<ChannelPage>>()
    val showing = mutableStateMapOf<String, Shown>()
    /** Their playlists and posts, as far as they were read, and all they say about themselves. */
    val parts = mutableStateMapOf<Pair<String, ChannelTab>, Result<ChannelShelf>>()
    val abouts = mutableStateMapOf<String, About>()
    /** How far down each page you were. */
    val scrolls = HashMap<String, LazyListState>()
    /** Videos the feed already went on from. */
    private val from = HashSet<String>()

    /** Ask for a list, or for more of it. What's there stays until the answer comes. */
    fun find(list: Listing, further: Boolean = false) {
        val held = lists[list]
        val next = held?.more
        if (further && next == null || list in asked) return
        asked[list] = Unit
        if (held?.problem != null) lists.remove(list)
        val of = (list as? Listing.Of)?.let { l -> pages[l.channel]?.getOrNull()?.channel ?: Channel(l.channel) }
        val order = (list as? Listing.Of)?.takeIf { it.order > 0 }?.let { lists[Listing.Of(it.channel, 0)]?.orders?.getOrNull(it.order)?.second }
        app.main.launch {
            var seeds = emptyList<String>()
            var own = emptyList<Clip>()
            var close = emptyMap<String, Double>()
            if (list == Listing.Feed) {
                val news = news()
                val lib = app.lib
                val there = if (further) held!!.clips else emptyList()
                if (!further) {
                    from.clear()
                    // before your channels were asked for their videos, it's only good for now
                    fedAt = if (news.complete(lib.channels)) SystemClock.elapsedRealtime() else 0
                }
                // when all of yours were used, on from some of its own
                seeds = seeds(lib, fresh, from).ifEmpty { there.map { it.id }.filter { it !in from }.filterIndexed { i, _ -> i % 4 == 0 }.take(5) }
                val known = (there + lib.watched).mapTo(HashSet()) { it.id }
                close = closeness(lib)
                own = newsFor(fresh.filter { it.id !in known && wanted(lib, it) }, close, unixNow())
                from += seeds
            }
            val r = app.io {
                when (list) {
                    Listing.Feed -> Videos.feed(seeds, own, close)
                    is Listing.Of -> (if (further) next else order)?.let { Videos.channelMore(it, of!!) } ?: Videos.videosOf(list.channel)
                    is Listing.Within -> if (further) Videos.searchMore(next!!) else Videos.searchIn(list.channel, list.words)
                    else -> if (further) Videos.searchMore(next!!, (list as? Listing.Search)?.filter ?: Filter()) else if (list is Listing.Topic) Videos.topic(list.name) else (list as Listing.Search).let { Videos.search(it.words, it.filter) }
                }
            }
            asked.remove(list)
            val had = lists[list]
            val f = r.getOrNull()
            val narrowed = (list as? Listing.Search)?.filter ?: Filter()
            val clips = f?.clips.orEmpty().filter { c -> list !is Listing.Feed && list !is Listing.Topic || wanted(app.lib, c) }
                .filter { c -> list != Listing.Feed && !narrowed.unwatched || app.lib.watched.none { it.id == c.id } }
            lists[list] = when {
                // when it fails or brings nothing new, what's there stays, and the end of the list isn't asked for again
                further && had != null -> (had.clips + clips).distinctBy { it.id }.let { all -> Held(all, f?.more?.takeIf { all.size > had.clips.size }, channels = had.channels, scroll = had.scroll, orders = had.orders) }
                f == null -> if (had?.clips.isNullOrEmpty()) Held(problem = r.exceptionOrNull()?.message ?: "Couldn't reach YouTube") else had
                else -> Held(clips, f.more, null, f.channels, orders = f.orders)
            }
        }
    }

    /** What you hid goes from the picks on screen too. */
    fun leaveOutHidden() {
        for ((list, h) in lists.toMap()) if (list is Listing.Feed || list is Listing.Topic) lists[list] = Held(h.clips.filter { wanted(app.lib, it) }, h.more, h.problem, h.channels, h.scroll)
    }

    /** Home was opened: its first feed, or another when what it's made from changed a lot or it's from a while ago. */
    fun freshFeed() { if (lists[Listing.Feed]?.clips.isNullOrEmpty() || fedAt == 0L || SystemClock.elapsedRealtime() - fedAt > 1_800_000) find(Listing.Feed) }

    /** Back to the top of the feed, and a new one. */
    fun refresh() {
        lists[Listing.Feed]?.scroll?.requestScrollToItem(0)
        find(Listing.Feed)
    }

    // ---------- playlists ----------

    /** Playlists opened by their link: name and videos, or why not. */
    val linked = mutableStateMapOf<String, Result<Pair<String, List<Clip>>>>()

    fun openLinked(id: String) {
        linked.remove(id)
        app.task("linked-$id") { linked[id] = app.io { Videos.playlist(id) } }
    }

    /** Videos whose names were asked for; those still without one are gone. */
    val namesAsked = mutableStateMapOf<String, Unit>()
    private var namesAt = 0L

    /** Ask what videos are called that came as ids alone, and how long those in the history are, a few at a time: those on
     *  this page first. */
    private fun namesTick() {
        val now = SystemClock.elapsedRealtime()
        if (now < namesAt || "video-names" in app.busy) return
        namesAt = now + 2_000
        val lib = app.lib
        val here = (app.view as? View.VideoList)?.let { v -> lib.videoLists.firstOrNull { it.id == v.id } }
        val ids = (listOfNotNull(here?.clips, lib.watchLater, lib.liked) + lib.videoLists.map { it.clips }).asSequence().flatten()
            .filter { it.title.isEmpty() }.plus(lib.watched.asSequence().filter { it.length <= 0 }).filter { it.id !in namesAsked }.map { it.id }.distinct().take(50).toList()
        if (ids.isEmpty()) return
        app.task("video-names") {
            val found = app.io { Videos.named(ids) }.getOrNull()?.associateBy { it.id } ?: run { namesAt = SystemClock.elapsedRealtime() + 60_000; return@task }
            for (id in ids) namesAsked[id] = Unit
            if (found.isNotEmpty()) app.nameClips(found)
            // the feed is made from what's known of them
            if (ids.any { id -> lib.watched.any { it.id == id } }) fedAt = 0
        }
    }

    // ---------- your channels ----------

    private val newsFile = File(app.ctx.cacheDir, "new-videos.json")
    private var news by mutableStateOf<News?>(null)
    /** Bumped when what's known of the new videos changes. */
    private var newsRev by mutableIntStateOf(0)
    /** Your channels' newest videos, as the Subscriptions page shows them. */
    var fresh by mutableStateOf(emptyList<Clip>()); private set
    /** When to ask your channels again, in milliseconds of uptime. */
    private var askAt = 0L
    /** Channels whose name and picture were asked for. */
    private val named = HashSet<String>()

    fun unseen(id: String): Boolean { newsRev; return news?.unseen(id) == true }
    /** Some of your channels weren't asked yet, or are being asked. */
    val newsWaiting: Boolean get() { newsRev; return "news" in app.busy || news?.complete(app.lib.channels) != true }

    /** What's known of the new videos, read once. */
    private suspend fun news(): News = news ?: app.io { News.load(newsFile) }.getOrThrow().let { read -> news ?: read.also { news = it; shownNews() } }

    private fun shownNews() { fresh = news?.list(app.lib.channels).orEmpty(); newsRev++ }

    fun channelsChanged() { askAt = 0; fedAt = 0; shownNews() }

    /** Ask your channels for new videos when it's time, and for the names and pictures an imported list came without. */
    private fun newsTick() {
        val now = SystemClock.elapsedRealtime()
        if (now < askAt || "news" in app.busy) return
        askAt = now + 300_000
        app.task("news") {
            val news = news()
            val due = news.due(app.lib.channels, unixNow())
            if (due.isEmpty()) return@task
            news.add(app.io { askNews(news, due) }.getOrDefault(emptyList()), unixNow())
            val text = news.json()
            app.io { newsFile.writeText(text) }
            shownNews()
            // the feed on screen was made without them
            if (fedAt == 0L && app.view == View.Videos && lists[Listing.Feed]?.scroll?.firstVisibleItemIndex == 0) freshFeed()
        }
        val bare = app.lib.channels.filter { it.avatar == null && named.add(it.id) }
        if (bare.isNotEmpty()) app.task("channel-names") { named(app.io { channelDetails(bare) }.getOrDefault(emptyList())) }
    }

    /** Your channels' names and pictures as they are now. */
    private fun named(found: List<Channel>) {
        val own = app.lib.channels
        var changed = false
        for (c in found) {
            val i = own.indexOfFirst { it.id == c.id && (it.name != c.name || it.avatar != c.avatar) }
            if (i >= 0) { own[i] = c; changed = true }
        }
        if (changed) { app.changed(); shownNews() }
    }

    /** A channel's page was opened. */
    fun channel(id: String) {
        if (news?.saw(id, unixNow()) == true) newsRev++
        if (pages[id]?.isSuccess == true || "channel-$id" in app.busy) return
        pages.remove(id)
        app.task("channel-$id") {
            val page = app.io { Videos.channel(id) }
            pages[id] = page
            page.onSuccess {
                named(listOf(it.channel))
                // some have nothing on their Home
                show(id, Shown(if (it.shelves.isEmpty()) ChannelTab.Videos else ChannelTab.Home))
            }
        }
    }

    /** Show a part of a channel's page, and ask for it the first time. */
    fun show(id: String, what: Shown) {
        showing[id] = what
        if (what.words.isEmpty() && what.tab == ChannelTab.Home) return
        if (what.words.isEmpty() && what.tab != ChannelTab.Videos) { if (parts[id to what.tab]?.isSuccess != true) more(id, what.tab); return }
        val list = if (what.words.isEmpty()) Listing.Of(id, what.order) else Listing.Within(id, what.words)
        if (lists[list]?.clips.isNullOrEmpty()) find(list)
    }

    /** A channel's playlists or posts, or the ones after those already there. */
    fun more(id: String, tab: ChannelTab) {
        val page = pages[id]?.getOrNull() ?: return
        val key = id to tab
        val had = parts[key]?.getOrNull()
        val of = (if (had == null) page.tabs.firstOrNull { it.first == tab }?.second else had.more) ?: return
        if ("part-$key" in app.busy) return
        parts.keys.filter { it == key && had == null }.forEach(parts::remove)
        app.task("part-$key") {
            val got = app.io { Videos.partOf(page.channel, of, had != null) }
            if (had == null) { parts[key] = got; return@task }
            val s = got.getOrNull()
            val sets = (had.sets + s?.sets.orEmpty()).distinctBy { it.id }
            val posts = (had.posts + s?.posts.orEmpty()).distinctBy { it.id }
            // nothing new came: that was the end
            parts[key] = Result.success(ChannelShelf(sets = sets, posts = posts, more = s?.more?.takeIf { sets.size + posts.size > had.sets.size + had.posts.size }))
        }
    }

    /** Open all a channel says about itself. */
    fun about(id: String) {
        app.aboutChannel = id
        val more = pages[id]?.getOrNull()?.more ?: return
        if (id !in abouts && "about" !in app.busy) app.task("about") { app.io { Videos.about(more) }.onSuccess { abouts[id] = it } }
    }

    /** Each second. */
    fun tick(open: Boolean) {
        if (playing && ++sinceKept >= 15) keepPlace()
        if (open && app.onVideos) { newsTick(); namesTick() }
    }

    // ---------- watching ----------

    /** The open video. */
    var clip by mutableStateOf<Clip?>(null); private set
    var page by mutableStateOf<VideoPage?>(null); private set
    /** The video was started last: the player bar and the notification show it, not the music. */
    var lead by mutableStateOf(false)
    /** How far the video went down into the mini player: 0 on its page, 1 all the way. */
    val sunk = Animatable(1f).apply { updateBounds(0f, 1f) }
    /** How fast a finger let go of it, in all the way a second. */
    var flung = 0f
    /** It comes up from below, as it wasn't in the mini player before. */
    var rises by mutableStateOf(true)
    /** Where the mini player floats: which corner, whether it was made big, and where the tabs start below it. */
    var corner by mutableStateOf(Corner(right = true, bottom = true))
    var big by mutableStateOf(false)
    var floor by mutableFloatStateOf(0f)
    var full by mutableStateOf(false)
    var playing by mutableStateOf(false); private set
    var loading by mutableStateOf(false); private set
    var ended by mutableStateOf(false); private set
    var error by mutableStateOf<String?>(null); private set
    /** The first frame is on screen; until then the still is. */
    var shown by mutableStateOf(false); private set
    /** Width over height, once known. */
    var aspect by mutableFloatStateOf(16 / 9f); private set
    var speed by mutableFloatStateOf(1f); private set

    var player: ExoPlayer? = null; private set
    private var lookup: Job? = null
    private var lookupGeneration = 0L
    private var videoGeneration = 0L
    private var found by mutableStateOf<YouTube.Addresses?>(null)
    private var selectedAudioId by mutableStateOf<String?>(null)
    private var deferredAudio = false
    val audioTracks get() = if (live) emptyList() else found?.audioTracks.orEmpty()
    val audioTrack get() = selectedVideoAudio(audioTracks, selectedAudioId, found?.sound)
    /** The picture that's loaded, of those there are. */
    var picture by mutableStateOf<Picture?>(null); private set
    val qualities get() = if (live) liveHeights else found?.pictures.orEmpty().map { it.height }.distinct()
    /** A broadcast that's on now: no end, nowhere to go but now. */
    val live get() = found?.live != null
    private var liveHeights by mutableStateOf(emptyList<Int>())
    private var liveHeight by mutableIntStateOf(0)
    /** How tall the picture is that's loaded. */
    val height get() = if (live) liveHeight else picture?.height ?: 0
    val captions get() = found?.captions.orEmpty()
    /** The subtitles that are on, and their words once loaded. */
    var caption by mutableStateOf<Caption?>(null); private set
    var cues by mutableStateOf(emptyList<Cue>()); private set
    var talk by mutableStateOf(Talk()); private set
    /** Seconds since where the video is was kept. */
    private var sinceKept = 0
    /** How often in a row an address was refused and looked up again. */
    private var again = 0

    /** The playlist that's playing through. */
    var line by mutableStateOf<Line?>(null)

    /** Play a page's videos one after another, from `first` or the beginning. */
    fun playThrough(view: View, first: Clip?, mix: Boolean = false) {
        val (name, all) = app.kept(view) ?: return
        val clips = all.filter { it.title.isNotEmpty() || it.id !in namesAsked }.let { if (mix) it.shuffled() else it }
        val c = first ?: clips.firstOrNull() ?: return
        line = Line(name, view, clips)
        open(c)
    }

    /** The video `by` places on in the playlist. */
    fun along(by: Int) = clip?.let { line?.near(it.id, by) }

    /** On with another video of the playlist, on its page or behind another one. */
    fun goOn(c: Clip) { app.watching(c); play(c) }

    /** Back to the start of the video, or to the one before it. */
    fun last() { along(-1)?.takeIf { position() < 4 }?.let(::goOn) ?: seek(0.0) }

    /** To a video's page. Going back leads to the video before it, and in the end to where you found the first. */
    fun open(c: Clip) { if ((app.view as? View.Watch)?.clip?.id != c.id) app.go(View.Watch(c)) }

    /** Back to the open video's page. */
    fun show() {
        val c = clip ?: return
        app.side(videos = true)
        if ((app.view as? View.Watch)?.clip?.id != c.id) app.go(View.Watch(c))
    }

    /** Start a video, unless it's the one that's open. */
    fun play(c: Clip) {
        if (clip?.id == c.id) return
        rises = clip == null || !lead
        keepPlace()
        val generation = ++videoGeneration
        selectedAudioId = null; deferredAudio = false
        if (line?.clips?.none { it.id == c.id } == true) line = null
        val p = player ?: build().also { player = it }
        // the old one is told off before the new one is in its place, or it would leave its place there
        p.stop()
        p.clearMediaItems()
        clip = c; page = null; dislikes = ""
        shown = false; ended = false; again = 0
        aspect = 16 / 9f
        talk = Talk()
        p.playWhenReady = true
        app.lead(video = true)
        load((app.lib.watched.firstOrNull { it.id == c.id }?.let(::resumeAt) ?: 0.0).times(1000).toLong())
        if (app.lib.settings.dislikes) app.main.launch { app.io { Videos.dislikes(c.id) }.getOrNull()?.let { if (generation == videoGeneration && clip?.id == c.id) dislikes = it } }
        app.task("video-page") {
            val r = app.io { Videos.page(c.id) }.getOrNull()
            if (generation != videoGeneration || clip?.id != c.id) return@task
            page = r
            // opened from a link: what it is comes with its page
            if (r != null && c.title.isEmpty()) { clip = c.copy(title = r.title, channel = r.channel, channelId = r.channelId, avatar = r.avatar); if (found != null) player?.replaceMediaItem(0, item()) }
            if (r != null) app.watchedVideo(clip!!.let { if (it.views.isEmpty()) it.copy(views = brief(r.views)) else it })
        }
    }

    /** How many disliked the open video, as far as known. */
    var dislikes by mutableStateOf(""); private set

    /** What the video sounds like, for the equalizer's picture of it. */
    val scope = Scope()

    private fun build() = ExoPlayer.Builder(app.ctx, renderers(app.ctx, scope))
        .setLoadControl(DefaultLoadControl.Builder().setBufferDurationsMs(50_000, 50_000, 500, 1_500).build())
        .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(), true)
        .setHandleAudioBecomingNoisy(true)
        .setWakeMode(C.WAKE_MODE_NETWORK)
        .build().also { it.addListener(Listener()); it.setPlaybackSpeed(speed) }

    /** Keep where the open video is, to go on from there next time. True when that's another place than before. */
    fun keepPlace(): Boolean {
        sinceKept = 0
        val p = player?.takeIf { !live } ?: return false
        // nothing loaded yet: it isn't anywhere
        if (p.mediaItemCount == 0 || p.duration <= 0) return false
        return app.stoppedAt(clip?.id ?: return false, if (ended) duration() else position(), duration())
    }

    fun comments(part: Part) {
        val (t, first) = talk to (page?.comments ?: return)
        val id = clip?.id ?: return
        val token = t.ask(part, first) ?: return
        app.main.launch { t.answer(part, app.io { Videos.comments(token, id) }) }
    }

    /** Subtitles in this language, or none; remembered for the next videos. */
    fun subtitles(c: Caption?) {
        app.lib.videoSubtitles = c?.key.orEmpty()
        app.changed()
        loadCaption(c)
    }

    private fun loadCaption(c: Caption?) {
        if (c == caption && cues.isNotEmpty()) return
        caption = c; cues = emptyList()
        if (c != null) app.main.launch {
            app.io { loadSubtitles(c) }.onSuccess { if (caption == c) cues = it }.onFailure { if (caption == c) { caption = null; app.toast("Couldn't load the subtitles") } }
        }
    }

    /** Another language on this video, at the same place and picture quality. */
    fun audioTrack(id: String, videoId: String) {
        val p = player ?: return
        val next = requestedVideoAudio(audioTracks, audioTrack?.id, id, clip?.id, videoId) ?: return
        selectedAudioId = next.id
        error = null; again = 0
        // At the end, preparing at the old position could advance the playlist. Wait for a seek or replay.
        if (ended) { deferredAudio = true; return }
        prepare(p.currentPosition, picture)
    }

    /** The picture quality for this video and the next ones; 0 leaves it to Sonavelt. */
    fun quality(height: Int) {
        app.lib.videoQuality = height
        app.changed()
        if (live) player?.let(::limit)
        else if (!(ended && deferredAudio) && found?.pictures?.let { pictureFor(it, height) } != picture) player?.let { prepare(it.currentPosition) }
    }

    private fun load(at: Long, wait: Long = 0) {
        val id = clip?.id ?: return
        val generation = ++lookupGeneration
        lookup?.cancel()
        error = null; found = null
        picture = null; caption = null; cues = emptyList()
        loading = true
        lookup = app.main.launch {
            delay(wait)
            val result = app.io { YouTube.video(id) }
            if (generation != lookupGeneration || clip?.id != id) return@launch
            result.onSuccess {
                found = it
                selectedAudioId = retainedVideoAudioId(it.audioTracks, selectedAudioId)
                prepare(at)
                if (generation == lookupGeneration) loadCaption(pickCaption(it.captions, app.lib.videoSubtitles))
            }.onFailure { loading = false; error = whyNot(it) }
        }
    }

    private fun item() = clip!!.let { c ->
        MediaItem.Builder().setMediaId("yt:${c.id}").setUri(found?.live ?: picture!!.url).setMediaMetadata(
            MediaMetadata.Builder().setTitle(c.title).setArtist(c.channel).setArtworkUri(Uri.parse(coverUrls(c.id).first())).setIsPlayable(true).setMediaType(MediaMetadata.MEDIA_TYPE_VIDEO).build(),
        ).build()
    }

    /** The picture and the sound come as two files, played as one. */
    private fun prepare(at: Long, samePicture: Picture? = null) {
        val f = found ?: return
        deferredAudio = false
        player?.setPlaybackSpeed(if (live) 1f else speed)
        player?.let(::limit)
        if (f.live != null) {
            liveHeights = emptyList(); liveHeight = 0
            player?.run {
                setMediaSource(HlsMediaSource.Factory(DefaultHttpDataSource.Factory().setUserAgent(VISION_UA)).createMediaSource(item()), true)
                prepare()
            }
            return
        }
        val shows = samePicture?.takeIf { it in f.pictures } ?: pictureFor(f.pictures, app.lib.videoQuality) ?: return
        val sound = audioTrack?.url ?: f.sound
        picture = shows
        fun source(url: String, item: MediaItem): ProgressiveMediaSource {
            val http = DefaultHttpDataSource.Factory().setUserAgent(null).setDefaultRequestProperties(mapOf("User-Agent" to BROWSER_UA) + YouTube.headersFor(url))
            return ProgressiveMediaSource.Factory { Parts(http.createDataSource()) }.createMediaSource(item)
        }
        player?.run {
            setMediaSource(MergingMediaSource(source(shows.url, item()), source(sound, MediaItem.fromUri(sound))), at)
            prepare()
        }
    }

    /** The parts of a broadcast come in every quality: which it may take. */
    private fun limit(p: ExoPlayer) {
        val most = if (!live) Int.MAX_VALUE else app.lib.videoQuality.takeIf { it > 0 } ?: 720
        p.trackSelectionParameters = p.trackSelectionParameters.buildUpon().setMaxVideoSize(Int.MAX_VALUE, most).build()
    }

    /** Seconds a broadcast is ahead of what's on screen, after a pause; 0 while you're with it. */
    fun behind(): Double {
        val p = player?.takeIf { live && !it.currentTimeline.isEmpty } ?: return 0.0
        val now = p.currentTimeline.getWindow(p.currentMediaItemIndex, Timeline.Window()).defaultPositionMs
        return ((now - p.currentPosition) / 1000.0).takeIf { it > 15 } ?: 0.0
    }

    /** To what's happening now. */
    fun goLive() { player?.run { seekToDefaultPosition(); play() } }

    fun toggle() {
        val p = player ?: return
        if (p.playWhenReady && error == null && !ended) return p.pause()
        if (error != null) load(p.currentPosition)
        if (ended) {
            if (deferredAudio) prepare(0) else p.seekTo(0)
        }
        p.play()
    }

    fun pause() { player?.pause() }
    fun position() = (player?.currentPosition ?: 0) / 1000.0
    fun duration() = player?.duration?.takeIf { it > 0 }?.div(1000.0) ?: clip?.length ?: 0.0
    fun seek(secs: Double) {
        if (live) return
        val p = player ?: return
        val end = maxOf(duration(), 0.0)
        val at = (secs.coerceIn(0.0, end) * 1000).toLong()
        if (ended && deferredAudio && at < (end * 1000).toLong()) prepare(at) else p.seekTo(at)
    }
    fun speed(v: Float) { speed = v; player?.setPlaybackSpeed(v) }

    /** Off screen only the sound is loaded. */
    fun picture(on: Boolean) {
        val p = player ?: return
        if (on == C.TRACK_TYPE_VIDEO in p.trackSelectionParameters.disabledTrackTypes) p.trackSelectionParameters = p.trackSelectionParameters.buildUpon().setTrackTypeDisabled(C.TRACK_TYPE_VIDEO, !on).build()
    }

    fun close() {
        if (keepPlace()) app.syncSoon()
        lookup?.cancel()
        lookupGeneration++; videoGeneration++
        selectedAudioId = null; deferredAudio = false
        full = false
        clip = null; page = null; error = null; found = null
        line = null
        loading = false
        app.lead(video = false)
        player?.release()
        player = null
        playing = false
        app.leaveVideo()
    }

    private inner class Listener : Player.Listener {
        override fun onPositionDiscontinuity(oldPosition: Player.PositionInfo, newPosition: Player.PositionInfo, reason: Int) {
            // The notification and headset can seek the raw player rather than Tube.seek.
            if (deferredAudio && reason == Player.DISCONTINUITY_REASON_SEEK && newPosition.mediaItem?.mediaId == "yt:${clip?.id}" &&
                newPosition.positionMs < (duration() * 1000).toLong()) prepare(newPosition.positionMs)
        }
        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) { if (playWhenReady) app.lead(video = true) else if (keepPlace()) app.syncSoon() }
        override fun onIsPlayingChanged(isPlaying: Boolean) { playing = isPlaying; if (isPlaying) again = 0 }
        override fun onPlaybackStateChanged(state: Int) {
            ended = state == Player.STATE_ENDED
            if (ended && keepPlace()) app.syncSoon()
            if (state != Player.STATE_IDLE) loading = state == Player.STATE_BUFFERING
            if (ended) along(1)?.let { app.stayAwake(); goOn(it) }
        }
        override fun onVideoSizeChanged(size: VideoSize) { if (size.height > 0) { aspect = size.width * size.pixelWidthHeightRatio / size.height; liveHeight = size.height } }
        override fun onTracksChanged(tracks: Tracks) {
            if (live) liveHeights = tracks.groups.filter { it.type == C.TRACK_TYPE_VIDEO }.flatMap { g -> (0 until g.length).filter(g::isTrackSupported).map { g.getTrackFormat(it).height } }
                .filter { it in 1..QUALITY_MOST }.distinct().sortedDescending()
        }
        override fun onRenderedFirstFrame() { shown = true }

        override fun onPlayerError(e: PlaybackException) {
            val at = player?.currentPosition ?: 0
            val rest = found?.pictures.orEmpty() - setOfNotNull(picture)
            when {
                // paused for longer than the broadcast is kept
                e.errorCode == PlaybackException.ERROR_CODE_BEHIND_LIVE_WINDOW -> player?.run { seekToDefaultPosition(); prepare() }
                // an address refused, which YouTube does at times for a moment, or run out after some hours
                e.errorCode in 2000..2999 && again < 2 -> {
                    if ((e.cause as? HttpDataSource.InvalidResponseCodeException)?.responseCode == 403) YouTube.refusedQuickWay()
                    load(at, wait = 1_000L * again++)
                }
                // a format this phone can't show: the next best
                e.errorCode !in 2000..2999 && rest.isNotEmpty() -> {
                    val f = found!!
                    found = YouTube.Addresses(rest, f.sound, f.captions, audioTracks = f.audioTracks)
                    prepare(at)
                }
                else -> { loading = false; error = "Couldn't load the video" }
            }
        }
    }
}

internal fun selectedVideoAudio(tracks: List<VideoAudioTrack>, id: String?, defaultUrl: String?): VideoAudioTrack? =
    tracks.firstOrNull { it.id == id } ?: tracks.firstOrNull { it.url == defaultUrl }

internal fun retainedVideoAudioId(tracks: List<VideoAudioTrack>, id: String?): String? =
    id?.takeIf { it.isNotBlank() && tracks.any { track -> track.id == it } }

internal fun requestedVideoAudio(tracks: List<VideoAudioTrack>, currentId: String?, id: String, videoId: String?, requestedVideoId: String): VideoAudioTrack? =
    if (videoId == requestedVideoId && currentId != id) tracks.firstOrNull { it.id == id } else null

// ---------- a video's page ----------

/** The page that shows when the video on top goes, past the videos before it. */
internal fun pageUnder(stack: List<View>): View = stack.lastOrNull { it !is View.Watch } ?: stack.first()

/** Whether a video let go of after `pull` dp, at `speed` dp a second, goes: pulled far enough and not on its way back, or flicked. */
internal fun pulledAway(pull: Float, speed: Float) = pull > 120 && speed > -200 || pull > 16 && speed > 800

/** A corner of the screen, for the mini player. */
data class Corner(val right: Boolean, val bottom: Boolean)

/** The corner a mini player let go of is heading for, in a screen this `size`. */
internal fun cornerFor(center: Offset, speed: Offset, size: Size) =
    (center + speed * 0.15f).let { Corner(right = it.x > size.width / 2, bottom = it.y > size.height / 2) }

/** A video's page, `size` big with a picture `high`, on its way from `top` into the mini player at `slot`. */
internal class Way(private val size: Size, private val high: Float, private val top: Float, private val slot: Rect) {
    val reach = (slot.top - top).coerceAtLeast(1f)

    /** It keeps most of its size until it's near. */
    fun scale(sunk: Float) = 1 + (slot.width / size.width - 1) * sunk * sunk
    fun left(sunk: Float) = slot.left * sunk * sunk
    fun top(sunk: Float) = top + (slot.top - top) * sunk

    /** How much of the page is there, before it's scaled: in the end only the picture. */
    fun height(sunk: Float) = high + (size.height - high) * (1 - sunk) * (1 - sunk)
}

/** The top of something, this high, with round corners. */
private data class Cut(val height: Float, val radius: Float) : Shape {
    override fun createOutline(size: Size, layoutDirection: LayoutDirection, density: Density) = Outline.Rounded(RoundRect(0f, 0f, size.width, height, CornerRadius(radius)))
}

/** The open video, over the pages: on its own page, in the mini player, or on its way between them. It's one player all along,
 *  so the picture goes on. */
@Composable
fun VideoLayer(app: AppState) {
    val tube = app.tube
    val sunk = tube.sunk
    val watching = app.view is View.Watch
    LaunchedEffect(watching) {
        val speed = tube.flung.also { tube.flung = 0f }
        try {
            sunk.animateTo(if (watching) 0f else 1f, spring(stiffness = 500f, visibilityThreshold = 0.001f), speed)
        } finally {
            // it goes back down, also when it was carried to the top
            if (watching) { tube.rises = false; tube.corner = tube.corner.copy(bottom = true) }
        }
    }
    val open by remember { derivedStateOf { sunk.value < 1f } }
    val clip = tube.clip ?: return
    if (!watching && !open && !(tube.lead && app.page != View.NowPlaying)) return
    val conf = LocalConfiguration.current
    val phone = conf.smallestScreenWidthDp < 600
    // a phone on its side has no room for more than the video
    val full = watching && (tube.full || phone && conf.screenWidthDp > conf.screenHeightDp)
    val activity = LocalContext.current as? Activity
    fun leaveFull() {
        tube.full = false
        activity?.requestedOrientation = if (phone) ActivityInfo.SCREEN_ORIENTATION_PORTRAIT else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
    if (watching) Watching(app, full, activity, ::leaveFull)
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val edge = if (full) 0 else WindowInsets.statusBars.getTop(density)
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val wide = constraints.maxWidth
        val tall = constraints.maxHeight - edge
        val high = if (full) tall else (wide / tube.aspect.coerceIn(1f, 16 / 9f)).toInt().coerceAtMost(tall)
        val mini by animateDpAsState(if (tube.big) (maxWidth - 16.dp).coerceAtMost(480.dp) else (maxWidth * 0.47f).coerceAtMost(260.dp), spring(stiffness = 500f), label = "mini")
        // how far a finger has it from its corner
        val off = remember { Animatable(Offset.Zero, Offset.VectorConverter) }
        fun home(c: Corner) = with(density) {
            val w = mini.toPx()
            val floor = tube.floor.takeIf { it > 0 } ?: constraints.maxHeight.toFloat()
            Offset(if (c.right) wide - w - 8.dp.toPx() else 8.dp.toPx(), if (c.bottom) floor - w * high / wide - 8.dp.toPx() else edge + 64.dp.toPx())
        }
        val slot by remember(wide, tall, high, edge) { derivedStateOf { Rect(home(tube.corner) + off.value, with(density) { mini.toPx() }.let { Size(it, it * high / wide) }) } }
        val way by remember(wide, tall, high, edge) { derivedStateOf {
            val size = Size(wide.toFloat(), tall.toFloat())
            // the whole page comes up from below, or it's the mini player that grows
            if (tube.rises) Way(size, size.height, edge.toFloat(), Rect(Offset(0f, edge + size.height), size)) else Way(size, high.toFloat(), edge.toFloat(), slot)
        } }
        // the page behind is dark until the video is out of its way, and nothing on it is touched through the video
        if (watching) Box(Modifier.fillMaxSize().pointerInput(Unit) {})
        if (open) Canvas(Modifier.fillMaxSize()) { drawRect(INK, alpha = (1 - sunk.value).let { it * it }.coerceIn(0f, 1f)) }
        val pulls = Modifier.draggable(
            rememberDraggableState { dy -> scope.launch { sunk.snapTo(sunk.value + dy * way.scale(sunk.value) / way.reach) } }, Orientation.Vertical, enabled = watching && !full,
            onDragStopped = {
                val speed = it * way.scale(sunk.value)
                if (pulledAway(sunk.value * way.reach / density.density, speed / density.density)) { tube.flung = speed / way.reach; app.down() }
                else scope.launch { sunk.animateTo(0f, spring(stiffness = 500f), speed / way.reach) }
            },
        )
        Column(
            Modifier.graphicsLayer {
                val s = sunk.value
                transformOrigin = TransformOrigin(0f, 0f)
                scaleX = way.scale(s); scaleY = scaleX
                translationX = way.left(s); translationY = way.top(s)
                this.clip = s > 0
                shape = Cut(way.height(s), 12.dp.toPx() * (4 * s).coerceAtMost(1f) / scaleX)
            }.size(with(density) { wide.toDp() }, with(density) { tall.toDp() }).background(INK),
        ) {
            Player(app, full, pulls.fillMaxWidth().height(with(density) { high.toDp() })) { if (full) leaveFull() else tube.full = true }
            if (open && !full) Column(Modifier.weight(1f).graphicsLayer { alpha = (1 - 2 * sunk.value).coerceAtLeast(0f) }) {
                key(clip.id) {
                    var talking by remember { mutableStateOf(false) }
                    LazyColumn(Modifier.weight(1f).fillMaxWidth(), contentPadding = PaddingValues(20.dp)) { about(app, clip, talking) { talking = it; if (it && !tube.talk.asked) tube.comments(Part.Order(0)) } }
                }
                // a song that plays meanwhile
                if (!tube.lead && (app.playing || app.loading())) { Dock(app); Spacer(Modifier.navigationBarsPadding()) }
            }
        }
        if (!watching && tube.lead) Mini(
            app, Modifier.offset { slot.topLeft.round() }.size(mini, mini * high / wide),
            move = { by -> scope.launch { off.snapTo(off.value + by) } },
            drop = { speed ->
                scope.launch {
                    val at = home(tube.corner) + off.value
                    if (speed != null) tube.corner = cornerFor(slot.center, speed, Size(wide.toFloat(), constraints.maxHeight.toFloat()))
                    off.snapTo(at - home(tube.corner))
                    off.animateTo(Offset.Zero, spring(stiffness = 500f), speed ?: Offset.Zero)
                }
            },
        )
    }
}

/** What's over the picture in the mini player, and the fingers on it: a tap opens its page, a drag takes it to another corner,
 *  and two fingers make it big or small. `drop` gets the speed it was let go at, or null from two fingers, which leave it in its corner. */
@Composable
private fun Mini(app: AppState, modifier: Modifier, move: (Offset) -> Unit, drop: (Offset?) -> Unit) {
    val tube = app.tube
    val at = rememberVideoPosition(tube)
    val dropped by rememberUpdatedState(drop)
    Box(
        modifier.graphicsLayer { alpha = (8 * tube.sunk.value - 7).coerceIn(0f, 1f) }.clip(RoundedCornerShape(12.dp)).border(1.dp, HAIR, RoundedCornerShape(12.dp))
            .semantics { contentDescription = tube.clip?.title.orEmpty() }.tap { tube.show() }
            .pointerInput(Unit) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    val speed = VelocityTracker()
                    var gone = Offset.Zero
                    var zoom = 1f
                    var moving = false
                    var two = false
                    do {
                        val e = awaitPointerEvent()
                        // where it is moves along with the finger, so the way is added up
                        val by = e.calculatePan()
                        gone += by; zoom *= e.calculateZoom()
                        speed.addPosition(e.changes.first().uptimeMillis, gone)
                        if (e.changes.size > 1) two = true
                        val started = !moving && (two || gone.getDistance() > viewConfiguration.touchSlop)
                        if (started) moving = true
                        if (moving) { move(if (started) gone else by); e.changes.forEach { it.consume() } }
                    } while (e.changes.any { it.pressed })
                    if (zoom > 1.15f) tube.big = true else if (zoom < 0.87f) tube.big = false
                    if (moving) dropped(if (two) null else speed.calculateVelocity().let { Offset(it.x, it.y) })
                }
            },
    ) {
        val round = Modifier.padding(6.dp).clip(CircleShape).background(black(120))
        Box(round.align(Alignment.TopStart)) { if (tube.loading && tube.error == null) Box(Modifier.size(32.dp), contentAlignment = Alignment.Center) { Spinner(18.dp, TEXT) } else Box(Modifier.size(32.dp).tap { tube.toggle() }, contentAlignment = Alignment.Center) { FillIcon(if (tube.playing) Ic.PAUSE else Ic.PLAY, 18, TEXT) } }
        Box(round.align(Alignment.TopEnd)) { IconBtn(Ic.X, TEXT, 32.dp, 18) { tube.close() } }
        Canvas(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(3.dp)) {
            val length = tube.duration()
            if (length > 0 && !tube.live) drawRect(VIDEO_RED, Offset.Zero, Size(size.width * (at / length).toFloat().coerceIn(0f, 1f), size.height))
        }
    }
}

/** What an open video's page does to the phone: the way back, the bars, how it's turned, and the screen that stays on. */
@Composable
private fun Watching(app: AppState, full: Boolean, activity: Activity?, leaveFull: () -> Unit) {
    val tube = app.tube
    val bars = remember { activity?.window?.let { WindowCompat.getInsetsController(it, it.decorView) } }
    BackHandler(app.stack.size > 1) { app.back() }
    BackHandler(full) { leaveFull() }
    LaunchedEffect(tube.full, tube.aspect > 1) { if (tube.full && tube.aspect > 1) activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE }
    DisposableEffect(full) {
        bars?.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (full) bars?.hide(WindowInsetsCompat.Type.systemBars())
        onDispose { bars?.show(WindowInsetsCompat.Type.systemBars()) }
    }
    DisposableEffect(Unit) { onDispose { tube.full = false; activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED } }
    val view = LocalView.current
    DisposableEffect(tube.playing) { view.keepScreenOn = tube.playing; onDispose { view.keepScreenOn = false } }
}

/** Under the video: its title, who made it, what to do with it, what they say about it, then videos like it or its comments. */
private fun LazyListScope.about(app: AppState, clip: Clip, talking: Boolean, talk: (Boolean) -> Unit) {
    val tube = app.tube
    val page = tube.page
    item {
        val lib = app.lib
        val channel = Channel(page?.channelId ?: clip.channelId, page?.channel ?: clip.channel, page?.avatar ?: clip.avatar)
        tube.line?.let { LineRow(app, it) }
        T(clip.title, 20, TEXT, SemiBold, lines = 4)
        Row(Modifier.padding(top = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Row(Modifier.weight(1f).tap { if (channel.id.isNotEmpty()) app.go(View.Channel(channel.id)) }, verticalAlignment = Alignment.CenterVertically) {
                Face(channel, 40)
                Column(Modifier.padding(horizontal = 12.dp)) {
                    T(channel.name, 15, TEXT, SemiBold)
                    page?.subscribers?.takeIf { it.isNotEmpty() }?.let { T(it, 13, TEXT2) }
                }
            }
            SubscribeBtn(app, channel)
        }
        Row(Modifier.bleed(20.dp).horizontalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 14.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Thumbs(page?.likes.orEmpty(), tube.dislikes, lib.liked.any { it.id == clip.id }, clip.id in lib.disliked, { app.like(clip) }, { app.dislike(clip) })
            val saved = lib.watchLater.any { it.id == clip.id } || lib.videoLists.any { l -> l.clips.any { it.id == clip.id } }
            Act(if (saved) Ic.CHECK else Ic.PLUS, if (saved) "Saved" else "Save") { app.savingClip = clip }
            val ctx = LocalContext.current
            Act(Ic.EXPORT, "Share") { shareClip(ctx, clip) }
        }
        if (page != null) Description(app, page)
        else if ("video-page" in app.busy) Loading(1)
        if (page != null) Row(Modifier.padding(top = 20.dp, bottom = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Chip("Related", !talking) { talk(false) }
            Chip(tube.talk.all.count.let { if (it.isEmpty()) "Comments" else "$it comments" }, talking) { talk(true) }
        }
    }
    if (talking) comments(app) else items(page?.related.orEmpty(), key = { it.id }) { ClipRow(app, it) }
    item { Spacer(Modifier.navigationBarsPadding()) }
}

fun shareClip(ctx: Context, c: Clip) = ctx.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "https://www.youtube.com/watch?v=${c.id}"), null))

/** One thing to do with the video. */
@Composable
private fun Act(glyph: String, label: String, onClick: () -> Unit) {
    val src = remember { MutableInteractionSource() }
    val h = pressed(src)
    Row(Modifier.height(36.dp).clip(RoundedCornerShape(18.dp)).background(white((22 + 16 * h).toInt())).tap(src, onClick = onClick).padding(horizontal = 14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(glyph, 17, TEXT)
        T(label, 14, TEXT, SemiBold)
    }
}

/** Like and dislike, each with how many did. */
@Composable
private fun Thumbs(likes: String, dislikes: String, liked: Boolean, disliked: Boolean, like: () -> Unit, dislike: () -> Unit) = Row(Modifier.height(36.dp).clip(RoundedCornerShape(18.dp)).background(white(22)), verticalAlignment = Alignment.CenterVertically) {
    Row(Modifier.fillMaxHeight().tap(onClick = like).semantics { contentDescription = "Like" }.padding(start = 14.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (liked) FillIcon(Ic.THUMBS_UP, 17, TEXT) else Icon(Ic.THUMBS_UP, 17, TEXT)
        if (likes.isNotEmpty()) T(likes, 14, TEXT, SemiBold)
    }
    Box(Modifier.size(1.dp, 20.dp).background(white(40)))
    Row(Modifier.fillMaxHeight().tap(onClick = dislike).semantics { contentDescription = "Dislike" }.padding(start = 12.dp, end = 14.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        if (disliked) FillIcon(Ic.THUMBS_DOWN, 17, TEXT) else Icon(Ic.THUMBS_DOWN, 17, TEXT)
        if (dislikes.isNotEmpty()) T(dislikes, 14, TEXT, SemiBold)
    }
}

/** The description with links that work; a time in it jumps there. */
@Composable
private fun Description(app: AppState, page: VideoPage) {
    var open by remember { mutableStateOf(false) }
    var cut by remember { mutableStateOf(false) }
    val text = linked(app, page.description, page.links)
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(white(12)).tap { open = !open }.padding(horizontal = 16.dp, vertical = 14.dp)) {
        T(dotted(page.views, page.date, if (page.likes.isEmpty()) "" else "${page.likes} likes"), 14, TEXT, SemiBold, lines = 2)
        if (page.description.isBlank()) return@Column
        BasicText(
            text, Modifier.padding(top = 8.dp), TextStyle(fontFamily = Sans, fontSize = 14.sp, color = TEXT2, lineHeight = 20.sp, textAlign = TextAlign.Left, textDirection = TextDirection.Content),
            onTextLayout = { if (!open) cut = it.hasVisualOverflow }, overflow = TextOverflow.Ellipsis, maxLines = if (open) Int.MAX_VALUE else 3,
        )
        if (cut) T(if (open) "Show less" else "Show more", 14, TEXT, SemiBold, modifier = Modifier.padding(top = 8.dp))
    }
}

/** A text with links that work. A time jumps there in the video. */
@Composable
fun linked(app: AppState, text: String, links: List<Pair<IntRange, Link>>): AnnotatedString {
    val ctx = LocalContext.current
    return remember(text, links) {
        joined(text, links, TextLinkStyles(SpanStyle(color = LINK_BLUE))) { link ->
            when (link) {
                is Link.Time -> app.tube.seek(link.at)
                is Link.Video -> app.tube.open(Clip(link.id))
                is Link.Channel -> app.go(View.Channel(link.id))
                is Link.Web -> runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link.url))) }
            }
        }
    }
}

private fun joined(text: String, links: List<Pair<IntRange, Link>>, style: TextLinkStyles, act: (Link) -> Unit): AnnotatedString = buildAnnotatedString {
    var at = 0
    for ((range, link) in links) {
        if (range.first < at) continue
        append(plainText(text.substring(at, range.first)))
        withLink(LinkAnnotation.Clickable("link", style) { act(link) }) { append(plainText(text.substring(range))) }
        at = range.last + 1
    }
    append(plainText(text.substring(at)))
}

/** The picture, and its controls: a tap shows them, a double tap on a side jumps ten seconds that way. In the mini player it's
 *  only the picture. */
@Composable
private fun Player(app: AppState, full: Boolean, modifier: Modifier, resize: () -> Unit) {
    val tube = app.tube
    val bare by remember { derivedStateOf { tube.sunk.value > 0.15f } }
    val videoId = tube.clip?.id
    val audioTracks = tube.audioTracks.distinctBy { it.id }
    val hasAudioChoice = videoId != null && audioTracks.size > 1
    var controls by remember { mutableStateOf(true) }
    var choosing by remember(videoId) { mutableStateOf<Choice?>(null) }
    var touched by remember { mutableStateOf(0L) }
    LaunchedEffect(controls, tube.playing, touched, choosing) { if (controls && tube.playing && choosing == null) { delay(3_000); controls = false } }
    LaunchedEffect(hasAudioChoice, choosing) {
        if (!hasAudioChoice && (choosing == Choice.Settings || choosing == Choice.AudioTrack)) choosing = null
    }
    fun jump(by: Int) { tube.seek(tube.position() + by); touched++ }
    Box(
        modifier.background(Color.Black).pointerInput(Unit) { detectTapGestures(onDoubleTap = { jump(if (it.x < size.width / 2) -10 else 10); controls = true }, onTap = { controls = !controls }) },
        contentAlignment = Alignment.Center,
    ) {
        tube.player?.let { p ->
            key(p) { AndroidView({ TextureView(it).also(p::setVideoTextureView) }, Modifier.aspectRatio(tube.aspect), onRelease = { p.clearVideoTextureView(it) }) }
        }
        if (!tube.shown) tube.clip?.let { ArtImage(still(it), 0, Modifier.aspectRatio(16 / 9f), ArtCache.HI) }
        if (bare) return@Box
        val a by animateFloatAsState(if (controls || !tube.playing || choosing != null) 1f else 0f, tween(150), label = "controls")
        val wait = tube.loading && tube.error == null
        val chapters = tube.page?.chapters.orEmpty()
        Words(tube, full, if (full) 56.dp * a else 44.dp * a + if (chapters.isEmpty()) 0.dp else 16.dp * a)
        if (a == 0f) { if (wait) Spinner(36.dp, TEXT); return@Box }
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = a * (1 - tube.sunk.value / 0.15f).coerceIn(0f, 1f) }.background(black(if (tube.error != null) 190 else 120)).then(if (full) Modifier.safeDrawingPadding() else Modifier).padding(horizontal = if (full) 16.dp else 4.dp, vertical = 4.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                IconBtn(Ic.CARET_DOWN, TEXT, 44.dp, 22) { if (full) resize() else app.down() }
                Box(Modifier.weight(1f)) { if (full) T(tube.clip?.title.orEmpty(), 15, TEXT, SemiBold) }
                if (tube.captions.isNotEmpty()) IconBtn(Ic.CLOSED_CAPTIONING, if (tube.caption != null) ON else TEXT, 44.dp, 20) { choosing = Choice.Subtitles }
                if (tube.qualities.isNotEmpty() || hasAudioChoice) PlayerSettingsButton(if (hasAudioChoice) "Player settings" else "Quality") {
                    choosing = if (hasAudioChoice) Choice.Settings else Choice.Quality
                }
                if (!tube.live) IconBtn(Ic.GAUGE, if (tube.speed != 1f) ON else TEXT, 44.dp, 20) { choosing = Choice.Speed }
            }
            if (tube.error != null) Column(Modifier.align(Alignment.Center), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                T(tube.error.orEmpty(), 15, TEXT, modifier = Modifier.padding(horizontal = 24.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Pill("Try again", TEXT, INK) { tube.toggle() }
                    tube.along(1)?.let { next -> Pill("Next video", white(40), TEXT) { tube.goOn(next) } }
                }
            } else Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(if (tube.line != null && !full) 8.dp else 28.dp)) {
                if (tube.line != null) IconBtn(Ic.SKIP_BACK, TEXT, 48.dp, 24) { tube.last() }
                if (!tube.live) IconBtn(Ic.REWIND, TEXT, 48.dp, 24) { jump(-10) }
                Box(Modifier.size(64.dp).tap { tube.toggle() }, contentAlignment = Alignment.Center) { if (wait) Spinner(36.dp, TEXT) else FillIcon(if (tube.playing) Ic.PAUSE else Ic.PLAY, 44, TEXT) }
                if (!tube.live) IconBtn(Ic.FAST_FORWARD, TEXT, 48.dp, 24) { jump(10) }
                if (tube.line != null) tube.along(1).let { next -> IconBtn(Ic.SKIP_FORWARD, if (next == null) MUTED else TEXT, 48.dp, 24) { next?.let(tube::goOn) } }
            }
            Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(start = 12.dp)) {
                val at = rememberVideoPosition(tube)
                val length = tube.duration()
                chapterAt(chapters, at)?.let { T(it.title, 13, TEXT) }
                if (tube.live) Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f)) { LiveLabel(tube) }
                    IconBtn(if (full) Ic.ARROWS_IN else Ic.ARROWS_OUT, TEXT, 44.dp, 20, resize)
                } else Row(verticalAlignment = Alignment.CenterVertically) {
                    T(fmtTime(at), 13, TEXT)
                    Box(Modifier.weight(1f).padding(horizontal = 12.dp), contentAlignment = Alignment.Center) {
                        Slider(if (length > 0) (at / length).toFloat() else 0f, VIDEO_RED) { tube.seek(it * tube.duration()); touched++ }
                        // a gap where each chapter starts, but not across the knob
                        if (length > 0) Canvas(Modifier.fillMaxWidth().height(3.dp)) {
                            val knob = size.width * (at / length).toFloat()
                            for (c in chapters) (size.width * (c.start / length).toFloat()).let { x -> if (c.start > 0 && kotlin.math.abs(x - knob) > 6.dp.toPx()) drawRect(Color.Black, Offset(x - 1.dp.toPx(), 0f), Size(2.dp.toPx(), size.height)) }
                        }
                    }
                    T(fmtTime(length), 13, TEXT)
                    IconBtn(if (full) Ic.ARROWS_IN else Ic.ARROWS_OUT, TEXT, 44.dp, 20, resize)
                }
            }
        }
    }
    val done = { choosing = null; controls = true; touched += 1 }
    when (choosing) {
        Choice.Settings -> if (hasAudioChoice) {
            val options = listOfNotNull(Choice.Quality.takeIf { tube.qualities.isNotEmpty() }, Choice.AudioTrack)
            Choices("Settings", options, null, { if (it == Choice.Quality) "Quality" else "Audio track" }, { choosing = it }, done, navigate = true)
        }
        Choice.AudioTrack -> if (hasAudioChoice && videoId != null) {
            Choices("Audio track", audioTracks, audioTracks.firstOrNull { it.id == tube.audioTrack?.id }, { it.label },
                { tube.audioTrack(it.id, videoId) }, done)
        }
        Choice.Speed -> Choices("Speed", listOf(0.5f, 0.75f, 1f, 1.25f, 1.5f, 2f), tube.speed, { "$it×".replace(".0×", "×") }, tube::speed, done)
        Choice.Quality -> {
            // this video may have less than what you chose on another
            val chosen = app.lib.videoQuality
            Choices("Quality", listOf(0) + tube.qualities, if (chosen == 0) 0 else tube.height, { if (it != 0) "${it}p" else if (chosen == 0) "Auto (${tube.height}p)" else "Auto" }, tube::quality, done)
        }
        Choice.Subtitles -> Choices("Subtitles", listOf(null) + tube.captions, tube.caption, { it?.name ?: "Off" }, tube::subtitles, done)
        null -> {}
    }
}

/** "Live", or the way back there once it was paused. */
@Composable
private fun LiveLabel(tube: Tube) {
    val behind by produceState(false, tube.clip) { while (true) { value = tube.behind() > 0; delay(500) } }
    if (!behind) return T("Live", 13, TEXT, SemiBold)
    Row(Modifier.tap { tube.goLive() }.padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        T("Back to live", 13, TEXT, SemiBold)
        Icon(Ic.SKIP_FORWARD, 14, TEXT)
    }
}

private enum class Choice { Settings, AudioTrack, Speed, Quality, Subtitles }

@Composable
private fun PlayerSettingsButton(label: String, onClick: () -> Unit) {
    val source = remember { MutableInteractionSource() }
    val h = pressed(source)
    Box(Modifier.size(44.dp).clip(CircleShape).background(white((18 * h).toInt())).tap(source, onClick = onClick)
        .semantics { contentDescription = label; role = Role.Button }, contentAlignment = Alignment.Center) {
        Icon(Ic.GEAR_SIX, (20 * (1 - 0.06f * h)).toInt(), TEXT, Modifier.clearAndSetSemantics {})
    }
}

/** A choice over the video; picking a setting closes it, while navigation opens its choices. */
@Composable
private fun <T> Choices(title: String, all: List<T>, now: T?, name: (T) -> String, pick: (T) -> Unit, done: () -> Unit, navigate: Boolean = false) = androidx.compose.ui.window.Dialog(done) {
    Column(Modifier.widthIn(max = 320.dp).clip(RoundedCornerShape(16.dp)).background(MENU).border(1.dp, HAIR, RoundedCornerShape(16.dp)).padding(12.dp)) {
        T(title, 16, TEXT, SemiBold, lines = 3, modifier = Modifier.padding(horizontal = 8.dp, vertical = 8.dp).semantics { heading() })
        LazyColumn(Modifier.heightIn(max = 320.dp).then(if (navigate) Modifier else Modifier.selectableGroup())) {
            items(all) { v ->
                val chosen = !navigate && v == now
                val click: () -> Unit = { pick(v); if (!navigate) done() }
                val source = remember { MutableInteractionSource() }
                val action = if (navigate) Modifier.clickable(source, null, role = Role.Button, onClick = click)
                    else Modifier.selectable(chosen, source, null, role = Role.RadioButton, onClick = click)
                Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).then(action).padding(horizontal = 8.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    T(name(v), 15, if (chosen || navigate) TEXT else TEXT2, if (chosen) SemiBold else Sans, lines = Int.MAX_VALUE, modifier = Modifier.weight(1f))
                    if (chosen) Icon(Ic.CHECK, 18, TEXT, Modifier.padding(start = 8.dp).clearAndSetSemantics {})
                }
            }
        }
    }
}

/** What's being said, at the foot of the picture, `up` over the controls. */
@Composable
private fun BoxScope.Words(tube: Tube, full: Boolean, up: Dp) {
    if (tube.cues.isEmpty()) return
    val said by produceState(emptyList<Cue>(), tube.cues) { while (true) { value = cuesAt(tube.cues, tube.position()); delay(100) } }
    if (said.isEmpty()) return
    BasicText(
        said.joinToString("\n") { it.text },
        Modifier.align(Alignment.BottomCenter).then(if (full) Modifier.safeDrawingPadding() else Modifier).padding(start = 24.dp, end = 24.dp, bottom = up + 8.dp).clip(RoundedCornerShape(6.dp)).background(black(180)).padding(horizontal = 8.dp, vertical = 3.dp),
        (if (full) 18 else 14).let { TextStyle(fontFamily = SemiBold, fontSize = it.sp, lineHeight = (it * 1.3f).sp, color = TEXT, textAlign = TextAlign.Center, textDirection = TextDirection.Content) },
    )
}

@Composable
private fun rememberVideoPosition(tube: Tube): Double {
    val p by produceState(tube.position(), tube.clip) { while (true) { value = tube.position(); delay(250) } }
    return p
}
