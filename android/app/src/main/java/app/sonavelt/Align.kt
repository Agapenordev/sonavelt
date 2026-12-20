// Lyrics in time with the upload that's playing. LRCLIB's timings follow the album recording; a music video, a
// lyrics channel's copy or a slowed edit starts later or runs at another speed. So the upload is compared with
// the recording itself (YouTube Music's copy of it, the same length as the lyrics) by when the sound gets louder,
// and the lyrics are moved and stretched to where the two line up. Done once per song and kept.
package app.sonavelt

import android.media.AudioFormat
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import kotlinx.serialization.Serializable
import java.io.File
import java.nio.ByteOrder
import kotlin.math.abs
import kotlin.math.log10
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sqrt

/** Loudness frames per second. */
const val FPS = 50

/** How much of the recording is compared, in seconds: enough for its opening and first verse. */
private const val WINDOW = 90.0
private const val MIN_SCORE = 0.3
private const val MIN_MARGIN = 0.06

/** Lyric time in the upload = time in the recording × `ratio` + `offset`; the upload's own parts without music
 *  after `until` seconds still count separately. */
@Serializable
data class Fit(val ratio: Double, val offset: Double, val until: Double)

/** Where the lyrics fall in this upload, worked out once per video and kept in the cache folder; null when no
 *  recording of the right length turns up or the two don't line up clearly. */
fun lyricFit(cache: File, t: Track, l: Lyrics): Fit? {
    val file = File(cache, "lyric-fit.json")
    val saved = runCatching { Library.json.decodeFromString<Map<String, Fit?>>(file.readText()) }.getOrDefault(emptyMap()).toMutableMap()
    if (t.ref in saved) return saved[t.ref]
    val fit = runCatching { measureFit(t, l) }.getOrElse { return null } // a network failure is tried again next time
    saved[t.ref] = fit
    runCatching { file.parentFile?.mkdirs(); file.writeText(Library.json.encodeToString(saved)) }
    return fit
}

private fun measureFit(t: Track, l: Lyrics): Fit? {
    if (l.length <= 0) return null
    // the recording: the song on YouTube Music whose length is the lyrics' length
    val rec = YouTube.songSearch("${l.artist} ${l.title}", 6).filter { it.duration != null && abs(it.duration - l.length) <= 2 }.minByOrNull { abs(it.duration!! - l.length) } ?: return null
    if (rec.ref == t.ref) return Fit(1.0, 0.0, 0.0)
    val guess = t.duration?.takeIf { speedEdit(t.title) }?.let { d -> ((d - if ("reverb" in plainText(t.title).lowercase()) 2.5 else 0.0) / l.length).coerceIn(0.65, 1.5) } ?: 1.0
    val recUrl = YouTube.audioUrl(rec.ref)
    val upUrl = YouTube.audioUrl(t.ref)
    val ref = onsets(recUrl, YouTube.headersFor(recUrl), WINDOW) ?: return null
    // the upload may open with up to a minute of something else
    val up = onsets(upUrl, YouTube.headersFor(upUrl), WINDOW * guess + 60) ?: return null
    val ratios = if (guess == 1.0) listOf(1.0) else (-6..6).map { guess * (1 + it * 0.004) }
    return bestFit(ref, up, ratios)?.let { (ratio, lag) -> Fit(ratio, lag.toDouble() / FPS, lag.toDouble() / FPS + WINDOW * ratio) }
}

/** The stretch and shift (in frames) at which the upload's onsets match the recording's best, if clearly. */
fun bestFit(ref: FloatArray, up: FloatArray, ratios: List<Double>): Pair<Double, Int>? {
    val (r, found) = ratios.mapNotNull { r -> bestLag(stretch(ref, r), up, -10 * FPS, 60 * FPS)?.let { r to it } }.maxByOrNull { it.second.second } ?: return null
    val (lag, score, away) = found
    // a real match stands well above every other shift; music that repeats every bar gives several near-equal peaks
    return if (score >= MIN_SCORE && score - away >= MIN_MARGIN) r to lag else null
}

/** The shift (in frames, positive: the upload starts later) where the two correlate best, its correlation and the
 *  best correlation more than half a second away from it. */
