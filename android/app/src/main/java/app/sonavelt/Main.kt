// The activity, the app object that owns the state, and the shell around every page: the moving
// background, the mini player, the bottom tabs, toasts and sheets.
package app.sonavelt

import android.app.Application
import android.content.ComponentName
import android.graphics.Bitmap
import android.os.Bundle
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.delay
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import kotlin.math.sqrt

class SonaveltApp : Application() {
    override fun onCreate() {
        super.onCreate()
        state = AppState(this)
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        // out of sight: music goes on without the pictures
        if (level >= TRIM_MEMORY_UI_HIDDEN) ArtCache.free()
    }

    companion object {
        lateinit var state: AppState
    }
}

class MainActivity : ComponentActivity() {
    private var controller: ListenableFuture<MediaController>? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge(SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        super.onCreate(savedInstanceState)
        setContent { Root(SonaveltApp.state) }
    }

    override fun onStart() {
        super.onStart()
        // binding the service gives the player its media session: notification, lock screen, headset buttons
        controller = MediaController.Builder(this, SessionToken(this, ComponentName(this, PlaybackService::class.java))).buildAsync()
        SonaveltApp.state.opened()
    }

    override fun onStop() {
        SonaveltApp.state.savePosition()
        SonaveltApp.state.closed()
        controller?.let(MediaController::releaseFuture)
        super.onStop()
    }
}

@Composable
fun Root(app: AppState) {
    val d = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(d.density * app.lib.settings.uiScale, d.fontScale)) {
        Box(Modifier.fillMaxSize().background(INK)) {
            Backdrop(app)
            val view = app.page
            // a video lies over the page it was found on, which is out of sight and reach until it's pulled down
            val covered = app.view is View.Watch
            val focus = LocalFocusManager.current
            LaunchedEffect(covered) { if (covered) focus.clearFocus() }
            BackHandler(app.stack.size > 1) { app.back() }
            Column(Modifier.fillMaxSize().drawWithContent { if (!covered || app.tube.sunk.value > 0) drawContent() }.then(if (covered) Modifier.clearAndSetSemantics {} else Modifier)) {
                Box(Modifier.weight(1f)) {
                    // the page glides in from the side it lies on: a tab from its place in the row, a page
                    // opened from the right, going back from the left; a little slower the first time it opens
                    key(view, app.navs) {
                        val a = remember { Animatable(0f) }
                        val first = remember { app.firstOpen }
                        LaunchedEffect(Unit) { a.animateTo(1f, tween(if (first) 340 else 260, easing = EaseOut)) }
                        val dir = app.pageDir
                        Box(Modifier.fillMaxSize().graphicsLayer { alpha = a.value; translationX = dir * (1 - a.value) * 24.dp.toPx() }) { Screen(app, view) }
                    }
                    // what scrolls up there leaves the clock readable
                    if (view != View.NowPlaying) {
                        val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
                        Box(Modifier.fillMaxWidth().height(top + 12.dp).background(Brush.verticalGradient(0f to black(210), 0.6f to black(170), 1f to black(0))))
                    }
                }
                if (view != View.NowPlaying) Column(Modifier.onGloballyPositioned { app.tube.floor = it.boundsInRoot().top }.background(black(150))) {
                    // the mini player only exists once there is a song, and a video has its own; YouTube mode shows the song while it plays
                    if (!app.tube.lead && app.current != null && (!app.onVideos || app.playing || app.loading())) Dock(app)
                    Tabs(app)
                }
            }
            VideoLayer(app)
            Toast(app)
            app.menu?.let { m -> BackHandler { app.menu = null }; MenuSheet(app, m) }
            app.clipMenu?.let { c -> BackHandler { app.clipMenu = null }; ClipSheet(app, c) }
            app.picker?.let { name -> BackHandler { app.picker = null }; PickerSheet(app, name) }
            app.listMenu?.let { v -> BackHandler { app.listMenu = null }; when (v) { is View.VideoList -> VideoListSheet(app, v); View.Watched -> HistorySheet(app); else -> PlaylistSheet(app, v) } }
            app.dropping?.let { songs -> BackHandler { app.dropping = null }; DropSheet(app, songs) }
            app.savingClip?.let { c -> BackHandler { app.savingClip = null }; SaveSheet(app, c) }
            app.namingList?.let { id -> BackHandler { app.namingList = null }; NameListSheet(app, id) }
            if (app.filtering) FilterSheet(app)
            app.aboutChannel?.let { id -> BackHandler { app.aboutChannel = null }; AboutSheet(app, id) }
            app.orderingChannel?.let { id -> BackHandler { app.orderingChannel = null }; OrderSheet(app, id) }
            if (app.lineOpen) { BackHandler { app.lineOpen = false }; LineSheet(app) }
            if (app.bringing) { BackHandler { app.closeBring() }; BringSheet(app) }
            if (app.notices) { BackHandler { app.notices = false }; NoticesSheet(app) }
            if (app.adding) { BackHandler { app.adding = false }; AddSheet(app) }
            app.syncAsk?.let { SyncAskSheet(app, it.n) }
            app.syncReplace?.let { BackHandler { app.syncReplace = null }; SyncReplaceSheet(app, it) }
            app.tour?.let { TourOverlay(app, it) }
            if (app.lib.settings.sides == null) SidesPage(app)
        }
    }
}

