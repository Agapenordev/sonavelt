// YouTube mode: finding videos and watching them, with a player of their own. Port of tube.rs. The music
// side keeps its songs, queue and history; starting one pauses the other.
package app.sonavelt

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.net.Uri
import android.view.TextureView
import androidx.activity.compose.BackHandler
import androidx.annotation.OptIn
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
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
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.VideoSize
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.MergingMediaSource
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import kotlinx.coroutines.delay
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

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
    data class Search(val words: String) : Listing
}

/** What a list holds so far, or why it holds nothing, and how far down it you were. */
class Held(val clips: List<Clip> = emptyList(), val more: String? = null, val problem: String? = null, val scroll: LazyListState = LazyListState())

@OptIn(UnstableApi::class)
class Tube(private val app: AppState) {
    // ---------- finding ----------

    var query by mutableStateOf("")
    /** The topic picked on the home page; null for the feed. */
    var topic by mutableStateOf<String?>(null)
    val lists = mutableStateMapOf<Listing, Held>()
    private val asked = mutableStateMapOf<Listing, Unit>()
    fun asking(list: Listing) = list in asked
    /** The video you had watched last when the feed was made. */
    private var feedFrom: String? = null

    fun search(q: String) {
        val text = q.trim()
        query = text
        if (text.isEmpty()) return
        videoId(text)?.let { query = ""; return open(Clip(it)) }
        app.searchedVideos(text)
        find(Listing.Search(text))
    }

    /** Ask for a list, or for more of it. What's there stays until the answer comes. */
    fun find(list: Listing, further: Boolean = false) {
        val next = lists[list]?.more
        if (further && next == null || list in asked) return
        asked[list] = Unit
        if (lists[list]?.problem != null) lists.remove(list)
        val watched = app.lib.watched.take(5).map { it.id }
        if (list == Listing.Feed) feedFrom = watched.firstOrNull()
        app.main.launch {
            val r = app.io {
                if (further) Videos.searchMore(next!!) else when (list) {
                    Listing.Feed -> Videos.feed(watched)
                    is Listing.Topic -> Videos.topic(list.name)
                    is Listing.Search -> Videos.search(list.words)
                }
            }
            asked.remove(list)
            val had = lists[list]
            val f = r.getOrNull()
            lists[list] = when {
                // when it fails, what's there stays, and the end of the list isn't asked for again
                further && had != null -> Held((had.clips + f?.clips.orEmpty()).distinctBy { it.id }, f?.more, scroll = had.scroll)
                f == null -> if (had?.clips.isNullOrEmpty()) Held(problem = r.exceptionOrNull()?.message ?: "Couldn't reach YouTube") else had
                else -> Held(f.clips, f.more, if (f.clips.isEmpty()) "No videos found" else null)
            }
        }
    }

    /** Home was opened: its first feed, or picks that go with what you watched since the last ones. */
    fun freshFeed() { if (lists[Listing.Feed]?.clips.isNullOrEmpty() || app.lib.watched.firstOrNull()?.id != feedFrom) find(Listing.Feed) }

    /** Back to the top of the feed, and a new one. */
    fun refresh() {
        lists[Listing.Feed]?.scroll?.requestScrollToItem(0)
        find(Listing.Feed)
    }

    // ---------- watching ----------

    /** The open video. */
    var clip by mutableStateOf<Clip?>(null); private set
    var page by mutableStateOf<VideoPage?>(null); private set
    /** The video was started last: the player bar and the notification show it, not the music. */
    var lead by mutableStateOf(false)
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
    private var found: YouTube.Addresses? = null
    /** How often in a row an address was refused and looked up again. */
    private var again = 0

    /** To a video's page. From another video's page it takes that one's place, so going back leads to where you found them. */
    fun open(c: Clip) {
        if (app.view is View.Watch) app.replace(View.Watch(c)) else app.go(View.Watch(c))
    }

    /** Back to the open video's page. */
    fun show() {
        val c = clip ?: return
        app.side(videos = true)
        if ((app.view as? View.Watch)?.clip?.id != c.id) app.go(View.Watch(c))
    }

