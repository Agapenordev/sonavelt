// The equalizer: ten bands and a correction for the headphones you listen through (measured by others, collected by
// AutoEq), run on the samples as they're played. Port of eq.rs, except that corrections go with the pair that's connected.
package app.sonavelt

import android.content.Context
import android.media.AudioDeviceInfo
import android.os.Build
import androidx.annotation.OptIn
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitTouchSlopOrCancellation
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.text.drawText
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.ln
import kotlin.math.log10
import kotlin.math.pow
import kotlin.math.round
import kotlin.math.sin
import kotlin.math.sqrt
import kotlinx.coroutines.delay
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

val BANDS = listOf(31f, 62f, 125f, 250f, 500f, 1000f, 2000f, 4000f, 8000f, 16000f)
/** How far a band goes, in dB. */
const val EQ_MOST = 12f
val FLAT = List(10) { 0f }

val PRESETS = listOf(
    "Flat" to FLAT,
    "Bass" to listOf(5f, 6f, 4.5f, 2f, 0f, 0f, 0f, 0f, 0f, 0f),
    "Deep bass" to listOf(8f, 6f, 2f, -1f, -1f, 0f, 0f, 0f, 0f, 0f),
    "Vocal" to listOf(-2f, -2f, -2f, -2.5f, 0f, 2f, 4f, 3f, 0.5f, 0f),
    "Bright" to listOf(0f, 0f, 0f, 0f, 0f, 0f, 1f, 2.5f, 4.5f, 5f),
    "Warm" to listOf(2f, 2.5f, 2.5f, 1.5f, 0.5f, 0f, -1f, -2f, -2.5f, -3f),
    "Lively" to listOf(4.5f, 4f, 2f, -0.5f, -2f, -1.5f, 0.5f, 2.5f, 4f, 4.5f),
    "Late night" to listOf(-6f, -5f, -3f, -1f, 0f, 1f, 1.5f, 0.5f, -1f, -2f),
)

@Serializable enum class Shape { Peak, Low, High }

@Serializable
data class EqFilter(val shape: Shape, val hz: Float, val db: Float, val q: Float) {
    /** b0, b1, b2, a1, a2, from Robert Bristow-Johnson's Audio EQ Cookbook. */
    fun coefficients(rate: Double): DoubleArray {
        if (hz >= rate * 0.49 || db == 0f) return doubleArrayOf(1.0, 0.0, 0.0, 0.0, 0.0)
        val a = 10.0.pow(db / 40.0)
        val w = 2 * Math.PI * hz / rate
        val alpha = sin(w) / (2 * q)
        val c = cos(w)
        val slope = 2 * sqrt(a) * alpha
        // a high shelf is a low one with the cosine turned around
        val s = if (shape == Shape.High) -1.0 else 1.0
        val up = a + 1
        val down = (a - 1) * s
        val (b, d) = if (shape == Shape.Peak) doubleArrayOf(1 + alpha * a, -2 * c, 1 - alpha * a) to doubleArrayOf(1 + alpha / a, -2 * c, 1 - alpha / a)
        else doubleArrayOf(a * (up - down * c + slope), 2 * a * s * (a - 1 - up * c * s), a * (up - down * c - slope)) to
            doubleArrayOf(up + down * c + slope, -2 * s * (a - 1 + up * c * s), up + down * c - slope)
        return doubleArrayOf(b[0] / d[0], b[1] / d[0], b[2] / d[0], d[1] / d[0], d[2] / d[0])
    }

    /** How much louder `at` gets, in dB. */
    fun gain(at: Float): Float {
        val (b0, b1, b2, a1, a2) = coefficients(RATE)
        val w = 2 * Math.PI * at / RATE
        fun power(c0: Double, c1: Double, c2: Double): Double {
            val re = c0 + c1 * cos(w) + c2 * cos(2 * w)
            val im = c1 * sin(w) + c2 * sin(2 * w)
            return re * re + im * im
        }
        return (10 * log10(power(b0, b1, b2) / power(1.0, a1, a2))).toFloat()
    }
}

/** What evens out a pair of headphones. */
@Serializable
data class Headphones(val name: String, val by: String, val filters: List<EqFilter>)

/** The rate curves are drawn for. */
private const val RATE = 48000.0