@Composable
private fun Screen(app: AppState, view: View) = when (view) {
    View.Home -> HomePage(app)
    View.NowPlaying -> NowPlayingPage(app)
    View.YouTube -> YouTubePage(app)
    View.Radio -> RadioPage(app)
    View.Library -> LibraryPage(app)
    View.Local -> LocalPage(app)
    View.Favorites, View.Recent, View.Queue -> ListPage(app, view)
    View.Heard -> HeardPage(app)
    View.Downloads -> DownloadsPage(app)
    View.Settings -> SettingsPage(app)
    is View.SettingsCat -> SettingsCatPage(app, view.cat)
    View.Equalizer -> EqualizerPage(app)
    is View.Playlist -> PlaylistPage(app, view.name)
    is View.Mix -> MixPage(app, view.i)
    View.Discover -> DiscoverPage(app)
    is View.Artist -> ArtistPage(app, view.name)
    is View.Album -> AlbumPage(app, view.name)
    View.Videos -> VideosPage(app)
    View.VideoSearch -> VideoSearchPage(app)
    View.Subscriptions -> SubscriptionsPage(app)
    View.Channels -> ChannelsPage(app)
    View.You -> YouPage(app)
    View.Watched -> HistoryPage(app)
    View.Later, View.Liked, is View.VideoList, is View.LinkedList -> KeptPage(app, view)
    View.VideoLists -> VideoListsPage(app)
    is View.Channel -> ChannelPage(app, view.id)
    is View.Watch -> {} // over the pages, in `VideoLayer`
}

/** The aura (or blurred cover, or plain ink; always ink in YouTube mode) behind everything; it drifts continuously, and only a few frames a second when idle. */
@Composable
private fun Backdrop(app: AppState) {
    var frame by remember { mutableLongStateOf(0L) }
    var t by remember { mutableStateOf(0f) }
    val plain by animateFloatAsState(if (app.onVideos) 1f else 0f, tween(260), label = "mode")
    LaunchedEffect(Unit) {
        var last = 0L
        while (true) {
            withFrameNanos { now ->
                val dt = if (last == 0L) 0.016f else ((now - last) / 1e9f).coerceIn(0f, 0.1f)
                last = now
                app.frame(dt)
                val s = app.lib.settings
                t = if (s.motion) now / 1e9f % 10_000f else 0f
                app.aura.render(t, s.brightness + 0.12f * app.level)
                frame = now
            }
            if (!app.playing && !app.buffering) delay(if (app.lib.settings.motion) 66 else 500)
        }
    }
    Canvas(Modifier.fillMaxSize()) {
        frame
        val s = app.lib.settings
        val blur = if (s.background == Background.BlurredCover) app.current?.let { ArtCache.cached(it) }?.blur else null
        when {
            s.background == Background.Solid -> drawRect(INK)
            blur != null -> blurredCover(blur, t, s.brightness + 0.12f * app.level)
            else -> paintAura(app.aura)
        }
        if (plain > 0f) drawRect(INK, alpha = plain)
    }
}

