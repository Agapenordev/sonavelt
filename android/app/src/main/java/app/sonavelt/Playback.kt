// Playback: one ExoPlayer for the app's life, shared with a MediaSessionService that gives Android
// the notification, lock screen and headset controls (the desktop's tray and MPRIS). Replaces
// audio.rs: Media3 decodes; a tee on the audio path gives the spectrum and beat their samples.
package app.sonavelt

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.audiofx.DynamicsProcessing
import android.media.audiofx.Equalizer
import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.util.BitmapLoader
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.util.Util
import androidx.media3.database.StandaloneDatabaseProvider
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSourceBitmapLoader
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.datasource.cache.CacheDataSource
import androidx.media3.datasource.cache.CacheWriter
import androidx.media3.datasource.cache.LeastRecentlyUsedCacheEvictor
import androidx.media3.datasource.cache.SimpleCache
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.exoplayer.audio.TeeAudioProcessor
import androidx.media3.exoplayer.drm.DrmSessionManagerProvider
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.source.MediaSource
import androidx.media3.exoplayer.source.ProgressiveMediaSource
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy
import androidx.media3.session.CacheBitmapLoader
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.MoreExecutors
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.Callable
import java.util.concurrent.Executors

/** The newest samples played, mono, for the spectrum and the beat. Written on the audio thread. */
@OptIn(UnstableApi::class)
class Scope : TeeAudioProcessor.AudioBufferSink {
    private val ring = FloatArray(4096)
    private var at = 0
    @Volatile var rate = 0
        private set
    private var channels = 2
    private var encoding = C.ENCODING_PCM_16BIT

    override fun flush(sampleRateHz: Int, channelCount: Int, encoding: Int) {
        rate = sampleRateHz; channels = maxOf(channelCount, 1); this.encoding = encoding
    }

    override fun handleBuffer(buffer: ByteBuffer) {
        val b = buffer.duplicate().order(ByteOrder.nativeOrder())
        synchronized(ring) {
            when (encoding) {
                C.ENCODING_PCM_16BIT -> while (b.remaining() >= 2 * channels) {
                    var s = 0f
                    repeat(channels) { s += b.short / 32768f }
                    ring[at] = s / channels; at = (at + 1) % ring.size
                }
                C.ENCODING_PCM_FLOAT -> while (b.remaining() >= 4 * channels) {
                    var s = 0f
                    repeat(channels) { s += b.float }
                    ring[at] = s / channels; at = (at + 1) % ring.size
                }
                else -> {}
            }
        }
    }

    /** The last 2048 samples, oldest first. */
    fun samples(): FloatArray = synchronized(ring) { FloatArray(2048) { ring[(at - 2048 + it + ring.size) % ring.size] } }

    /** Loudness of the last ~20 ms, as RMS. */
    fun rms(): Float {
        val s = samples()
        val n = maxOf(rate / 50, 64).coerceAtMost(s.size)
        var sum = 0f
        for (i in s.size - n until s.size) sum += s[i] * s[i]
        return kotlin.math.sqrt(sum / n)
    }
}

@OptIn(UnstableApi::class)
class Playback(ctx: Context) {
    val scope = Scope()
    /** YouTube songs, kept for replay and instant seeking, by video id. */
    val cache = SimpleCache(File(ctx.cacheDir, "youtube"), LeastRecentlyUsedCacheEvictor(1L shl 30), StandaloneDatabaseProvider(ctx))
    val player: ExoPlayer
    private val cached: CacheDataSource.Factory
    private var eq: Equalizer? = null
    private var dyn: DynamicsProcessing? = null