fun total(filters: List<EqFilter>, hz: Float) = filters.fold(0f) { sum, f -> sum + f.gain(hz) }

/** Filters whose sum goes through every band's gain. Neighbours reach into each other, so left alone, bands raised
 *  together would come out higher than they're set. */
fun through(gains: List<Float>): List<EqFilter> {
    var filters = BANDS.mapIndexed { i, hz -> EqFilter(Shape.Peak, hz, gains[i], 1.2f) }
    repeat(12) {
        val off = BANDS.mapIndexed { i, hz -> gains[i] - total(filters, hz) }
        filters = filters.mapIndexed { i, f -> f.copy(db = (f.db + off[i] * 0.8f).coerceIn(-24f, 24f)) }
    }
    return filters
}

// the ten bands sit evenly between these, each in the middle of its tenth
private const val LOW = 22f
private const val HIGH = 22000f

/** Frequencies from `LOW` to `HIGH`, evenly apart to the ear. */
private fun sweep(n: Int) = List(n) { LOW * (HIGH / LOW).pow(it / (n - 1f)) }
private fun placeOf(hz: Float) = ln(hz / LOW) / ln(HIGH / LOW)

/** How much louder music sounds with these, in dB. Most of it is below 1 kHz, and the ear hears little of the deepest. */
fun louder(filters: List<EqFilter>): Float {
    var with = 0.0
    var without = 0.0
    for (hz in sweep(96)) {
        val much = 10.0.pow(if (hz < 80) 1.2 * ln(hz / 80) / ln(2f) else -0.25 * maxOf(ln(hz / 1000) / ln(2f), 0f))
        without += much
        with += much * 10.0.pow(total(filters, hz) / 10.0)
    }
    return (10 * log10(with / without)).toFloat()
}

private const val MAX = 26
private const val CHANNELS = 8

/** Everything done to the sound. `volume` keeps the music as loud as it was: a curve is chosen for how it sounds, not
 *  for being louder or quieter. */
class Chain(val filters: List<EqFilter>, val volume: Double)

object Sound {
    /** What everything that plays goes through; the players take a change over by themselves. */
    @Volatile var wanted = Chain(emptyList(), 1.0)
        private set

    /** `bare`: as it was, to compare the two. */
    fun apply(s: Settings, output: String?, bare: Boolean = false) =
        play(if (bare || !s.equalizes) emptyList() else through(s.gains).filter { it.db != 0f } + s.headphones[output]?.filters.orEmpty())

    fun play(filters: List<EqFilter>) {
        val list = filters.take(MAX)
        wanted = Chain(list, 10.0.pow(-louder(list) / 20.0))
    }
}

/** Turns the loudest peaks down for a moment where the curve takes them past what can be played. The sound waits two
 *  milliseconds in it, so it's already turned down when a peak comes out. */
class Limiter(rate: Int, channels: Int, private val most: Double) {
    private val len = maxOf(rate / 500, 1)
    private val waiting = Array(len) { DoubleArray(channels) }
    /** How far each waiting frame has to be turned down, kept as low until it has left */
    private val needs = DoubleArray(len) { 1.0 }
    private var sum = len.toDouble()
    private var need = 1.0
    private var hold = 0
    private var at = 0
    private val release = 1 - kotlin.math.exp(-1 / (0.12 * rate))
    /** The frames in it. */
    var held = 0
        private set

    /** Puts the frame that went in two milliseconds ago in place of this one; false while there is none yet. */
    fun next(frame: DoubleArray): Boolean {
        val peak = frame.maxOf { abs(it) }
        val now = if (peak > most) most / peak else 1.0
        if (now <= need) { need = now; hold = len }
        else if (hold > 0) hold--
        else need = minOf(need + (1 - need) * release, now).let { if (it > 0.9999) 1.0 else it }
        sum += need - needs[at]
        needs[at] = need
        val old = waiting[at]
        for (c in frame.indices) { val v = frame[c]; frame[c] = old[c]; old[c] = v }
        at = (at + 1) % len
        // what adding and taking away leaves behind
        if (at == 0) sum = needs.sum()
        val gain = sum / len
        if (gain < 1) for (c in frame.indices) frame[c] = (frame[c] * gain).coerceIn(-most, most)
        if (held < len) { held++; return false }
        return true
    }