/** The mini player above the tabs; a tap opens Now playing. */
@Composable
internal fun Dock(app: AppState) {
    val t = app.current ?: return
    val (title, artist) = shown(t)
    // a full-width strip with a hairline on top, like the desktop's player
    Box(Modifier.fillMaxWidth().height(64.dp).mark(app, "dock").tap { app.go(View.NowPlaying) }) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(HAIR))
        Row(Modifier.fillMaxSize().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            ArtImage(t, 8, Modifier.size(48.dp))
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                T(title, 14, TEXT, SemiBold)
                T(if (t.isRadio) app.radioNow ?: artist else artist, 13, TEXT2)
                if (t.isRadio) LiveMark(app)
            }
            HeartBtn(app.lib.isFav(t)) { app.toggleFav(t) }
            PlayBtn(app.playing, app.loading(), 40.dp) { app.togglePlay() }
        }
        if (!t.isRadio) {
            val pos = rememberPosition(app, 500)
            val frac = app.duration()?.let { (pos / it).toFloat().coerceIn(0f, 1f) } ?: 0f
            val accent = app.accent
            Canvas(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(2.dp)) {
                drawRect(accent, Offset.Zero, Size(size.width * frac, size.height))
            }
        }
    }
}

/** Whether a station is on: the on-air mark, swelling with the music, and a word. */
@Composable
fun LiveMark(app: AppState) {
    val on = app.playing && !app.loading()
    val (word, color) = when {
        app.loading() -> "Tuning in" to MUTED
        on -> "Live" to app.accent
        else -> "Live, paused" to MUTED
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        OnAir(app.level, on, app.accent)
        T(word, 12, color, SemiBold, modifier = Modifier.padding(start = 4.dp))
    }
}