    init {
        val renderers = object : DefaultRenderersFactory(ctx) {
            override fun buildAudioSink(context: Context, enableFloatOutput: Boolean, enableAudioTrackPlaybackParams: Boolean): AudioSink =
                DefaultAudioSink.Builder(context).setAudioProcessors(arrayOf(TeeAudioProcessor(scope))).build()
        }
        // the browser's name as a default only: setUserAgent would override the one a YouTube stream must be fetched with
        val http = DefaultHttpDataSource.Factory().setUserAgent(null).setDefaultRequestProperties(mapOf("User-Agent" to BROWSER_UA))
            .setAllowCrossProtocolRedirects(true).setConnectTimeoutMs(15_000).setReadTimeoutMs(20_000)
        // "yt://<id>" becomes the video's audio address only when the cache doesn't have it
        val youtube = ResolvingDataSource.Factory(http) { spec ->
            if (spec.uri.scheme != "yt") return@Factory spec
            val url = YouTube.audioUrl(spec.uri.host!!)
            spec.withUri(Uri.parse(url)).withAdditionalHeaders(YouTube.headersFor(url))
        }
        cached = CacheDataSource.Factory().setCache(cache).setUpstreamDataSourceFactory { Refusable(youtube.createDataSource()) }.setFlags(CacheDataSource.FLAG_IGNORE_CACHE_ON_ERROR)
        // "server://song/<id>" becomes its address, with the sign-in, only here
        val plain = DefaultHttpDataSource.Factory().setUserAgent(RADIO_UA).setAllowCrossProtocolRedirects(true).setConnectTimeoutMs(15_000).setReadTimeoutMs(20_000)
        val other = ResolvingDataSource.Factory(plain) { spec ->
            if (spec.uri.scheme != "server") spec else spec.withUri(Uri.parse(Subsonic.stream(spec.uri.lastPathSegment.orEmpty())))
        }
        val sources = Router(ProgressiveMediaSource.Factory(cached), DefaultMediaSourceFactory(DefaultDataSource.Factory(ctx, other)))
        player = ExoPlayer.Builder(ctx, renderers)
            .setMediaSourceFactory(sources)
            // a song starts on its first third of a second of sound; after a stall, more, so it doesn't stall again
            .setLoadControl(DefaultLoadControl.Builder().setBufferDurationsMs(50_000, 50_000, 300, 1_500).build())
            .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(), true)
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()
        player.audioSessionId = Util.generateAudioSessionIdV21(ctx)
    }

    /** Sound settings onto the player's audio session: an equalizer preset and loudness evening. */
    @Synchronized // first run is on a background thread at launch; the session id must be read on main
    fun applySound(s: Settings, session: Int = player.audioSessionId) {
        runCatching {
            val e = eq ?: Equalizer(0, session).also { eq = it }
            val (lo, hi) = e.bandLevelRange.let { it[0].toInt() to it[1].toInt() }
            for (b in 0 until e.numberOfBands) {
                val hz = e.getCenterFreq(b.toShort()) / 1000f
                val db = when (s.eq) {
                    Eq.Off -> 0f
                    Eq.Bass -> if (hz <= 150) 6f else if (hz <= 400) 3f else 0f
                    Eq.Vocal -> if (hz in 150f..400f) -3f else if (hz in 1500f..5000f) 4f else 0f
                    Eq.Bright -> if (hz >= 5000) 5f else if (hz >= 2500) 2f else 0f
                }
                e.setBandLevel(b.toShort(), (db * 100).toInt().coerceIn(lo, hi).toShort())
            }
            e.enabled = s.eq != Eq.Off
        }
        runCatching {
            // a gentle compressor with makeup gain, like ffmpeg's dynaudnorm on desktop: works on live streams too
            val d = dyn ?: run {
                val cfg = DynamicsProcessing.Config.Builder(DynamicsProcessing.VARIANT_FAVOR_FREQUENCY_RESOLUTION, 2, false, 0, true, 1, false, 0, true).build()
                cfg.setMbcBandAllChannelsTo(0, DynamicsProcessing.MbcBand(true, 20000f, 10f, 300f, 3f, -24f, 6f, -90f, 1f, 0f, 6f))
                cfg.setLimiterAllChannelsTo(DynamicsProcessing.Limiter(true, true, 0, 1f, 60f, 10f, -1f, 0f))
                DynamicsProcessing(0, session, cfg).also { dyn = it }
            }
            d.enabled = s.level
        }
    }

    /** The first seconds of a song likely to play next, into the cache: a tap then starts it without waiting for the network. */
    fun precache(id: String) {
        val spec = DataSpec.Builder().setUri("yt://$id").setKey(cacheKey(id)).setLength(HEAD_BYTES).build()
        runCatching { CacheWriter(cached.createDataSource(), spec, null, null).cache() }
    }

    fun clearCache() = cache.keys.toList().forEach { runCatching { cache.removeResource(it) } }
    fun cacheBytes() = cache.cacheSpace
}

/** About ten seconds of sound. */
private const val HEAD_BYTES = 160L * 1024

private fun cacheKey(id: String) = "yt:$id"

/** A song whose address YouTube refuses is looked up again before the player hears of it. */
@OptIn(UnstableApi::class)
class Refusable(private val from: DataSource, private val refused: (String) -> Unit = YouTube::refused) : DataSource by from {
    override fun open(spec: DataSpec): Long {
        repeat(3) {
            try {
                return from.open(spec)
            } catch (e: HttpDataSource.InvalidResponseCodeException) {
                if (e.responseCode != 403 || spec.uri.scheme != "yt") throw e
                runCatching { from.close() }
                refused(spec.uri.host!!)
            }
        }
        return from.open(spec)
    }