    /** Start a video, unless it's the one that's open. */
    fun play(c: Clip) {
        if (clip?.id == c.id) return
        val p = player ?: build().also { player = it }
        clip = c; page = null
        shown = false; ended = false; again = 0
        aspect = 16 / 9f
        p.stop()
        p.clearMediaItems()
        p.playWhenReady = true
        app.lead(video = true)
        load(0)
        app.task("video-page") {
            val r = app.io { Videos.page(c.id) }.getOrNull()
            if (clip?.id != c.id) return@task
            page = r
            // opened from a link: what it is comes with its page
            if (r != null && c.title.isEmpty()) { clip = c.copy(title = r.title, channel = r.channel, channelId = r.channelId, avatar = r.avatar); if (found != null) player?.replaceMediaItem(0, item()) }
            if (r != null) app.watchedVideo(clip!!)
        }
    }

    private fun build() = ExoPlayer.Builder(app.ctx)
        .setLoadControl(DefaultLoadControl.Builder().setBufferDurationsMs(50_000, 50_000, 500, 1_500).build())
        .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(), true)
        .setHandleAudioBecomingNoisy(true)
        .setWakeMode(C.WAKE_MODE_NETWORK)
        .build().also { it.addListener(Listener()); it.setPlaybackSpeed(speed) }

    private fun load(at: Long, wait: Long = 0) {
        val id = clip?.id ?: return
        lookup?.cancel()
        error = null; found = null
        loading = true
        lookup = app.main.launch {
            delay(wait)
            app.io { YouTube.video(id) }.onSuccess { found = it; prepare(at) }.onFailure { loading = false; error = whyNot(it) }
        }
    }

    private fun item() = clip!!.let { c ->
        MediaItem.Builder().setMediaId("yt:${c.id}").setUri(found!!.pictures.first()).setMediaMetadata(
            MediaMetadata.Builder().setTitle(c.title).setArtist(c.channel).setArtworkUri(Uri.parse(coverUrls(c.id).first())).setIsPlayable(true).setMediaType(MediaMetadata.MEDIA_TYPE_VIDEO).build(),
        ).build()
    }

    /** The picture and the sound come as two files, played as one. */
    private fun prepare(at: Long) {
        val f = found ?: return
        fun source(url: String, item: MediaItem): ProgressiveMediaSource {
            val http = DefaultHttpDataSource.Factory().setUserAgent(null).setDefaultRequestProperties(mapOf("User-Agent" to BROWSER_UA) + YouTube.headersFor(url))
            return ProgressiveMediaSource.Factory { Parts(http.createDataSource()) }.createMediaSource(item)
        }
        player?.run {
            setMediaSource(MergingMediaSource(source(f.pictures.first(), item()), source(f.sound, MediaItem.fromUri(f.sound))), at)
            prepare()
        }
    }

    fun toggle() {
        val p = player ?: return
        if (p.playWhenReady && error == null && !ended) return p.pause()
        if (error != null) load(p.currentPosition)
        if (ended) p.seekTo(0)
        p.play()
    }

    fun pause() { player?.pause() }
    fun position() = (player?.currentPosition ?: 0) / 1000.0
    fun duration() = player?.duration?.takeIf { it > 0 }?.div(1000.0) ?: clip?.length ?: 0.0
    fun seek(secs: Double) { player?.seekTo((secs.coerceIn(0.0, maxOf(duration(), 0.0)) * 1000).toLong()) }
    fun speed(v: Float) { speed = v; player?.setPlaybackSpeed(v) }

    /** Off screen only the sound is loaded. */
    fun picture(on: Boolean) {
        val p = player ?: return
        if (on == C.TRACK_TYPE_VIDEO in p.trackSelectionParameters.disabledTrackTypes) p.trackSelectionParameters = p.trackSelectionParameters.buildUpon().setTrackTypeDisabled(C.TRACK_TYPE_VIDEO, !on).build()
    }

    fun close() {
        lookup?.cancel()
        full = false
        clip = null; page = null; error = null; found = null
        loading = false
        app.lead(video = false)
        player?.release()
        player = null
        playing = false
        app.leaveVideo()
    }

    private inner class Listener : Player.Listener {
        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) { if (playWhenReady) app.lead(video = true) }
        override fun onIsPlayingChanged(isPlaying: Boolean) { playing = isPlaying; if (isPlaying) again = 0 }
        override fun onPlaybackStateChanged(state: Int) {
            ended = state == Player.STATE_ENDED
            if (state != Player.STATE_IDLE) loading = state == Player.STATE_BUFFERING
        }
        override fun onVideoSizeChanged(size: VideoSize) { if (size.height > 0) aspect = size.width * size.pixelWidthHeightRatio / size.height }
        override fun onRenderedFirstFrame() { shown = true }

        override fun onPlayerError(e: PlaybackException) {
            val at = player?.currentPosition ?: 0
            val rest = found?.pictures.orEmpty().drop(1)
            when {
                // an address refused, which YouTube does at times for a moment, or run out after some hours
                e.errorCode in 2000..2999 && again < 2 -> load(at, wait = 1_000L * again++)
                // a format this phone can't show: the next best
                e.errorCode !in 2000..2999 && rest.isNotEmpty() -> { found = YouTube.Addresses(rest, found!!.sound); prepare(at) }
                else -> { loading = false; error = "Couldn't load the video" }
            }
        }
    }
}