@Composable
private fun Tabs(app: AppState) {
    val root = app.stack.first()
    Row(Modifier.fillMaxWidth().navigationBarsPadding().padding(top = 6.dp, bottom = 4.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
        val tabs = if (app.onVideos) listOf(Triple(Ic.HOUSE, "Home", "videos"), Triple(Ic.MONITOR_PLAY, "Subscriptions", "subscriptions"), Triple(Ic.USER, "You", "you"))
        else listOf(Triple(Ic.HOUSE, "Home", "home"), Triple(Ic.MAGNIFYING_GLASS, "Search", "search"), Triple(Ic.COMPASS, "Discover", "discover"), Triple(Ic.RADIO, "Radio", "radio"), Triple(Ic.BOOKS, "Library", "library"))
        for ((v, tab) in (if (app.onVideos) VIDEO_TABS else TABS).zip(tabs)) {
            val (glyph, label, mark) = tab
            val on = root == v
            Column(Modifier.weight(1f).mark(app, "tab-$mark").tap { app.tab(v) }.padding(vertical = 4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Icon(glyph, 22, if (on) TEXT else TEXT2)
                T(label, 11, if (on) TEXT else TEXT2, if (on) SemiBold else Sans)
            }
        }
    }
}

@Composable
private fun Toast(app: AppState) {
    val (msg, t0) = app.toast ?: return
    val age by produceState(0f, t0) { while (true) { value = (System.nanoTime() - t0) / 1e9f; withFrameNanos { } } }
    if (age > 3f) { LaunchedEffect(t0) { if (app.toast?.second == t0) app.toast = null }; return }
    val a = minOf(age / 0.2f, (3f - age) / 0.2f, 1f).let { 1 - (1 - it) * (1 - it) * (1 - it) }
    Box(Modifier.fillMaxSize().navigationBarsPadding().padding(bottom = 140.dp, start = 24.dp, end = 24.dp), contentAlignment = Alignment.BottomCenter) {
        Box(Modifier.graphicsLayer { alpha = a; translationY = (1 - a) * 8.dp.toPx() }.clip(RoundedCornerShape(10.dp)).background(TOAST_BG).border(1.dp, HAIR, RoundedCornerShape(10.dp)).padding(horizontal = 18.dp, vertical = 10.dp)) {
            T(msg, 14, TEXT, lines = 3)
        }
    }
}

/** The long-press menu of a song: the desktop's right-click menu. */
@Composable
private fun MenuSheet(app: AppState, m: TrackMenu) {
    val t = m.list.getOrNull(m.i) ?: return
    var playlists by remember { mutableStateOf(false) }
    fun act(a: RowAct) { app.menu = null; app.apply(a, m.list, m.view) }
    Sheet({ app.menu = null }) {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(bottom = 8.dp)) {
            ArtImage(t, 8, Modifier.size(48.dp))
            Column(Modifier.padding(start = 12.dp)) {
                T(shown(t).first, 15, TEXT, SemiBold, lines = 2)
                T(shown(t).second, 13, TEXT2)
            }
        }
        m.why?.let { T(it, 13, TEXT2, lines = 2, modifier = Modifier.padding(bottom = 8.dp)) }
        if (playlists) {
            val names = app.lib.playlists.keys.toList()
            NewListField { act(RowAct.AddTo(m.i, it)) }
            LazyColumn(Modifier.heightIn(max = 360.dp)) { items(names) { n -> MenuItem(Ic.PLAYLIST, n) { act(RowAct.AddTo(m.i, n)) } } }
            return@Sheet
        }
        MenuItem(Ic.PLAY, "Play") { act(RowAct.Play(m.i)) }
        MenuItem(Ic.SKIP_FORWARD, "Play next") { act(RowAct.Next(m.i)) }
        MenuItem(Ic.PLUS, "Add to queue") { act(RowAct.Enqueue(m.i)) }
        if (!t.isRadio) MenuItem(Ic.SPARKLE, "Play similar songs") { act(RowAct.Similar(m.i)) }
        MenuItem(Ic.HEART, if (app.lib.isFav(t)) "Remove from favorites" else "Add to favorites") { act(RowAct.Fav(m.i)) }
        MenuItem(Ic.PLAYLIST, "Add to playlist") { playlists = true }
        if (canDownload(t)) {
            val kept = app.lib.downloads.any { it.key == t.key }
            MenuItem(Ic.ARROW_CIRCLE_DOWN, if (kept) "Remove download" else "Download for offline listening") { app.menu = null; if (kept) app.downloads.remove(listOf(t)) else app.downloads.add(listOf(t)) }
        }
        if (m.removable && m.view != View.Downloads) MenuItem(Ic.X, "Remove") { act(RowAct.Remove(m.i)) }
        if (m.suggested) {
            Box(Modifier.fillMaxWidth().padding(vertical = 6.dp).height(1.dp).background(HAIR))
            MenuItem(Ic.EYE_SLASH, "Not interested") { act(RowAct.Hide(m.i)) }
            MenuItem(Ic.PROHIBIT, "Don't recommend this artist") { act(RowAct.HideArtist(m.i)) }
        }
    }
}

/** The options of a playlist, from holding it: play it, change it, save it as a file, delete it. */
@Composable
private fun PlaylistSheet(app: AppState, view: View) {
    // Favorites plays and exports like a playlist, but its name and place are fixed
    val own = view is View.Playlist
    val name = (view as? View.Playlist)?.name ?: "Favorites"
    val list = (if (own) app.lib.playlists[name] else app.lib.favorites)?.toList().orEmpty()
    var naming by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    var to by remember { mutableStateOf(name) }
    val ctx = LocalContext.current
    fun close() { app.listMenu = null }
    // the sheet stays up while the file picker is open, or its answer would have nowhere to go
    val export = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("audio/x-mpegurl")) { uri ->
        if (uri != null) runCatching { ctx.contentResolver.openOutputStream(uri)!!.use { it.write(toM3u(list).toByteArray()) } }
            .onSuccess { app.toast("Exported $name") }.onFailure { app.toast("Couldn't export: ${it.message}") }
        close()
    }
    fun rename() {
        if (to.trim() == name || app.renamePlaylist(name, to)) close() else app.toast("That name is empty or already in use")
    }
    Sheet(::close) {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(bottom = 8.dp)) {
            if (!own) FavoritesCover(8, 20, Modifier.size(48.dp)) else Box(Modifier.size(48.dp).clip(RoundedCornerShape(8.dp)).background(white(13)), contentAlignment = Alignment.Center) {
                app.lib.playlistCovers(name).firstOrNull()?.let { ArtImage(it, 8, Modifier.fillMaxSize()) } ?: Icon(Ic.PLAYLIST, 20, MUTED)
            }
            Column(Modifier.padding(start = 14.dp)) {
                T(name, 16, TEXT, SemiBold)
                T(count(list.size, "song"), 13, TEXT2)
            }
        }
        when {
            naming -> Row(Modifier.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Input(to, "Name it", { to = it }, Modifier.weight(1f), 16, null, ImeAction.Done) { rename() }
                Box(Modifier.padding(start = 8.dp)) { Pill("Rename", app.accent, INK) { rename() } }
            }
            deleting -> {
                T(if (app.sync == null) "Delete this playlist?" else "Delete this playlist on all your devices?", 15, TEXT, lines = 2, modifier = Modifier.padding(vertical = 8.dp))
                Row(Modifier.padding(vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Pill("Delete", white(26), TEXT) { close(); app.deletePlaylist(name) }
                    Pill("Keep it", TEXT, INK) { close() }
                }
            }
            else -> {
                if (list.isNotEmpty()) {
                    MenuItem(Ic.PLAY, "Play") { close(); app.playList(list, 0) }
                    MenuItem(Ic.SHUFFLE, "Shuffle") { close(); app.shufflePlay(list) }
                }
                val songs = list.filter(::canDownload)
                val here = songs.all(app.downloads::has)
                if (songs.isNotEmpty()) MenuItem(Ic.ARROW_CIRCLE_DOWN, if (here) "Remove downloads" else "Download for offline listening") { close(); if (here) app.dropping = songs else app.downloads.add(songs) }
                if (own) {
                    MenuItem(Ic.PLUS, "Add songs") { close(); app.picker = name }
                    MenuItem(Ic.PENCIL_SIMPLE, "Rename") { naming = true }
                }
                // characters file systems don't allow in names, not only path separators
                if (list.isNotEmpty()) MenuItem(Ic.EXPORT, "Export as a file") { export.launch(name.replace(Regex("[/\\\\:*?\"<>|]"), "-") + ".m3u") }
                if (own) MenuItem(Ic.TRASH, "Delete") { deleting = true }
            }
        }
    }
}

