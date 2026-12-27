// Songs kept on the phone to play offline: whole files of their own beside the replay cache, which makes
// room for new songs by dropping old ones. The library lists what you want kept; what isn't here yet is
// fetched one song at a time, and goes on by itself after a lost connection or a restart.
package app.sonavelt

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import androidx.annotation.OptIn
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.FileDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.TransferListener
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.schabi.newpipe.extractor.exceptions.ContentNotAvailableException
import java.io.File
import java.io.IOException
import java.io.InterruptedIOException
import java.security.MessageDigest

/** The file a song is kept in. A server chooses its own ids, so one that isn't a plain name goes by its hash. */
fun songFile(files: File, key: String): File {
    val name = key.replaceFirst(':', '-')
    val plain = name.length <= 80 && name.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }
    return File(File(files, "songs"), if (plain) name else MessageDigest.getInstance("SHA-256").digest(key.toByteArray()).joinToString("") { "%02x".format(it) })
}

fun canDownload(t: Track) = t.isYouTube || t.isServer

/** The song a player's address is for. */
private fun keyOf(uri: Uri): String? = when (uri.scheme) {
    "yt" -> "y:${uri.host}"
    "server" -> "s:${uri.lastPathSegment}"
    else -> null
}

/** Fill `to` with what `read` gives, whole or not at all: the file has its name only once everything is in it. `size`: null when that isn't known. */
fun fill(to: File, size: Long?, wanted: () -> Boolean = { true }, read: (ByteArray) -> Int): Long {
    val part = File("${to.path}.part")
    try {
        var got = 0L
        part.outputStream().use { out ->
            val buf = ByteArray(64 * 1024)
            while (true) {
                if (!wanted()) throw InterruptedIOException("Not wanted anymore")
                val n = read(buf)
                if (n < 0) break
                out.write(buf, 0, n)
                got += n
            }
            out.fd.sync()
        }
        if (got == 0L || size != null && got != size) throw IOException("The download was cut short")
        if (!part.renameTo(to)) throw IOException("Couldn't save the song")
        return got
    } finally {
        part.delete()
    }
}

@OptIn(UnstableApi::class)
private fun saveTo(from: DataSource, spec: DataSpec, to: File, wanted: () -> Boolean): Long = try {
    val size = from.open(spec).takeIf { it != C.LENGTH_UNSET.toLong() }
    fill(to, size, wanted) { from.read(it, 0, it.size) }
} finally {
    runCatching { from.close() }
}

/** A downloaded song from its file, anything else from `net`. */
@OptIn(UnstableApi::class)
class OrFile(private val files: File, private val net: DataSource) : DataSource {
    private val disk = FileDataSource()
    private var from = net

    override fun open(spec: DataSpec): Long {
        val file = keyOf(spec.uri)?.let { songFile(files, it) }?.takeIf { it.isFile }
        from = if (file != null) disk else net
        return from.open(if (file != null) spec.withUri(Uri.fromFile(file)) else spec)
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int) = from.read(buffer, offset, length)
    override fun getUri() = from.uri
    override fun getResponseHeaders(): Map<String, List<String>> = from.responseHeaders
    override fun addTransferListener(l: TransferListener) = net.addTransferListener(l)
    override fun close() = from.close()
}

/** What to fetch next: a song that failed waits behind the others, and is left for later after its third time. */
fun nextDownload(wanted: List<Track>, here: Set<String>, failed: Map<String, Int>): Track? =
    wanted.filter { it.key !in here && (failed[it.key] ?: 0) < 3 }.minByOrNull { failed[it.key] ?: 0 }

@OptIn(UnstableApi::class)
class Downloads(private val app: AppState) {
    private val files = app.ctx.filesDir
    private val dir = File(files, "songs")
    /** The songs that are here, by key, and their sizes. */
    private val here = mutableStateMapOf<String, Long>()
    private val failed = HashMap<String, Int>()
    private var job: Job? = null
    /** The song on its way. */
    var now by mutableStateOf<Track?>(null); private set
    /** Under way, also while it waits for YouTube. */
    var busy by mutableStateOf(false); private set
    private var got by mutableIntStateOf(0)
    /** You asked for them since the app started: then they come over mobile data too. */
    private var asked = false
    private var full = false
    @Volatile private var dropped = false

    /** What's on the phone. Files the library doesn't list are leftovers, unless it couldn't be read. */
    fun find(wanted: List<Track>, sure: Boolean) {
        val sizes = dir.listFiles().orEmpty().associate { it.name to it.length() }
        val mine = HashSet<String>()
        for (t in wanted) songFile(files, t.key).name.let { name -> sizes[name]?.let { here[t.key] = it; mine += name } }
        if (sure) (sizes.keys - mine).forEach { File(dir, it).delete() }
    }