    /** Takes out what still waits, first in first out. */
    fun rest(take: (DoubleArray) -> Unit) {
        for (i in 0 until held) take(waiting[(at - held + i + 2 * len) % len].also { f -> for (c in f.indices) f[c] = f[c].coerceIn(-most, most) })
        held = 0
        at = 0
        need = 1.0
        hold = 0
        needs.fill(1.0)
        sum = len.toDouble()
    }
}

/** The equalizer of one stream, sample by sample: never allocates while it plays, except to take over a change. */
class Voice(private val rate: Int, first: Chain) {
    private class Run(chain: Chain, rate: Int) {
        val n = chain.filters.size
        val by = Array(n) { chain.filters[it].coefficients(rate.toDouble()) }
        val kept = Array(n) { DoubleArray(CHANNELS * 2) }
        val volume = chain.volume

        fun sample(c: Int, v: Double): Double {
            var x = v * volume
            for (i in 0 until n) {
                val b = by[i]
                val k = kept[i]
                val out = b[0] * x + k[c * 2]
                k[c * 2] = b[1] * x - b[3] * out + k[c * 2 + 1]
                k[c * 2 + 1] = b[2] * x - b[4] * out
                x = out
            }
            return x
        }
    }

    private var chain = first
    private var now = Run(first, rate)
    /** What it was a moment ago, and the frames left of going over to the new one: a sudden change would click. */
    private var before = now
    private var fade = 0
    private val over = rate / 40

    /** Nothing to do: the samples can go through as they are. */
    val idle get() = fade == 0 && now.n == 0 && now.volume == 1.0

    /** Before each block: takes over a change, once the last one is through. */
    fun listen(wanted: Chain) {
        // what's left after the sound stopped shrinks to numbers processors are slow with
        for (k in now.kept) for (i in k.indices) if (abs(k[i]) < 1e-20) k[i] = 0.0
        if (fade > 0 || wanted === chain) return
        before = now
        now = Run(wanted, rate).also { new -> if (new.n == before.n) before.kept.forEachIndexed { i, k -> k.copyInto(new.kept[i]) } }
        chain = wanted
        fade = over
    }

    fun sample(c: Int, v: Double): Double {
        if (c >= CHANNELS) return v
        val new = now.sample(c, v)
        return if (fade == 0) new else new + (before.sample(c, v) - new) * fade / over
    }

    /** After each frame. */
    fun step() { if (fade > 0) fade-- }
}

/** The equalizer on a player's way to the speaker. */
@OptIn(UnstableApi::class)
class EqProcessor : BaseAudioProcessor() {
    private var voice: Voice? = null
    private var limiter: Limiter? = null
    private var frame = DoubleArray(0)
    private val floats get() = inputAudioFormat.encoding == C.ENCODING_PCM_FLOAT