private fun still(c: Clip) = Track(c.title, c.channel, "y:${c.id}")
private fun dotted(vararg parts: String) = parts.filter { it.isNotEmpty() }.joinToString(" · ")

// ---------- Home, search and history ----------

@Composable
fun VideosPage(app: AppState) {
    val tube = app.tube
    val list = tube.topic?.let(Listing::Topic) ?: Listing.Feed
    val chips = rememberLazyListState(maxOf(TOPICS.indexOf(tube.topic), 0))
    key(list, tube.lists[list]?.scroll) {
        Page(tube.lists[list]?.scroll ?: rememberLazyListState()) { width ->
            item {
                TopRow(app)
                LazyRow(Modifier.bleed(20.dp).padding(bottom = 20.dp), chips, PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    items(listOf(null) + TOPICS) { t -> Chip(t ?: "All", t == tube.topic) { tube.topic = t; t?.let(Listing::Topic)?.takeIf { it !in tube.lists }?.let { tube.find(it) } } }
                }
            }
            clipGrid(tube, list, width)
        }
    }
}

@Composable
fun VideoSearchPage(app: AppState) {
    val tube = app.tube
    val focus = LocalFocusManager.current
    val field = remember { FocusRequester() }
    val list = Listing.Search(tube.query.trim())
    fun go(q: String) { focus.clearFocus(); tube.search(q) }
    // opened to type something, unless it's to go through what was found
    LaunchedEffect(Unit) { if (list !in tube.lists) field.requestFocus() }
    val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    Column(Modifier.fillMaxSize().padding(top = top + 12.dp)) {
        Row(Modifier.padding(start = 8.dp, end = 20.dp), verticalAlignment = Alignment.CenterVertically) {
            IconBtn(Ic.CARET_LEFT, TEXT, 44.dp, 20) { app.back() }
            Input(tube.query, "Search videos or paste a link", { tube.query = it }, Modifier.weight(1f).padding(start = 4.dp).focusRequester(field)) { go(tube.query) }
        }
        val scroll = tube.lists[list]?.scroll
        key(scroll) {
            BoxWithConstraints(Modifier.fillMaxSize()) {
                val width = maxWidth - 40.dp
                LazyColumn(Modifier.fillMaxSize(), scroll ?: rememberLazyListState(), PaddingValues(20.dp)) {
                    if (list in tube.lists || tube.asking(list)) clipGrid(tube, list, width)
                    else recentSearches(app.lib.videoSearches.toList(), app::forgetVideoSearches) { go(it) }
                }
            }
        }
    }
}

/** The videos you watched, newest first. */
@Composable
fun WatchedPage(app: AppState) {
    val watched = app.lib.watched.toList()
    Page {
        item {
            TopRow(app)
            Row(Modifier.padding(bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                T("History", 28, TEXT, SemiBold, modifier = Modifier.weight(1f))
                if (watched.isNotEmpty()) T("Clear", 14, TEXT2, modifier = Modifier.tap { app.forgetWatched(null) }.padding(8.dp))
            }
            if (watched.isEmpty()) Empty("Videos you watch are listed here, on this phone only")
        }
        items(watched, key = { it.id }) { c ->
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) { ClipRow(c) { app.tube.open(c) } }
                IconBtn(Ic.X, size = 36.dp, iconSize = 15) { app.forgetWatched(c.id) }
            }
        }
    }
}