    fun has(t: Track) = t.key in here
    val bytes get() = here.values.sum()
    /** Listed, and not here yet. */
    fun missing(all: List<Track>) = all.filter { it.key !in here }
    /** "Downloading 3 of 20" */
    val progress get() = "Downloading ${got + 1} of ${got + maxOf(missing(app.lib.downloads).size, 1)}"

    /** Keep these, or go on with the ones that aren't here yet. */
    fun add(songs: List<Track>) {
        val all = app.lib.downloads
        val listed = all.mapTo(HashSet()) { it.key }
        val new = songs.filter { canDownload(it) && listed.add(it.key) }
        if (new.isNotEmpty()) {
            all += new
            app.changed()
            app.toast(if (new.size == 1) "Downloading ${shown(new[0]).first}" else "Downloading ${new.size} songs")
        }
        asked = true
        full = false
        failed.clear()
        run()
    }

    fun remove(songs: List<Track>) {
        val keys = songs.mapTo(HashSet()) { it.key }
        val n = app.lib.downloads.count { it.key in keys }
        if (n == 0) return
        app.lib.downloads.removeAll { it.key in keys }
        keys.forEach { here.remove(it) }
        if (now?.key in keys) dropped = true
        app.changed()
        app.main.launch { app.io { keys.forEach { songFile(files, it).delete() } } }
        app.toast(if (n == 1) "Download removed" else "$n downloads removed")
    }

    /** Now and then: what waited for a connection goes on. Without having been asked for, not over mobile data. */
    fun tick() { if (!busy && !full && (asked || !app.metered())) run() }

    private fun run() {
        if (job?.isActive == true || !app.online() || next() == null) return
        busy = true
        got = 0
        job = app.main.launch {
            DownloadService.start(app)
            try {
                while (app.online()) {
                    val t = next() ?: break
                    // refused for asking too much: what you play goes first
                    if (t.isYouTube && YouTube.refusedLately) { now = null; delay(15_000); continue }
                    if (app.io { dir.mkdirs(); dir.usableSpace }.getOrDefault(0) < ROOM) {
                        full = true
                        app.toast("Not enough space for more downloads")
                        break
                    }
                    now = t
                    dropped = false
                    DownloadService.update()
                    val done = app.io { fetch(t) }
                    val why = done.exceptionOrNull()
                    when {
                        app.lib.downloads.none { it.key == t.key } -> app.io { songFile(files, t.key).delete() }
                        why == null -> { here[t.key] = done.getOrThrow(); got++; ArtCache.warmDisk(listOf(t)) }
                        why is ContentNotAvailableException -> {
                            app.lib.downloads.removeAll { it.key == t.key }
                            app.changed()
                            app.toast("${shown(t).first} can't be downloaded")
                        }
                        app.online() -> failed.merge(t.key, 1, Int::plus)
                    }
                    if (t.isYouTube) delay(1_500)
                }
            } finally {
                now = null
                busy = false
                DownloadService.stop()
            }
        }
    }

    private fun next() = nextDownload(app.lib.downloads, here.keys, failed)

    private fun fetch(t: Track): Long {
        val to = songFile(files, t.key)
        val http = DefaultHttpDataSource.Factory().setUserAgent(RADIO_UA).setAllowCrossProtocolRedirects(true).setConnectTimeoutMs(15_000).setReadTimeoutMs(20_000)
        if (t.isServer) return saveTo(http.createDataSource(), DataSpec(Uri.parse(Subsonic.stream(t.ref))), to) { !dropped }
        // played before, and still whole in the replay cache
        app.playback.replayed(t.ref)?.let { (from, spec) -> runCatching { saveTo(from, spec, to) { !dropped } }.onSuccess { return it } }
        var refused: IOException? = null
        repeat(3) {
            val url = YouTube.audioUrl(t.ref)
            try {
                return saveTo(Parts(http.setUserAgent(null).createDataSource()), DataSpec.Builder().setUri(url).setHttpRequestHeaders(YouTube.headersFor(url)).build(), to) { !dropped }
            } catch (e: HttpDataSource.InvalidResponseCodeException) {
                if (e.responseCode != 403) throw e
                refused = e
                YouTube.refused(t.ref)
            }
        }
        throw refused!!
    }

    private companion object { const val ROOM = 300_000_000L }
}