    override fun getResponseHeaders(): Map<String, List<String>> = from.responseHeaders
}

/** YouTube through the replay cache, everything else (stations, HLS, your files) straight. */
@OptIn(UnstableApi::class)
private class Router(private val yt: MediaSource.Factory, private val other: MediaSource.Factory) : MediaSource.Factory {
    override fun setDrmSessionManagerProvider(p: DrmSessionManagerProvider) = apply { yt.setDrmSessionManagerProvider(p); other.setDrmSessionManagerProvider(p) }
    override fun setLoadErrorHandlingPolicy(p: LoadErrorHandlingPolicy) = apply { yt.setLoadErrorHandlingPolicy(p); other.setLoadErrorHandlingPolicy(p) }
    override fun getSupportedTypes() = other.supportedTypes
    override fun createMediaSource(item: MediaItem): MediaSource =
        if (item.localConfiguration?.uri?.scheme == "yt") yt.createMediaSource(item) else other.createMediaSource(item)
}

/** A track as the player and the media notification see it. */
fun mediaItem(t: Track): MediaItem {
    val uri = when {
        t.isYouTube -> "yt://${t.ref}"
        t.isServer -> Subsonic.uri("song", t.ref).toString()
        else -> t.ref
    }
    val art = when {
        t.isYouTube -> coverUrls(t.ref).first()
        // the logo the app found; else the listed logo, if it is a picture rather than the website
        t.isRadio -> ArtCache.logoUrl(t) ?: t.art?.split(' ')?.firstOrNull()?.takeIf { a ->
            listOf(".png", ".jpg", ".jpeg", ".webp", ".gif").any { a.substringBefore('?').lowercase().endsWith(it) }
        }
        t.isServer -> t.art?.let { Subsonic.uri("cover", it).toString() }
        else -> null
    }
    return MediaItem.Builder()
        .setMediaId(t.key)
        .setUri(uri)
        .apply { if (t.isYouTube) setCustomCacheKey(cacheKey(t.ref)) }
        .setMediaMetadata(
            MediaMetadata.Builder().setTitle(shown(t).first).setArtist(shown(t).second).setArtworkUri(art?.let(Uri::parse))
                .setIsPlayable(true).setMediaType(if (t.isRadio) MediaMetadata.MEDIA_TYPE_RADIO_STATION else MediaMetadata.MEDIA_TYPE_MUSIC).build(),
        )
        .build()
}

/** The notification's and lock screen's covers: the largest a video has, without its black bars. */
@OptIn(UnstableApi::class)
private class Covers(private val other: BitmapLoader) : BitmapLoader by other {
    private val pool = MoreExecutors.listeningDecorator(Executors.newSingleThreadExecutor())

    override fun loadBitmap(uri: Uri): ListenableFuture<Bitmap> {
        if (uri.scheme == "server") return pool.submit(Callable {
            val bytes = Subsonic.cover(uri.lastPathSegment.orEmpty(), ArtCache.CARD)?.let { fetchBytes(it) } ?: throw java.io.IOException("No cover")
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: throw java.io.IOException("No cover")
        })
        if (uri.host != "i.ytimg.com") return other.loadBitmap(uri)
        return pool.submit(Callable {
            val bytes = coverUrls(uri.pathSegments[1]).firstNotNullOfOrNull { fetchBytes(it) } ?: throw java.io.IOException("No cover")
            cropLetterbox(BitmapFactory.decodeByteArray(bytes, 0, bytes.size) ?: throw java.io.IOException("No cover"))
        })
    }
}

@OptIn(UnstableApi::class)
class PlaybackService : MediaLibraryService() {
    companion object {
        private var session: MediaLibrarySession? = null

        /** The notification and the lock screen show this player from now on. */
        fun follow(p: Player) { session?.let { if (it.player !== p) it.player = p } }

        /** New picks are in: a car showing the old ones reads them again. */
        fun newPicks() { session?.notifyChildrenChanged(CarTab.Home.id, Int.MAX_VALUE, null) }
    }

    override fun onCreate() {
        super.onCreate()
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val app = SonaveltApp.state
        session = MediaLibrarySession.Builder(this, app.leading, CarLibrary(app)).setSessionActivity(open).setBitmapLoader(CacheBitmapLoader(Covers(DataSourceBitmapLoader.Builder(this).build()))).build()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo) = session

    override fun onTaskRemoved(rootIntent: Intent?) {
        // swiped away while paused: nothing to keep running for
        val p = session?.player
        if (p == null || !p.playWhenReady || p.mediaItemCount == 0) stopSelf()
    }

    override fun onDestroy() {
        session?.release() // the player belongs to the app and outlives the service
        session = null
        super.onDestroy()
    }
}