    override fun onConfigure(format: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat =
        if (format.encoding == C.ENCODING_PCM_16BIT || format.encoding == C.ENCODING_PCM_FLOAT) format else AudioProcessor.AudioFormat.NOT_SET

    override fun onFlush(metadata: AudioProcessor.StreamMetadata) {
        val rate = inputAudioFormat.sampleRate
        voice = if (rate > 0) Voice(rate, Sound.wanted) else null
        frame = DoubleArray(maxOf(inputAudioFormat.channelCount, 0))
        limiter = if (rate > 0) Limiter(rate, frame.size, if (floats) 0.99 else 0.99 * 32767) else null
    }

    private fun ByteBuffer.write(f: DoubleArray) {
        for (v in f) if (floats) putFloat(v.toFloat()) else putShort(Math.round(v).coerceIn(-32768, 32767).toInt().toShort())
    }

    override fun queueInput(input: ByteBuffer) {
        if (!input.hasRemaining()) return
        val v = voice
        val l = limiter
        // what waited comes out too, before what goes through as it is
        val out = replaceOutputBuffer(input.remaining() + (l?.held ?: 0) * inputAudioFormat.bytesPerFrame)
        v?.listen(Sound.wanted)
        if (v == null || l == null || v.idle) {
            l?.rest { out.write(it) }
            out.put(input)
        } else {
            while (input.remaining() >= inputAudioFormat.bytesPerFrame) {
                for (c in frame.indices) frame[c] = v.sample(c, if (floats) input.float.toDouble() else input.short.toDouble())
                v.step()
                if (l.next(frame)) out.write(frame)
            }
        }
        out.flip()
    }

    override fun onQueueEndOfStream() {
        val l = limiter?.takeIf { it.held > 0 } ?: return
        val out = replaceOutputBuffer(l.held * inputAudioFormat.bytesPerFrame)
        l.rest { out.write(it) }
        out.flip()
    }
}

// ---------- headphones ----------

private const val AUTOEQ = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results/"

/** Headphones AutoEq knows, with the folder their measurement is in. */
data class HeadphoneModel(val name: String, val path: String) {
    /** Who measured them. */
    val by get() = path.substringBefore('/').replace("%20", " ")
}

/** The lines "- [Sony WH-1000XM4](./oratory1990/over-ear/Sony%20WH-1000XM4)", names and folders with brackets of their own among them. */
fun headphoneModels(list: String): List<HeadphoneModel> = list.lineSequence().map { it.trim() }.filter { it.startsWith("- [") && it.endsWith(")") && "](./" in it }
    .map { HeadphoneModel(it.substring(3).substringBefore("](./"), it.substringAfter("](./").dropLast(1)) }.toList()

/** "Filter 1: ON LSC Fc 105 Hz Gain -4.2 dB Q 0.70", as Equalizer APO and AutoEq write them. */
fun parametric(text: String): List<EqFilter> = text.lines().mapNotNull { line ->
    val words = line.trim().split(Regex("\\s+"))
    fun after(key: String) = words.indexOf(key).takeIf { it >= 0 }?.let { words.getOrNull(it + 1)?.toFloatOrNull() }?.takeIf { it.isFinite() }
    val shape = when (words.indexOf("ON").takeIf { it >= 0 }?.let { words.getOrNull(it + 1) }) {
        "PK" -> Shape.Peak
        "LSC", "LS" -> Shape.Low
        "HSC", "HS" -> Shape.High
        else -> return@mapNotNull null
    }
    EqFilter(shape, (after("Fc") ?: return@mapNotNull null).coerceIn(10f, 24000f), (after("Gain") ?: return@mapNotNull null).coerceIn(-24f, 24f), (after("Q") ?: return@mapNotNull null).coerceIn(0.1f, 20f))
}.take(MAX - BANDS.size)

private fun fromAutoEq(path: String): String = fetchBytes(AUTOEQ + path, 15_000)?.decodeToString() ?: throw IOException("Couldn't reach GitHub")

/** Every pair of headphones, from last month's copy of the list when there is one. */
fun allHeadphones(cacheDir: File): List<HeadphoneModel> {
    val file = File(cacheDir, "headphones.md")
    fun kept() = runCatching { headphoneModels(file.readText()) }.getOrNull()?.takeIf { it.isNotEmpty() }
    if (System.currentTimeMillis() - file.lastModified() < 30 * 86_400_000L) kept()?.let { return it }
    val text = runCatching { fromAutoEq("README.md") }.getOrElse { e -> return kept() ?: throw e }
    val all = headphoneModels(text).ifEmpty { return kept() ?: throw IOException("AutoEq's list couldn't be read") }
    runCatching { file.writeText(text) }
    return all
}

fun correction(m: HeadphoneModel): Headphones =
    Headphones(m.name, m.by, parametric(fromAutoEq("${m.path}/${m.path.substringAfterLast('/')}%20ParametricEQ.txt")).ifEmpty { throw IOException("Couldn't read this profile") })

/** The ones with every word of `q`, those that begin with it first. */
fun findHeadphones(all: List<HeadphoneModel>, q: String): List<HeadphoneModel> {
    fun plain(s: String) = s.lowercase().replace("-", "").replace("_", "")
    val words = plain(q).split(Regex("\\s+")).filter { it.isNotEmpty() }
    if (words.isEmpty()) return emptyList()
    return all.mapNotNull { m -> plain(m.name).takeIf { n -> words.all { it in n } }?.let { it to m } }
        .sortedWith(compareBy({ (n, _) -> n.split(' ').none { it.startsWith(words[0]) } }, { it.first.length })).map { it.second }
}

/** What a pair may be by the name it connects with: "LE_WH-1000XM4", or "Sam's AirPods Pro" without whose they are. */
fun guessHeadphones(all: List<HeadphoneModel>, name: String): List<HeadphoneModel> {
    val words = name.removePrefix("LE_").removePrefix("LE-").split(' ').filter { it.isNotBlank() }
    return words.indices.map { words.drop(it).joinToString(" ") }.filter { it.length >= 4 }.firstNotNullOfOrNull { findHeadphones(all, it).ifEmpty { null } }.orEmpty()
}

/** What you listen through, by the name it connects with; null for the phone's own speaker. */
fun listeningThrough(devices: Array<AudioDeviceInfo>): String? {
    fun named(vararg types: Int) = devices.firstOrNull { it.type in types }?.let { d -> d.productName?.toString()?.trim().orEmpty().takeIf { it != Build.MODEL }.orEmpty() }
    // the newest kinds have no constants before Android 12, only these numbers
    named(AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, 26 /* BLE headset */, 27 /* BLE speaker */, 23 /* hearing aid */)?.let { return it.ifEmpty { "Bluetooth headphones" } }
    named(AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_USB_DEVICE)?.let { return it.ifEmpty { "USB headphones" } }
    // the socket doesn't know what's in it
    return named(AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_WIRED_HEADSET)?.let { "Wired headphones" }
}

// ---------- its page ----------

private const val BARS = 40

/** How loud each of `n` frequencies is in what was just played, 0 to 1. */
private fun spectrum(samples: FloatArray, rate: Int, n: Int): FloatArray {
    if (rate <= 0) return FloatArray(n)
    val len = samples.size
    val window = FloatArray(len) { samples[it] * (0.5f - 0.5f * cos(2 * Math.PI.toFloat() * it / len)) }
    return FloatArray(n) { i ->
        val hz = LOW * (HIGH / LOW).pow(i / (n - 1f))
        // Goertzel: one frequency at a time, which is all a few dozen bars need
        val c = 2 * cos(2 * Math.PI.toFloat() * hz / rate)
        var a = 0f
        var b = 0f
        for (s in window) { val t = s + c * a - b; b = a; a = t }
        val power = sqrt(maxOf(a * a + b * b - c * a * b, 0f)) * 4 / len
        // music gets quieter towards the top; tilted, it fills the picture evenly
        ((20 * log10(maxOf(power, 1e-6f)) + 3 * ln(hz / 1000) / ln(2f) + 60) / 60).coerceIn(0f, 1f)
    }
}

private fun shortHz(hz: Float) = if (hz >= 1000) "${(hz / 1000).toInt()}k" else "${hz.toInt()}"

/** Halves of a decibel, and an easy way back to none. */
fun snapped(db: Float) = (round(db * 2) / 2).let { if (abs(it) < 0.75f) 0f else it.coerceIn(-EQ_MOST, EQ_MOST) }

/** A finger went from one band to another: the bands between them follow its line. */
fun drawn(gains: List<Float>, from: Pair<Int, Float>, to: Pair<Int, Float>): List<Float> = gains.mapIndexed { i, g ->
    when {
        i == to.first -> snapped(to.second)
        i in minOf(from.first, to.first)..maxOf(from.first, to.first) && i != from.first -> snapped(from.second + (to.second - from.second) * (i - from.first) / (to.first - from.first))
        else -> g
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun EqualizerPage(app: AppState) {
    val s = app.lib.settings
    var bare by remember { mutableStateOf(false) }
    // another output has its own curve, so the questions asked about the last one end
    var ear by remember(app.output) { mutableStateOf<Ear?>(null) }
    LaunchedEffect(bare, app.output) { if (ear == null) Sound.apply(app.lib.settings, app.output, bare) }
    DisposableEffect(Unit) { onDispose { Sound.apply(app.lib.settings, app.output) } }
    ear?.let { e -> return EarPage(app, e) { gains -> ear = null; if (gains != null) app.updateSettings { it.copy(eqCurve = gains, eqOn = true) }; Sound.apply(app.lib.settings, app.output) } }
    Page {
        item {
            Row(verticalAlignment = Alignment.Top) {
                Box(Modifier.weight(1f)) { Header("Equalizer") }
                if (s.eqHeard(app.output)) Box(
                    Modifier.size(44.dp).clip(CircleShape).background(white(if (bare) 40 else 0)).pointerInput(Unit) { detectTapGestures(onPress = { bare = true; tryAwaitRelease(); bare = false }) }
                        .semantics { contentDescription = "Hold to hear it without" },
                    contentAlignment = Alignment.Center,
                ) { Icon(Ic.EAR, 20, if (bare) TEXT else TEXT2) }
                Box(Modifier.padding(start = 8.dp, top = 8.dp)) { Toggle(s.equalizes) { app.updateSettings { it.copy(eqOn = !it.equalizes) } } }
            }
            Graph(app, bare)
            Spacer(Modifier.height(16.dp))
            Presets(app)
            Spacer(Modifier.height(16.dp))
            Pill("Tune by ear", white(20), TEXT, Ic.EAR, Modifier.fillMaxWidth()) { if (app.playing) ear = Ear(System.nanoTime().toInt()) else app.toast("Play a song first") }
            T("Headphones", 22, TEXT, SemiBold, modifier = Modifier.padding(top = 28.dp, bottom = 12.dp))
            HeadphonePicker(app)
            Spacer(Modifier.height(40.dp))
        }
    }
}

/** The song that's playing, two ways: the better one decides where the curve goes next. `done` gets the curve, or null when given up. */
@Composable
private fun EarPage(app: AppState, ear: Ear, done: (List<Float>?) -> Unit) {
    var round by remember { mutableStateOf(0) }
    var second by remember { mutableStateOf(false) }
    val fix = app.lib.settings.headphones[app.output]?.filters.orEmpty()
    LaunchedEffect(round, second) { Sound.play(through(ear.heard(second)) + fix) }
    androidx.activity.compose.BackHandler { done(null) }
    fun choose(better: Boolean?) {
        val gains = ear.choose(better)
        if (gains != null) done(gains) else { second = false; round = ear.round }
    }
    Page {
        item {
            Header("Which one sounds better?")
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.padding(top = 8.dp, bottom = 20.dp)) {
                for ((label, is2) in listOf("A" to false, "B" to true)) {
                    val here = second == is2
                    Box(
                        Modifier.weight(1f).height(200.dp).clip(RoundedCornerShape(14.dp)).background(white(if (here) 28 else 10))
                            .border(2.dp, if (here) app.accent else androidx.compose.ui.graphics.Color.Transparent, RoundedCornerShape(14.dp)).tap { second = is2 }.semantics { selected = here },
                        contentAlignment = Alignment.Center,
                    ) {
                        T(label, 56, if (here) TEXT else TEXT2, SemiBold)
                        if (here) EqMark(app, Modifier.align(Alignment.BottomCenter).padding(bottom = 20.dp))
                    }
                }
            }
            Pill(if (second) "B is better" else "A is better", TEXT, INK, modifier = Modifier.fillMaxWidth()) { choose(second) }
            Spacer(Modifier.height(10.dp))
            Pill("No difference", white(20), TEXT, modifier = Modifier.fillMaxWidth()) { choose(null) }
            Row(Modifier.fillMaxWidth().padding(vertical = 24.dp), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)) {
                repeat(EAR_ROUNDS) { n -> Box(Modifier.size(6.dp).clip(CircleShape).background(if (n <= round) TEXT else white(50))) }
            }
        }
    }
}

@Composable
private fun Graph(app: AppState, bare: Boolean) {
    val s = app.lib.settings
    val gains = s.gains
    val on = s.equalizes && !bare
    val color = if (on) app.accent else MUTED
    /** The band under the finger. */
    var held by remember { mutableStateOf<Int?>(null) }
    fun set(g: List<Float>) = app.updateSettings { it.copy(eqCurve = g, eqOn = true) }
    val now by rememberUpdatedState(gains)
    val bars by produceState(FloatArray(BARS)) {
        while (true) {
            delay(33)
            val scope = app.scopeHeard()
            val heard = if (scope == null) FloatArray(BARS) else withContext(Dispatchers.Default) { spectrum(scope.samples(), scope.rate, BARS) }
            // falling slower than they rise
            if (heard.any { it > 0f } || value.any { it > 0.01f }) value = FloatArray(BARS) { value[it] + (heard[it] - value[it]) * if (heard[it] > value[it]) 0.7f else 0.22f }
        }
    }
    val curve = remember(gains) { through(gains).let { f -> sweep(120).map { total(f, it) } } }
    val extra = s.headphones[app.output]
    val correction = remember(extra) { extra?.let { h -> sweep(120).map { total(h.filters, it) } } }
    val write = rememberTextMeasurer()
    Box(Modifier.fillMaxWidth().height(264.dp).clip(RoundedCornerShape(14.dp)).background(white(10))) {
        Canvas(
            Modifier.fillMaxSize().pointerInput(Unit) {
                val foot = 28.dp.toPx()
                fun at(p: Offset): Pair<Int, Float> = (p.x / size.width * 10).toInt().coerceIn(0, 9) to (0.5f - (p.y - PAD * density) / (size.height - foot - PAD * density)) * 2 * (EQ_MOST + 2)
                awaitEachGesture {
                    val down = awaitFirstDown()
                    var last = at(down.position)
                    val moved = awaitTouchSlopOrCancellation(down.id) { c, _ -> c.consume() }
                    fun go(to: Pair<Int, Float>) { set(drawn(now, last, to)); last = to; held = to.first }
                    if (moved != null) {
                        go(at(moved.position))
                        drag(moved.id) { it.consume(); go(at(it.position)) }
                    } else if (currentEvent.changes.all { !it.pressed && !it.isConsumed }) go(last)
                    held = null
                }
            },
        ) {
            val foot = 28.dp.toPx()
            val top = PAD * density
            val tall = size.height - foot - top
            fun y(db: Float) = top + tall * (0.5f - db.coerceIn(-EQ_MOST - 2, EQ_MOST + 2) / (EQ_MOST + 2) / 2)
            fun line(points: List<Float>) = Path().apply { points.forEachIndexed { i, db -> val x = size.width * i / (points.size - 1); if (i == 0) moveTo(x, y(db)) else lineTo(x, y(db)) } }
            fun text(s: String, x: Float, y: Float, color: androidx.compose.ui.graphics.Color, font: FontFamily = Mono, sp: Int = 10, middle: Boolean = true) {
                val m = write.measure(s, TextStyle(fontFamily = font, fontSize = sp.sp, color = color))
                drawText(m, topLeft = Offset((if (middle) x - m.size.width / 2 else x).coerceIn(2f, size.width - m.size.width - 2f), y - m.size.height / 2))
            }
            val step = size.width / BARS
            bars.forEachIndexed { i, b -> (b * tall * 0.8f).let { h -> drawRect(white(14), Offset(i * step + 1.dp.toPx(), top + tall - h), Size(step - 2.dp.toPx(), h)) } }
            for (db in listOf(-12f, -6f, 0f, 6f, 12f)) {
                drawLine(white(if (db == 0f) 34 else 12), Offset(0f, y(db)), Offset(size.width, y(db)), 1.dp.toPx())
                if (db != 0f) text("%+d".format(db.toInt()), 6.dp.toPx(), y(db) - 7.dp.toPx(), MUTED, middle = false)
            }
            val shape = line(curve)
            drawPath(Path().apply { addPath(shape); lineTo(size.width, y(0f)); lineTo(0f, y(0f)); close() }, color.copy(alpha = color.alpha * 0.16f))
            correction?.let { drawPath(line(it), if (on) TEXT2 else white(60), style = Stroke(1.5.dp.toPx(), pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 4.dp.toPx())))) }
            drawPath(shape, color, style = Stroke(2.5.dp.toPx()))
            BANDS.forEachIndexed { i, hz ->
                val at = Offset(size.width * placeOf(hz), y(gains[i]))
                val here = held == i
                if (here) drawLine(white(26), Offset(at.x, top), Offset(at.x, top + tall), 1.dp.toPx())
                drawCircle(MENU, (if (here) 9 else 6).dp.toPx(), at)
                drawCircle(if (on) TEXT else TEXT2, (if (here) 7 else 4.5f).toFloat().dp.toPx(), at)
                text(shortHz(hz), at.x, size.height - foot / 2, if (here) TEXT else MUTED)
                // over the finger, not under it
                if (here) text("%+.1f dB".format(gains[i]), at.x, (at.y - 36.dp.toPx()).coerceAtLeast(12.dp.toPx()), TEXT, SemiBold, 13)
            }
        }
        // for screen readers: each band is a slider of its own
        Row(Modifier.fillMaxSize()) {
            BANDS.forEachIndexed { i, hz ->
                Box(Modifier.weight(1f).fillMaxHeight().semantics {
                    contentDescription = "${shortHz(hz)} Hz"
                    progressBarRangeInfo = ProgressBarRangeInfo(gains[i], -EQ_MOST..EQ_MOST, 47)
                    setProgress { v -> set(now.toMutableList().also { it[i] = snapped(v) }); true }
                })
            }
        }
    }
}

