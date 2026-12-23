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
/** Real matches score 0.35 and up, other songs under 0.1. */
private const val MIN_SCORE = 0.2
/** How many of the recording's four parts must line up on their own. */
private const val MIN_PARTS = 3

/** Lyric time in the upload = time in the recording × `ratio` + `offset`; the upload's own parts without music
 *  after `until` seconds still count separately. */
@Serializable
data class Fit(val ratio: Double, val offset: Double, val until: Double)

/** Where the lyrics fall in this upload, worked out once per video and kept in the cache folder; null when no
 *  recording of the right length turns up or the two don't line up clearly. */
fun lyricFit(cache: File, t: Track, l: Lyrics): Fit? {
    val file = File(cache, "lyric-fit-2.json") // the first one kept coarser fits, and gave up on songs this one can match
    val saved = runCatching { Library.json.decodeFromString<Map<String, Fit?>>(file.readText()) }.getOrDefault(emptyMap()).toMutableMap()
    // the same upload, matched to a recording of another length, is another match
    val key = "${t.ref}@${l.length.toInt()}"
    if (key in saved) return saved[key]
    val fit = runCatching { measureFit(t, l) }.getOrElse { return null } // a network failure is tried again next time
    saved[key] = fit
    runCatching { file.parentFile?.mkdirs(); file.writeText(Library.json.encodeToString(saved)) }
    return fit
}

private fun measureFit(t: Track, l: Lyrics): Fit? {
    if (l.length <= 0) return null
    // the recording: the song on YouTube Music whose length is the lyrics' length
    fun List<Track>.recording() = filter { it.duration != null && abs(it.duration - l.length) <= 2 && !speedEdit(it.title) }.minByOrNull { abs(it.duration!! - l.length) }
    // not every album version is on YouTube Music everywhere: any upload as long that isn't an edit itself, then
    val rec = YouTube.songSearch("${l.artist} ${l.title}", 6).recording() ?: YouTube.search("${l.artist} ${l.title} audio", 10).recording() ?: return null
    if (rec.ref == t.ref) return Fit(1.0, 0.0, 0.0)
    // a speed edit's length says roughly how fast it runs; reverb ringing on at the end makes it a little less
    val guess = t.duration?.takeIf { speedEdit(t.title) }?.let { (it / l.length).coerceIn(0.65, 1.8) }
    val recUrl = YouTube.audioUrl(rec.ref)
    val upUrl = YouTube.audioUrl(t.ref)
    val ref = onsets(recUrl, YouTube.headersFor(recUrl), WINDOW)
    // a video may open with up to a minute of something else; an edit starts about when the song does
    val up = onsets(upUrl, YouTube.headersFor(upUrl), if (guess == null) WINDOW + 60 else WINDOW * guess * 1.05 + 20)
    return bestFit(ref, up, guess)?.let { (ratio, lag) -> Fit(ratio, lag.toDouble() / FPS, lag.toDouble() / FPS + WINDOW * ratio) }
}

/** The stretch and shift (in frames) at which the upload's onsets match the recording's, if they clearly do. Without a
 *  `guess` at the speed only the shift is looked for; with one, every speed around it: half a percent off is a second
 *  by the end of a song. */
fun bestFit(ref: FloatArray, up: FloatArray, guess: Double?): Pair<Double, Int>? {
    val r = sharpen(ref)
    val u = sharpen(up)
    fun best(ratios: List<Double>, from: Int, to: Int) = ratios.mapNotNull { x -> bestLag(stretch(r, x), u, from, to)?.let { (lag, score) -> Triple(x, lag, score) } }.maxByOrNull { it.third }
    val (ratio, lag, score) = if (guess == null) best(listOf(1.0), -10 * FPS, 60 * FPS) ?: return null else {
        val near = best((0..40).map { guess * 0.93 + it * 0.0025 }, -10 * FPS, 20 * FPS) ?: return null
        best((-5..5).map { near.first + it * 0.0005 }, near.second - FPS, near.second + FPS) ?: return null
    }
    if (score < MIN_SCORE) return null
    // music that repeats every bar can match one bar off; then its parts don't agree on where they are
    val whole = stretch(r, ratio)
    val part = whole.size / 4
    val agree = (0 until 4).count { k ->
        val seg = whole.copyOfRange(k * part, (k + 1) * part)
        val at = k * part + lag
        bestLag(seg, u, at - 3 * FPS / 2, at + 3 * FPS / 2, part * 3 / 4)?.let { abs(it.first - at) <= FPS / 10 } == true
    }
    return if (agree >= MIN_PARTS) ratio to lag else null
}

/** Onsets against their own half second: a loud passage or reverb's long tails no longer outweigh the beats. */
private fun sharpen(env: FloatArray): FloatArray {
    val e = FloatArray(env.size) { sqrt(env[it]) }
    val sum = DoubleArray(e.size + 1)
    for (i in e.indices) sum[i + 1] = sum[i] + e[i]
    val half = FPS / 4
    return FloatArray(e.size) { i -> (e[i] - (sum[min(i + half + 1, e.size)] - sum[max(i - half, 0)]) / (2 * half + 1)).toFloat() }
}

/** The shift (in frames, positive: the upload starts later) where the two correlate best, and that correlation. */
fun bestLag(ref: FloatArray, up: FloatArray, minLag: Int, maxLag: Int, overlap: Int = 20 * FPS): Pair<Int, Double>? {
    var best: Pair<Int, Double>? = null
    for (lag in minLag..maxLag) {
        val from = max(0, -lag)
        val to = min(ref.size, up.size - lag)
        if (to - from < overlap) continue
        var xx = 0f; var yy = 0f; var xy = 0f
        for (i in from until to) {
            val x = ref[i]; val y = up[i + lag]
            xx += x * x; yy += y * y; xy += x * y
        }
        val den = sqrt(xx.toDouble() * yy)
        if (den > 0 && (best == null || xy / den > best.second)) best = lag to xy / den
    }
    return best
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
 *  address, decoded on the phone. Throws when it can't be read or is too short, so the caller doesn't keep a
 *  failed read as "no match". */
fun onsets(url: String, headers: Map<String, String>, secs: Double): FloatArray {
    val ex = MediaExtractor()
    var codec: MediaCodec? = null
    try {
        ex.setDataSource(url, headers)
        val track = (0 until ex.trackCount).firstOrNull { ex.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true } ?: error("no audio")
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
        if (energy.size < 20 * FPS) error("too short to line up")
        return FloatArray(energy.size) { i -> if (i == 0) 0f else max(0f, energy[i] - energy[i - 1]) }
    } finally {
        runCatching { codec?.stop() }
        runCatching { codec?.release() }
        ex.release()
    }
}