/** Keeps the app running while songs download, with a line about them. */
class DownloadService : Service() {
    companion object {
        private var running: DownloadService? = null

        /** Android allows it only from the screen; without it the download goes on for as long as the app does. */
        fun start(app: AppState) { runCatching { app.ctx.startForegroundService(Intent(app.ctx, DownloadService::class.java)) } }
        fun update() { running?.run { getSystemService(NotificationManager::class.java).notify(ID, line()); awake.acquire(10 * 60_000L) } }
        fun stop() { running?.stopSelf() }

        private const val ID = 7
        private const val CHANNEL = "downloads"
    }

    private val app get() = SonaveltApp.state
    private val awake by lazy { getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "sonavelt:downloads").apply { setReferenceCounted(false) } }

    private fun line(): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        return Notification.Builder(this, CHANNEL).setSmallIcon(android.R.drawable.stat_sys_download).setContentTitle(app.downloads.progress)
            .setContentText(app.downloads.now?.let { shown(it).first }).setContentIntent(open).setOngoing(true).setOnlyAlertOnce(true).build()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        getSystemService(NotificationManager::class.java).createNotificationChannel(NotificationChannel(CHANNEL, "Downloads", NotificationManager.IMPORTANCE_LOW))
        if (Build.VERSION.SDK_INT >= 29) startForeground(ID, line(), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC) else startForeground(ID, line())
        running = this
        awake.acquire(10 * 60_000L)
        // already over by the time Android got here
        if (!app.downloads.busy) stopSelf()
        return START_NOT_STICKY
    }

    /** Android 15's limit of six hours a day. */
    override fun onTimeout(startId: Int, fgsType: Int) = stopSelf()

    override fun onDestroy() {
        running = null
        if (awake.isHeld) awake.release()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?) = null
}

/** Beside a collection's Play: downloads it, turns while it does, and is filled in once all of it is here. */
@Composable
fun DownloadBtn(app: AppState, list: List<Track>) {
    val songs = list.filter(::canDownload)
    if (songs.isEmpty()) return
    val listed = app.lib.downloads.mapTo(HashSet()) { it.key }
    when {
        songs.all(app.downloads::has) -> Box(Modifier.size(44.dp).tap { app.dropping = songs }, contentAlignment = Alignment.Center) { FillIcon(Ic.ARROW_CIRCLE_DOWN, 22, app.accent) }
        app.downloads.busy && songs.all { it.key in listed } -> Box(Modifier.size(44.dp).tap { app.dropping = songs }, contentAlignment = Alignment.Center) { Spinner(20.dp) }
        else -> IconBtn(Ic.ARROW_CIRCLE_DOWN, null, 44.dp, 22) { app.downloads.add(songs) }
    }
}

/** Asked before a whole collection's downloads go. */
@Composable
fun DropSheet(app: AppState, songs: List<Track>) = Sheet({ app.dropping = null }) {
    val here = songs.all(app.downloads::has)
    T(if (here) "Remove ${count(songs.size, "download")}?" else "Stop downloading these?", 16, TEXT, SemiBold, modifier = Modifier.padding(vertical = 8.dp))
    Row(Modifier.padding(vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Pill(if (here) "Remove" else "Stop", white(26), TEXT) { app.dropping = null; app.downloads.remove(songs) }
        Pill(if (here) "Keep them" else "Go on", TEXT, INK) { app.dropping = null }
    }
}

@Composable
fun DownloadsPage(app: AppState) {
    val all = app.lib.downloads.toList()
    val d = app.downloads
    val missing = d.missing(all)
    Page {
        item {
            Header("Downloads", if (all.isEmpty()) null else "${count(all.size - missing.size, "song")} · ${"%.0f".format(d.bytes / 1e6)} MB")
            if (all.isNotEmpty()) PlayButtons(app, { d.missing(all).let { away -> all - away.toSet() } })
            if (d.busy) Row(Modifier.padding(bottom = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Spinner(18.dp)
                T(d.progress, 14, TEXT2)
            } else if (missing.isNotEmpty() && !app.offline) Box(Modifier.padding(bottom = 16.dp)) {
                Pill("Download ${count(missing.size, "more song")}", white(26), TEXT, Ic.ARROW_CIRCLE_DOWN) { d.add(missing) }
            }
            FilterBox(app, all.size)
        }
        if (all.isEmpty()) item { EmptyState(app, Ghost.Vinyl, "No downloads", listOf(Go.Search)) }
        trackRows(app, all, View.Downloads, removable = true)
    }
}