/** Above the curve, in dp. */
private const val PAD = 12f

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Presets(app: AppState) {
    val s = app.lib.settings
    var naming by remember { mutableStateOf<String?>(null) }
    val all = PRESETS + s.eqSaved.toList()
    val known = all.any { it.second == s.gains }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp), itemVerticalAlignment = Alignment.CenterVertically) {
        for ((name, g) in all) {
            val here = s.equalizes && g == s.gains
            Chip(name, here) { naming = null; app.updateSettings { it.copy(eqCurve = g, eqOn = true) } }
            if (here && name in s.eqSaved) IconBtn(Ic.TRASH, size = 36.dp, iconSize = 17) { app.updateSettings { it.copy(eqSaved = it.eqSaved - name) } }
        }
        if (!known && naming == null) Chip("Save", false, Ic.PLUS) { naming = "" }
    }
    naming?.takeIf { !known }?.let { name ->
        fun save() { name.trim().takeIf { it.isNotEmpty() }?.let { n -> app.updateSettings { it.copy(eqSaved = it.eqSaved + (n to it.gains)) }; naming = null } }
        Input(name, "Name it", { naming = it.take(30) }, Modifier.fillMaxWidth().padding(top = 12.dp), 15, null, ImeAction.Done, action = { FieldAction("Save", app.accent, INK, ::save) }) { save() }
    }
}