/** Notifications: a new version with what changed in it, and what's new in this one. */
@Composable
private fun NoticesSheet(app: AppState) = Sheet({ app.notices = false }) {
    T("Notifications", 22, TEXT, SemiBold)
    Spacer(Modifier.height(16.dp))
    LazyColumn(Modifier.heightIn(max = 560.dp)) {
        item {
            val u = app.update
            val update = u is Update.Available || u is Update.Installing || u is Update.Failed
            when (u) {
                is Update.Available -> Notice(Ic.ARROW_CIRCLE_UP, app.accent, "Sonavelt ${u.release.version} is out", "You're on $VERSION", u.release.notes) {
                    Pill("Update to ${u.release.version}", app.accent, INK, Ic.DOWNLOAD_SIMPLE) { app.installUpdate() }
                }
                is Update.Installing -> Notice(Ic.ARROW_CIRCLE_UP, app.accent, "Downloading Sonavelt ${u.version}", null, emptyList()) { Spinner() }
                is Update.Failed -> Notice(Ic.ARROW_CIRCLE_UP, app.accent, "Couldn't update", u.message, emptyList()) { Pill("Check again", white(26), TEXT) { app.checkUpdate(quiet = false) } }
                else -> {}
            }
            if (Updater.whatsNew.isNotEmpty()) {
                if (update) Box(Modifier.fillMaxWidth().padding(vertical = 16.dp).height(1.dp).background(HAIR))
                Notice(Ic.SPARKLE, TEXT, "What's new in $VERSION", "The version you're on", Updater.whatsNew) {}
            } else if (!update) Scene(app, Ghost.Bell, "Nothing new")
        }
    }
}