fun bestLag(ref: FloatArray, up: FloatArray, minLag: Int, maxLag: Int): Triple<Int, Double, Double>? {
    val scores = DoubleArray(maxLag - minLag + 1) { Double.NaN }
    for (lag in minLag..maxLag) {
        val from = max(0, -lag)
        val to = min(ref.size, up.size - lag)
        if (to - from < 20 * FPS) continue
        var sx = 0.0; var sy = 0.0; var sxx = 0.0; var syy = 0.0; var sxy = 0.0
        for (i in from until to) {
            val x = ref[i].toDouble(); val y = up[i + lag].toDouble()
            sx += x; sy += y; sxx += x * x; syy += y * y; sxy += x * y
        }
        val n = (to - from).toDouble()
        val den = sqrt((sxx - sx * sx / n) * (syy - sy * sy / n))
        if (den > 0) scores[lag - minLag] = (sxy - sx * sy / n) / den
    }
    val at = scores.indices.filter { !scores[it].isNaN() }.maxByOrNull { scores[it] } ?: return null
    val away = scores.indices.filter { !scores[it].isNaN() && abs(it - at) > FPS / 2 }.maxOfOrNull { scores[it] } ?: 0.0
    return Triple(at + minLag, scores[at], away)
}

/** The frames as they'd be at `ratio` times the length (slowed: longer). */
fun stretch(env: FloatArray, ratio: Double): FloatArray {
    if (ratio == 1.0) return env
    return FloatArray((env.size * ratio).toInt()) { i ->
        val x = i / ratio
        val a = x.toInt().coerceAtMost(env.size - 1)
        val b = (a + 1).coerceAtMost(env.size - 1)
        val f = (x - a).toFloat()
        env[a] * (1 - f) + env[b] * f
    }
}

/** Onset strength (how much louder each 20 ms is than the one before) of the first `secs` seconds of an audio
 *  address, decoded on the phone; null if it can't be read. */
fun onsets(url: String, headers: Map<String, String>, secs: Double): FloatArray? {
    val ex = MediaExtractor()
    var codec: MediaCodec? = null
    try {
        ex.setDataSource(url, headers)
        val track = (0 until ex.trackCount).firstOrNull { ex.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true } ?: return null
        ex.selectTrack(track)
        val fmt = ex.getTrackFormat(track)
        val dec = MediaCodec.createDecoderByType(fmt.getString(MediaFormat.KEY_MIME)!!)
        codec = dec
        dec.configure(fmt, null, null, 0)
        dec.start()
        var rate = fmt.getInteger(MediaFormat.KEY_SAMPLE_RATE)
        var channels = fmt.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
        var float = false
        val energy = ArrayList<Float>()
        var acc = 0.0
        var count = 0
        val limitUs = (secs * 1e6).toLong()
        val info = MediaCodec.BufferInfo()
        var inputDone = false
        while (true) {
            if (!inputDone) {
                val i = dec.dequeueInputBuffer(10_000)
                if (i >= 0) {
                    val size = ex.readSampleData(dec.getInputBuffer(i)!!, 0)
                    if (size < 0 || ex.sampleTime > limitUs) { dec.queueInputBuffer(i, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM); inputDone = true }
                    else { dec.queueInputBuffer(i, 0, size, ex.sampleTime, 0); ex.advance() }
                }
            }
            val o = dec.dequeueOutputBuffer(info, 10_000)
            if (o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                val f = dec.outputFormat
                rate = f.getInteger(MediaFormat.KEY_SAMPLE_RATE)
                channels = f.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                float = f.containsKey(MediaFormat.KEY_PCM_ENCODING) && f.getInteger(MediaFormat.KEY_PCM_ENCODING) == AudioFormat.ENCODING_PCM_FLOAT
            } else if (o >= 0) {
                val buf = dec.getOutputBuffer(o)!!.order(ByteOrder.nativeOrder())
                buf.position(info.offset); buf.limit(info.offset + info.size)
                val hop = max(rate / FPS, 1)
                if (float) {
                    val s = buf.asFloatBuffer()
                    while (s.remaining() >= channels) {
                        var m = 0.0
                        repeat(channels) { m += s.get() }
                        m /= channels; acc += m * m
                        if (++count == hop) { energy += log10(acc / hop + 1e-10).toFloat(); acc = 0.0; count = 0 }
                    }
                } else {
                    val s = buf.asShortBuffer()
                    while (s.remaining() >= channels) {
                        var m = 0.0
                        repeat(channels) { m += s.get() / 32768.0 }
                        m /= channels; acc += m * m
                        if (++count == hop) { energy += log10(acc / hop + 1e-10).toFloat(); acc = 0.0; count = 0 }
                    }
                }
                dec.releaseOutputBuffer(o, false)
                if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
            }
        }
        if (energy.size < 20 * FPS) return null
        return FloatArray(energy.size) { i -> if (i == 0) 0f else max(0f, energy[i] - energy[i - 1]) }
    } catch (_: Exception) {
        return null
    } finally {
        runCatching { codec?.stop() }
        runCatching { codec?.release() }
        ex.release()
    }
}