/** A list's videos, which goes on as you scroll. */
private fun LazyListScope.clipGrid(tube: Tube, list: Listing, width: Dp) {
    val held = tube.lists[list]
    val gap = 16.dp
    val (cols, w) = cardColumns(width, 280.dp, gap)
    when {
        held == null -> items(3) {
            Row(Modifier.padding(bottom = 24.dp).breathe(), horizontalArrangement = Arrangement.spacedBy(gap)) {
                repeat(cols) {
                    Column(Modifier.width(w)) {
                        Box(Modifier.fillMaxWidth().aspectRatio(16 / 9f).clip(RoundedCornerShape(12.dp)).background(white(18)))
                        Line(Modifier.padding(start = 48.dp, top = 14.dp).fillMaxWidth(0.8f).height(11.dp))
                        Line(Modifier.padding(start = 48.dp, top = 8.dp).fillMaxWidth(0.5f).height(9.dp))
                    }
                }
            }
        }
        held.problem != null -> item {
            Empty(held.problem)
            Pill("Try again", white(26), TEXT) { tube.find(list) }
        }
        else -> {
            items(held.clips.chunked(cols), key = { it[0].id }) { row ->
                Row(Modifier.padding(bottom = 24.dp), horizontalArrangement = Arrangement.spacedBy(gap)) { row.forEach { ClipCard(it, Modifier.width(w)) { tube.open(it) } } }
            }
            // on screen a little before the end is reached
            if (held.more != null) item(key = "more${held.clips.size}") {
                LaunchedEffect(Unit) { tube.find(list, further = true) }
                Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) { Spinner() }
            }
        }
    }
}

/** A video's still with its length in the corner. */
@Composable
private fun Still(c: Clip, radius: Int, modifier: Modifier, size: Int = ArtCache.CARD) = Box(modifier.aspectRatio(16 / 9f)) {
    ArtImage(still(c), radius, Modifier.fillMaxSize(), size)
    if (c.length > 0) Box(Modifier.align(Alignment.BottomEnd).padding(6.dp).clip(RoundedCornerShape(5.dp)).background(black(200)).padding(horizontal = 6.dp, vertical = 2.dp)) { T(fmtTime(c.length), 12, TEXT, SemiBold) }
}

@Composable
private fun Face(id: String, picture: String?, size: Int) { if (picture != null) ArtImage(picture(picture, id), 0, Modifier.size(size.dp), circle = true) }

@Composable
private fun ClipCard(c: Clip, modifier: Modifier, onClick: () -> Unit) = Column(modifier.tap(onClick = onClick)) {
    Still(c, 12, Modifier.fillMaxWidth(), ArtCache.HI)
    Row(Modifier.padding(top = 10.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Face(c.channelId, c.avatar, 36)
        Column {
            T(c.title, 15, TEXT, SemiBold, lines = 2)
            T(dotted(c.channel, c.views, c.age), 13, TEXT2, lines = 2, modifier = Modifier.padding(top = 2.dp))
        }
    }
}

@Composable
private fun ClipRow(c: Clip, onClick: () -> Unit) = Row(Modifier.fillMaxWidth().tap(onClick = onClick).padding(vertical = 6.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
    Still(c, 8, Modifier.width(150.dp))
    Column(Modifier.weight(1f)) {
        T(c.title, 14, TEXT, SemiBold, lines = 2)
        T(c.channel, 13, TEXT2, modifier = Modifier.padding(top = 2.dp))
        T(dotted(c.views, c.age), 13, MUTED)
    }
}

// ---------- a video's page ----------

@Composable
fun WatchPage(app: AppState) {
    val tube = app.tube
    val clip = tube.clip ?: return
    val conf = LocalConfiguration.current
    val phone = conf.smallestScreenWidthDp < 600
    // a phone on its side has no room for more than the video
    val full = tube.full || phone && conf.screenWidthDp > conf.screenHeightDp
    val activity = LocalContext.current as? Activity
    val bars = remember { activity?.window?.let { WindowCompat.getInsetsController(it, it.decorView) } }
    fun leaveFull() {
        tube.full = false
        activity?.requestedOrientation = if (phone) ActivityInfo.SCREEN_ORIENTATION_PORTRAIT else ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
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
    Column(Modifier.fillMaxSize().then(if (full) Modifier.background(Color.Black) else Modifier.statusBarsPadding())) {
        // the same player on the page and over the whole screen, so nothing stops when it grows
        Player(app, full, if (full) Modifier.fillMaxSize() else Modifier.fillMaxWidth().aspectRatio(maxOf(tube.aspect, 1f).coerceAtMost(16 / 9f))) { if (full) leaveFull() else tube.full = true }
        if (!full) key(clip.id) { LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(20.dp)) { about(app, clip) } }
    }
}

/** Under the video: its title, who made it, what they say about it, and videos like it. */
private fun LazyListScope.about(app: AppState, clip: Clip) {
    val page = app.tube.page
    item {
        val ctx = LocalContext.current
        T(clip.title, 20, TEXT, SemiBold, lines = 4)
        Row(Modifier.padding(vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Face(page?.channelId ?: clip.channelId, page?.avatar ?: clip.avatar, 40)
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                T(page?.channel ?: clip.channel, 15, TEXT, SemiBold)
                page?.subscribers?.takeIf { it.isNotEmpty() }?.let { T(it, 13, TEXT2) }
            }
            IconBtn(Ic.EXPORT) { ctx.startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, "https://www.youtube.com/watch?v=${clip.id}"), null)) }
        }
        if (page != null) Description(app, page)
        else if ("video-page" in app.busy) Loading(1)
    }
    val related = page?.related.orEmpty()
    if (related.isNotEmpty()) item { T("Related", 18, TEXT, SemiBold, modifier = Modifier.padding(top = 24.dp, bottom = 8.dp)) }
    items(related, key = { it.id }) { ClipRow(it) { app.tube.open(it) } }
    item { Spacer(Modifier.navigationBarsPadding()) }
}