@Composable
private fun Notice(glyph: String, color: androidx.compose.ui.graphics.Color, title: String, sub: String?, points: List<String>, action: @Composable () -> Unit) {
    Row {
        Box(Modifier.size(36.dp).clip(RoundedCornerShape(18.dp)).background(white(16)), contentAlignment = Alignment.Center) { Icon(glyph, 18, color) }
        Column(Modifier.weight(1f).padding(start = 14.dp)) {
            T(title, 16, TEXT, SemiBold, lines = 2)
            sub?.let { T(it, 13, TEXT2, lines = 5) }
            Spacer(Modifier.height(10.dp))
            action()
            points.forEach { p ->
                Row(Modifier.padding(top = 8.dp)) {
                    Box(Modifier.padding(top = 8.dp, end = 10.dp).size(4.dp).clip(RoundedCornerShape(2.dp)).background(TEXT2))
                    T(p, 14, TEXT2, lines = 4)
                }
            }
        }
    }
}

/** Asks before a sync removes many songs from every device; syncs wait for the answer, so it stays until one is given. */
@Composable
private fun SyncAskSheet(app: AppState, n: Int) = Sheet(null) {
    T("Remove $n items from all your devices?", 22, TEXT, SemiBold, lines = 3)
    Row(Modifier.padding(top = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Pill("Remove", white(26), TEXT) { app.answerSync(remove = true) }
        Pill("Keep them", TEXT, INK) { app.answerSync(remove = false) }
    }
}

@Composable
private fun SyncReplaceSheet(app: AppState, join: () -> Unit) = Sheet({ app.syncReplace = null }) {
    T("Join another sync group?", 22, TEXT, SemiBold, lines = 2)
    T("This device leaves its current group and sends its library to the new one. The old group keeps what it has", 14, TEXT2, lines = 4, modifier = Modifier.padding(top = 8.dp))
    Row(Modifier.padding(top = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Pill("Join", TEXT, INK) { app.syncReplace = null; join() }
        Pill("Cancel", white(26), TEXT) { app.syncReplace = null }
    }
}

/** A new playlist, or one imported from a Spotify or YouTube link or a file. */
@Composable
private fun AddSheet(app: AppState) {
    var name by remember { mutableStateOf("") }
    var link by remember { mutableStateOf("") }
    val ctx = LocalContext.current
    // the sheet stays up while the file picker is open, or its answer would have nowhere to go
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            app.adding = false
            val shown = ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c -> if (c.moveToFirst()) c.getString(0) else null }
            app.importFile(uri, shown ?: "Imported.m3u")
        }
    }
    fun create() { name.trim().takeIf { it.isNotEmpty() }?.let { app.adding = false; app.newPlaylist(it) } }
    fun import() { if (link.isNotBlank()) { app.adding = false; app.importLink(link) } }
    Sheet({ app.adding = false }) {
        T("New playlist", 22, TEXT, SemiBold)
        Spacer(Modifier.height(10.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Input(name, "Name it", { name = it }, Modifier.weight(1f), 15, Ic.PLAYLIST, ImeAction.Done) { create() }
            if (name.isNotBlank()) Box(Modifier.padding(start = 8.dp)) { Pill("Create", app.accent, INK) { create() } }
        }
        Box(Modifier.fillMaxWidth().padding(vertical = 20.dp).height(1.dp).background(HAIR))
        T("Import a playlist", 22, TEXT, SemiBold)
        T("Paste a Spotify or YouTube playlist link, or pick an .m3u file or a Spotify export .csv", 13, TEXT2, lines = 3)
        Spacer(Modifier.height(10.dp))
        Input(link, "https://open.spotify.com/playlist/…", { link = it }, Modifier.fillMaxWidth(), 15, Ic.LINK, ImeAction.Go) { import() }
        Row(Modifier.padding(top = 12.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Pill("Import", if (link.isNotBlank()) app.accent else white(26), if (link.isNotBlank()) INK else TEXT2, Ic.DOWNLOAD_SIMPLE) { import() }
            Pill("Pick a file", white(26), TEXT, Ic.FILE_TEXT) { file.launch(arrayOf("*/*")) }
        }
    }
}

/** Add songs to a playlist: from your favorites, history, files and YouTube. */
@Composable
private fun PickerSheet(app: AppState, name: String) {
    var q by remember { mutableStateOf("") }
    val inList = app.lib.playlists[name].orEmpty().map { it.key }.toSet()
    val seen = HashSet<String>()
    val pool = (app.yt + app.lib.favorites + app.lib.recent + app.local)
        .filter { !it.isRadio && seen.add(it.key) }
        .filter { q.isEmpty() || "${it.title} ${it.artist}".lowercase().contains(q.lowercase()) }
        .take(300)
    Sheet({ app.picker = null }) {
        T("Add to $name", 24, TEXT, SemiBold)
        Spacer(Modifier.height(12.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Input(q, "Filter, or search YouTube", { q = it }, Modifier.weight(1f), 15) {
                if (q.isNotBlank()) { app.ytQuery = q; app.searchYouTube(); q = "" }
            }
        }
        Spacer(Modifier.height(8.dp))
        LazyColumn(Modifier.heightIn(max = 420.dp)) {
            if ("yt" in app.busy) item { Searching(app.accent) }
            if (pool.isEmpty() && "yt" !in app.busy) item { Scene(app, Ghost.Look, "No songs found", 176.dp) }
            items(pool, key = { it.key }) { t ->
                val added = t.key in inList
                Row(Modifier.fillMaxWidth().height(52.dp).tap { if (!added) app.addToPlaylist(name, t) }, verticalAlignment = Alignment.CenterVertically) {
                    ArtImage(t, 6, Modifier.padding(4.dp).size(36.dp))
                    Column(Modifier.weight(1f).padding(horizontal = 10.dp)) {
                        T(t.title, 14, TEXT, SemiBold)
                        T(t.artist, 12, TEXT2)
                    }
                    Icon(if (added) Ic.CHECK else Ic.PLUS, 18, if (added) app.accent else TEXT2, Modifier.padding(end = 12.dp))
                }
            }
        }
        Box(Modifier.fillMaxWidth().padding(top = 12.dp), contentAlignment = Alignment.CenterEnd) { Pill("Done", TEXT, INK) { app.picker = null } }
    }
}

/** The Sonavelt mark: a velvet-red disc crossed by one cream sound wave that reads as an S. Port of logo.rs. */
fun logoPixels(n: Int): IntArray {
    val light = floatArrayOf(176f, 38f, 74f)
    val dark = floatArrayOf(92f, 14f, 42f)
    val wave = floatArrayOf(248f, 234f, 214f)
    // one full sine period top to bottom, leaning like an italic S
    val pts = (0..96).map { i ->
        val t = -0.56f + 1.12f * i / 96f
        val x = 0.27f * sin(t * PI.toFloat() / 0.56f)
        val a = 0.38f
        floatArrayOf(x * cos(a) - t * sin(a), x * sin(a) + t * cos(a))
    }
    val px = 2f / n
    return IntArray(n * n) { idx ->
        val x = (idx % n + 0.5f) * px - 1
        val y = (idx / n + 0.5f) * px - 1
        val r = sqrt(x * x + y * y)
        val disc = ((0.94f - r) / px + 0.5f).coerceIn(0f, 1f)
        // lit from the top left, like the sheen on velvet
        val k = ((x + y) * 0.5f + 0.5f).coerceIn(0f, 1f)
        var d = Float.MAX_VALUE
        for (s in 0 until pts.size - 1) {
            val (ax, ay) = pts[s].let { it[0] to it[1] }
            val (bx, by) = pts[s + 1].let { it[0] to it[1] }
            val dx = bx - ax
            val dy = by - ay
            val tt = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).coerceIn(0f, 1f)
            val ex = x - ax - tt * dx
            val ey = y - ay - tt * dy
            d = minOf(d, sqrt(ex * ex + ey * ey))
        }
        val w = ((0.105f - d) / px + 0.5f).coerceIn(0f, 1f)
        val c = IntArray(3) { ch -> ((light[ch] * (1 - k) + dark[ch] * k) * (1 - w) + wave[ch] * w).toInt() }
        ((disc * 255).toInt() shl 24) or (c[0] shl 16) or (c[1] shl 8) or c[2]
    }
}

@Composable
fun LogoMark(modifier: Modifier = Modifier) = Image(logo, "Sonavelt", modifier)

private val logo by lazy { Bitmap.createBitmap(logoPixels(96), 96, 96, Bitmap.Config.ARGB_8888).asImageBitmap() }
