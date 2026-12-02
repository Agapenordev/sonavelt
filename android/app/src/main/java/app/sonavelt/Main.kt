// The activity, the app object that owns the state, and the shell around every page: the moving
// background, the mini player, the bottom tabs, toasts and sheets.
package app.sonavelt

import android.app.Application
import android.content.ComponentName
import android.graphics.Bitmap
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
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
    }

    override fun onStop() {
        SonaveltApp.state.savePosition()
        controller?.let(MediaController::releaseFuture)
        super.onStop()
    }
}

private val EaseOut = CubicBezierEasing(0.33f, 1f, 0.68f, 1f)

@Composable
fun Root(app: AppState) {
    val d = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(d.density * app.lib.settings.uiScale, d.fontScale)) {
        Box(Modifier.fillMaxSize().background(INK)) {
            Backdrop(app)
            val view = app.view
            BackHandler(app.stack.size > 1) { app.back() }
            Column(Modifier.fillMaxSize()) {
                Box(Modifier.weight(1f)) {
                    // each page fades in and rises a little, like the desktop's view change
                    key(view, app.viewSince) {
                        val a = remember { Animatable(0f) }
                        LaunchedEffect(Unit) { a.animateTo(1f, tween(350, easing = EaseOut)) }
                        Box(Modifier.fillMaxSize().graphicsLayer { alpha = a.value; translationY = (1 - a.value) * 10.dp.toPx() }) { Screen(app, view) }
                    }
                }
                if (view != View.NowPlaying) {
                    // the mini player only exists once there is a song
                    if (app.current != null) Dock(app)
                    Tabs(app)
                }
            }
            Toast(app)
            app.menu?.let { m -> BackHandler { app.menu = null }; MenuSheet(app, m) }
            app.picker?.let { name -> BackHandler { app.picker = null }; PickerSheet(app, name) }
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
    View.Settings -> SettingsPage(app)
    is View.Playlist -> PlaylistPage(app, view.name)
    is View.Mix -> MixPage(app, view.i)
}

/** The aura (or blurred cover, or plain ink) behind everything; it drifts continuously, and only a few frames a second when idle. */
@Composable
private fun Backdrop(app: AppState) {
    var frame by remember { mutableLongStateOf(0L) }
    var t by remember { mutableStateOf(0f) }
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
    }
}

/** The mini player above the tabs; a tap opens Now playing. */
@Composable
private fun Dock(app: AppState) {
    val t = app.current ?: return
    Box(Modifier.padding(horizontal = 8.dp).fillMaxWidth().height(64.dp).clip(RoundedCornerShape(18.dp)).background(black(150)).border(1.dp, HAIR, RoundedCornerShape(18.dp)).tap { app.go(View.NowPlaying) }) {
        Row(Modifier.fillMaxSize().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            ArtImage(t, 10, Modifier.size(48.dp))
            Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
                T(t.title, 14, TEXT, SemiBold)
                T(if (t.isRadio) app.radioNow ?: t.artist else t.artist, 13, TEXT2)
            }
            HeartBtn(app.lib.isFav(t)) { app.toggleFav(t) }
            PlayBtn(app.playing, app.loading(), 40.dp) { app.togglePlay() }
        }
        if (!t.isRadio) {
            val pos = rememberPosition(app, 500)
            val frac = app.duration()?.let { (pos / it).toFloat().coerceIn(0f, 1f) } ?: 0f
            val accent = app.accent
            Canvas(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(2.dp)) {
                drawRect(accent, Offset(16.dp.toPx(), 0f), Size((size.width - 32.dp.toPx()) * frac, size.height))
            }
        }
    }
}

@Composable
private fun Tabs(app: AppState) {
    val root = app.stack.first()
    Row(Modifier.fillMaxWidth().navigationBarsPadding().padding(top = 6.dp, bottom = 4.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
        for ((glyph, label, v) in listOf(Triple(Ic.HOUSE, "Home", View.Home), Triple(Ic.YOUTUBE_LOGO, "YouTube", View.YouTube), Triple(Ic.RADIO, "Radio", View.Radio), Triple(Ic.BOOKS, "Library", View.Library))) {
            val on = root == v
            Column(Modifier.weight(1f).tap { app.tab(v) }.padding(vertical = 4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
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
                T(t.title, 15, TEXT, SemiBold, lines = 2)
                T(t.artist, 13, TEXT2)
            }
        }
        m.why?.let { T(it, 13, TEXT2, lines = 2, modifier = Modifier.padding(bottom = 8.dp)) }
        if (playlists) {
            val names = app.lib.playlists.keys.toList()
            if (names.isEmpty()) T("Create one in Library", 14, MUTED, modifier = Modifier.padding(8.dp))
            LazyColumn(Modifier.heightIn(max = 360.dp)) { items(names) { n -> MenuItem(Ic.PLAYLIST, n) { act(RowAct.AddTo(m.i, n)) } } }
            return@Sheet
        }
        MenuItem(Ic.PLAY, "Play") { act(RowAct.Play(m.i)) }
        MenuItem(Ic.SKIP_FORWARD, "Play next") { act(RowAct.Next(m.i)) }
        MenuItem(Ic.PLUS, "Add to queue") { act(RowAct.Enqueue(m.i)) }
        MenuItem(Ic.HEART, if (app.lib.isFav(t)) "Remove from favorites" else "Add to favorites") { act(RowAct.Fav(m.i)) }
        MenuItem(Ic.PLAYLIST, "Add to playlist") { playlists = true }
        if (m.removable) MenuItem(Ic.X, "Remove") { act(RowAct.Remove(m.i)) }
        if (m.suggested) {
            Box(Modifier.fillMaxWidth().padding(vertical = 6.dp).height(1.dp).background(HAIR))
            MenuItem(Ic.EYE_SLASH, "Not interested") { act(RowAct.Hide(m.i)) }
            MenuItem(Ic.PROHIBIT, "Don't recommend this artist") { act(RowAct.HideArtist(m.i)) }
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
        T("Add to $name", 30, TEXT, Serif)
        T("From your favorites, history, files and YouTube", 14, TEXT2, lines = 2, modifier = Modifier.padding(bottom = 12.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Input(q, "Filter, or search YouTube", { q = it }, Modifier.weight(1f), 15) {
                if (q.isNotBlank()) { app.ytQuery = q; app.searchYouTube(); q = "" }
            }
            if ("yt" in app.busy) Box(Modifier.padding(start = 12.dp)) { Spinner() }
        }
        Spacer(Modifier.height(8.dp))
        LazyColumn(Modifier.heightIn(max = 420.dp)) {
            if (pool.isEmpty()) item { T("Nothing matches. Press search to look on YouTube", 14, MUTED, lines = 2, modifier = Modifier.padding(8.dp)) }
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
fun LogoMark(modifier: Modifier = Modifier) {
    val img = remember { Bitmap.createBitmap(logoPixels(96), 96, 96, Bitmap.Config.ARGB_8888).asImageBitmap() }
    Image(img, "Sonavelt", modifier)
}