/** The description with links that work; a time in it jumps there. */
@Composable
private fun Description(app: AppState, page: VideoPage) {
    var open by remember { mutableStateOf(false) }
    var cut by remember { mutableStateOf(false) }
    val ctx = LocalContext.current
    val text = remember(page) {
        described(page, TextLinkStyles(SpanStyle(color = LINK_BLUE))) { link ->
            when (link) {
                is Link.Time -> app.tube.seek(link.at)
                is Link.Video -> app.tube.open(Clip(link.id))
                is Link.Web -> runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link.url))) }
            }
        }
    }
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(white(12)).tap { open = !open }.padding(horizontal = 16.dp, vertical = 14.dp)) {
        T(dotted(page.views, page.date, if (page.likes.isEmpty()) "" else "${page.likes} likes"), 14, TEXT, SemiBold, lines = 2)
        if (page.description.isBlank()) return@Column
        BasicText(
            text, Modifier.padding(top = 8.dp), TextStyle(fontFamily = Sans, fontSize = 14.sp, color = TEXT2, lineHeight = 20.sp),
            onTextLayout = { if (!open) cut = it.hasVisualOverflow }, overflow = TextOverflow.Ellipsis, maxLines = if (open) Int.MAX_VALUE else 3,
        )
        if (cut) T(if (open) "Show less" else "Show more", 14, TEXT, SemiBold, modifier = Modifier.padding(top = 8.dp))
    }
}

private fun described(page: VideoPage, style: TextLinkStyles, act: (Link) -> Unit): AnnotatedString = buildAnnotatedString {
    var at = 0
    for ((range, link) in page.links) {
        if (range.first < at) continue
        append(plainText(page.description.substring(at, range.first)))
        withLink(LinkAnnotation.Clickable("link", style) { act(link) }) { append(plainText(page.description.substring(range))) }
        at = range.last + 1
    }
    append(plainText(page.description.substring(at)))
}