@Composable
private fun HeadphonePicker(app: AppState) {
    val output = app.output ?: return T("Connect yours to even out their sound", 14, TEXT2)
    val picked = app.lib.settings.headphones[output]
    if (picked != null) {
        Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(white(10)).padding(start = 16.dp, end = 8.dp, top = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(Ic.HEADPHONES, 22, if (app.lib.settings.equalizes) app.accent else MUTED)
            Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
                T(picked.name, 16, TEXT, SemiBold)
                T("Measured by ${picked.by}, from AutoEq", 13, TEXT2)
            }
            IconBtn(Ic.X) { app.updateSettings { it.copy(headphones = it.headphones - output) } }
        }
        return
    }
    LaunchedEffect(output) { app.loadHeadphones() }
    var q by remember(output) { mutableStateOf("") }
    Input(q, "Find $output", { q = it }, Modifier.fillMaxWidth(), 15, Ic.HEADPHONES, ImeAction.Done)
    val models = app.headphoneModels
    val hits = remember(models, q, output) { models?.getOrNull()?.let { if (q.isBlank()) guessHeadphones(it, output).take(4) else findHeadphones(it, q).take(40) }.orEmpty() }
    Spacer(Modifier.height(8.dp))
    when {
        models == null -> Spinner()
        models.isFailure -> T(models.exceptionOrNull()?.message.orEmpty(), 14, TEXT2)
        hits.isEmpty() && q.isNotBlank() -> T("AutoEq doesn't have these", 14, TEXT2)
        else -> hits.forEach { m ->
            Row(Modifier.fillMaxWidth().height(48.dp).clip(RoundedCornerShape(10.dp)).tap { app.correct(output, m) }, verticalAlignment = Alignment.CenterVertically) {
                T(m.name, 15, TEXT, modifier = Modifier.weight(1f))
                Spacer(Modifier.width(12.dp))
                T(m.by, 13, MUTED)
            }
        }
    }
}