/** The picture, and its controls: a tap shows them, a double tap on a side jumps ten seconds that way. */
@Composable
private fun Player(app: AppState, full: Boolean, modifier: Modifier, resize: () -> Unit) {
    val tube = app.tube
    var controls by remember { mutableStateOf(true) }
    var speeds by remember { mutableStateOf(false) }
    var touched by remember { mutableStateOf(0L) }
    LaunchedEffect(controls, tube.playing, touched) { if (controls && tube.playing) { delay(3_000); controls = false } }
    fun jump(by: Int) { tube.seek(tube.position() + by); touched++ }
    Box(
        modifier.background(Color.Black).pointerInput(Unit) { detectTapGestures(onDoubleTap = { jump(if (it.x < size.width / 2) -10 else 10); controls = true }, onTap = { controls = !controls }) },
        contentAlignment = Alignment.Center,
    ) {
        tube.player?.let { p ->
            key(p) { AndroidView({ TextureView(it).also(p::setVideoTextureView) }, Modifier.aspectRatio(tube.aspect), onRelease = { p.clearVideoTextureView(it) }) }
        }
        if (!tube.shown) tube.clip?.let { ArtImage(still(it), 0, Modifier.aspectRatio(16 / 9f), ArtCache.HI) }
        val a by animateFloatAsState(if (controls || !tube.playing) 1f else 0f, tween(150), label = "controls")
        val wait = tube.loading && tube.error == null
        if (a == 0f) { if (wait) Spinner(36.dp, TEXT); return@Box }
        Box(Modifier.fillMaxSize().graphicsLayer { alpha = a }.background(black(120)).then(if (full) Modifier.safeDrawingPadding() else Modifier).padding(horizontal = if (full) 16.dp else 4.dp, vertical = 4.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                IconBtn(Ic.CARET_DOWN, TEXT, 44.dp, 22) { if (full) resize() else app.back() }
                Box(Modifier.weight(1f)) { if (full) T(tube.clip?.title.orEmpty(), 15, TEXT, SemiBold) }
                IconBtn(Ic.GAUGE, if (tube.speed != 1f) ON else TEXT, 44.dp, 20) { speeds = true }
            }
            if (tube.error != null) Column(Modifier.align(Alignment.Center), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                T(tube.error.orEmpty(), 15, TEXT, modifier = Modifier.padding(horizontal = 24.dp))
                Pill("Try again", TEXT, INK) { tube.toggle() }
            } else Row(Modifier.align(Alignment.Center), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(28.dp)) {
                IconBtn(Ic.REWIND, TEXT, 48.dp, 24) { jump(-10) }
                Box(Modifier.size(64.dp).tap { tube.toggle() }, contentAlignment = Alignment.Center) { if (wait) Spinner(36.dp, TEXT) else FillIcon(if (tube.playing) Ic.PAUSE else Ic.PLAY, 44, TEXT) }
                IconBtn(Ic.FAST_FORWARD, TEXT, 48.dp, 24) { jump(10) }
            }
            Row(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                val at = rememberVideoPosition(tube)
                val length = tube.duration()
                T(fmtTime(at), 13, TEXT)
                Slider(if (length > 0) (at / length).toFloat() else 0f, VIDEO_RED, Modifier.weight(1f).padding(horizontal = 12.dp)) { tube.seek(it * tube.duration()); touched++ }
                T(fmtTime(length), 13, TEXT)
                IconBtn(if (full) Ic.ARROWS_IN else Ic.ARROWS_OUT, TEXT, 44.dp, 20, resize)
            }
        }
    }
    if (speeds) androidx.compose.ui.window.Dialog({ speeds = false }) {
        Column(Modifier.clip(RoundedCornerShape(16.dp)).background(MENU).padding(12.dp)) {
            for (v in listOf(0.5f, 0.75f, 1f, 1.25f, 1.5f, 2f)) MenuItem(if (v == tube.speed) Ic.CHECK else Ic.GAUGE, "$v×".replace(".0×", "×")) { tube.speed(v); speeds = false }
        }
    }
}

@Composable
private fun rememberVideoPosition(tube: Tube): Double {
    val p by produceState(tube.position(), tube.clip) { while (true) { value = tube.position(); delay(250) } }
    return p
}

/** The video in the mini player: a tap goes back to its page. */
@Composable
fun VideoDock(app: AppState) {
    val tube = app.tube
    val c = tube.clip ?: return
    Box(Modifier.fillMaxWidth().height(64.dp).tap { tube.show() }) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(HAIR))
        Row(Modifier.fillMaxSize().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            ArtImage(still(c), 8, Modifier.height(48.dp).aspectRatio(16 / 9f))
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                T(c.title, 14, TEXT, SemiBold)
                T(c.channel, 13, TEXT2)
            }
            PlayBtn(tube.playing, tube.loading, 40.dp) { tube.toggle() }
            IconBtn(Ic.X) { tube.close() }
        }
        val at = rememberVideoPosition(tube)
        Canvas(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(2.dp)) {
            val length = tube.duration()
            if (length > 0) drawRect(VIDEO_RED, Offset.Zero, Size(size.width * (at / length).toFloat().coerceIn(0f, 1f), size.height))
        }
    }
}
