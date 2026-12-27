// The desktop's tests of eq.rs, so both sound the same, and those of what only the phone does.
package app.sonavelt

import kotlin.math.abs
import kotlin.math.log10
import kotlin.math.sin
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class EqualizerTest {
    private fun preset(name: String) = PRESETS.first { it.first == name }.second

    @Test fun curveGoesThroughEveryBand() {
        for ((name, gains) in PRESETS) through(gains).let { f -> BANDS.zip(gains) { hz, g -> assertEquals("$name at $hz", g, total(f, hz), 0.3f) } }
        // all the way up together stays there, instead of adding up
        assertEquals(12f, total(through(List(10) { 12f }), 1000f), 0.5f)
    }

    @Test fun shelvesLiftOneEnd() {
        for ((shape, up, flat) in listOf(Triple(Shape.Low, 30f, 18000f), Triple(Shape.High, 18000f, 30f))) {
            val f = EqFilter(shape, 1000f, 6f, 0.7f)
            assertEquals(6f, f.gain(up), 0.1f)
            assertEquals(0f, f.gain(flat), 0.1f)
            assertEquals(3f, f.gain(1000f), 0.1f)
        }
    }

    /** How much louder a tone comes out of a voice, in dB. */
    private fun heard(v: Voice, hz: Float): Float {
        var before = 0.0
        var after = 0.0
        for (i in 0 until 48000) {
            val s = sin(2 * Math.PI * hz * i / 48000) * 0.1
            val out = v.sample(0, s)
            v.step()
            if (i > 24000) { before += s * s; after += out * out }
        }
        return (10 * log10(after / before)).toFloat()
    }

    @Test fun whatIsHeardIsWhatIsDrawn() {
        val list = through(preset("Lively"))
        val v = Voice(48000, Chain(emptyList(), 1.0))
        assertTrue(v.idle)
        assertEquals(0f, heard(v, 1000f), 0.01f)
        v.listen(Chain(list, 1.0))
        assertTrue(!v.idle)
        for (hz in listOf(62f, 500f, 3000f, 8000f)) assertEquals(total(list, hz), heard(v, hz), 0.1f)
    }

    @Test fun changeDoesNotClick() {
        val v = Voice(48000, Chain(emptyList(), 1.0))
        val to = Chain(through(preset("Deep bass")), 0.5)
        var last = 0.0
        var most = 0.0
        for (i in 0 until 9600) {
            if (i == 4812) v.listen(to)
            val out = v.sample(0, sin(2 * Math.PI * 100 * i / 48000) * 0.3)
            v.step()
            most = maxOf(most, abs(out - last))
            last = out
        }
        assertTrue("$most", most < 0.008)
    }

    @Test fun theCorrectionGoesWithItsPair() {
        val h = Headphones("X", "Y", listOf(EqFilter(Shape.Peak, 100f, 5f, 1f)))
        Sound.apply(Settings(eqOn = true, headphones = mapOf("X" to h)), "X")
        assertEquals(1, Sound.wanted.filters.size)
        Sound.apply(Settings(eqOn = true, headphones = mapOf("X" to h)), null)
        assertTrue(Sound.wanted.filters.isEmpty())
        Sound.apply(Settings(eqOn = true, headphones = mapOf("X" to h)), "X", bare = true)
        assertTrue(Sound.wanted.filters.isEmpty())
        Sound.apply(Settings(), null)
        assertEquals(1.0, Sound.wanted.volume, 0.0)
    }

    @Test fun aCurveIsNeitherLouderNorQuieter() {
        assertEquals(0f, louder(emptyList()), 1e-4f)
        assertEquals(6f, louder(through(List(10) { 6f })), 0.6f)
        // bass alone adds far less to what's heard than its own six decibels
        assertTrue(louder(through(preset("Bass"))) in 1f..4f)
        assertTrue(louder(through(preset("Late night"))) < 0)
    }

    @Test fun peaksStayWithinWhatCanBePlayed() {
        val l = Limiter(48000, 2, 0.99)
        val out = mutableListOf<Double>()
        for (i in 0 until 48000) {
            // quiet, then three times too loud, then quiet again
            val v = sin(2 * Math.PI * 80 * i / 48000) * if (i in 16000 until 32000) 3.0 else 0.5
            val f = doubleArrayOf(v, -v)
            if (l.next(f)) { out += f[0]; assertEquals(f[0], -f[1], 0.0) }
        }
        assertTrue(out.all { abs(it) <= 0.99 })
        assertEquals(0.5, out.take(15000).maxOf { abs(it) }, 1e-3)
        // nothing is lost or added on the way, also when it's emptied
        val quiet = Limiter(48000, 1, 0.99)
        val back = mutableListOf<Double>()
        repeat(2) { n ->
            for (i in 0 until 500) doubleArrayOf((n * 500 + i) / 2000.0).let { if (quiet.next(it)) back += it[0] }
            quiet.rest { back += it[0] }
        }
        assertEquals(List(1000) { it / 2000.0 }, back)
        // and when it was emptied before it was full
        for (i in 0 until 10) quiet.next(doubleArrayOf(i / 100.0))
        back.clear()
        quiet.rest { back += it[0] }
        assertEquals(List(10) { it / 100.0 }, back)
    }

    @Test fun everyOutputHasItsOwn() {
        var s = Settings(eqOn = true, eqCurve = preset("Bass")).eqGoesTo(null)
        assertEquals("Bass", s.eqSaid(null))
        s = s.eqGoesTo("Buds")
        assertEquals("a new one keeps the curve", "Bass", s.eqSaid("Buds"))
        s = s.copy(eqCurve = preset("Vocal")).eqGoesTo(null)
        assertEquals("Bass", s.eqSaid(null))
        s = s.copy(eqOn = false).eqGoesTo("Buds")
        assertEquals("Vocal", s.eqSaid("Buds"))
        assertTrue(!s.eqGoesTo(null).equalizes)
        assertEquals(s, s.eqGoesTo("Buds"))
    }

    @Test fun tuningEndsNearWhatSomebodyLikes() {
        fun tuned(likes: List<Float>, turned: Int): List<Float> {
            val e = Ear(turned)
            fun far(second: Boolean) = e.heard(second).zip(likes) { a, b -> ((a - b) * (a - b)).toDouble() }.sum()
            while (true) {
                val (a, b) = far(false) to far(true)
                e.choose(if (abs(a - b) > 1e-3) b < a else null)?.let { return it }
            }
        }
        val bass = listOf(4f, 4f, 3f, 1f, 0f, 0f, 0f, 0f, 0f, 0f)
        for (turned in listOf(0, 0b10110101, 255, -1)) tuned(bass, turned).let { assertTrue("$it", it[0] > it[5] + 2 && it[0] > it[9] + 2) }
        assertEquals(tuned(bass, 0), tuned(bass, 0b01011010))
        val same = Ear(3)
        repeat(EAR_ROUNDS - 1) { assertEquals(null, same.choose(null)) }
        assertEquals(FLAT, same.choose(null))
    }

    @Test fun presetsOfBeforeStay() {
        val old = Library.json.decodeFromString<Settings>("""{"eq":"Vocal"}""")
        assertTrue(old.equalizes)
        assertEquals(preset("Vocal"), old.gains)
        assertEquals("Vocal", old.eqSaid(null))
        assertEquals("", Library.json.decodeFromString<Settings>("{}").eqSaid(null))
        val own = old.copy(eqCurve = List(10) { 1f }, eqSaved = mapOf("Mine" to List(10) { 1f }), headphones = mapOf("Buds" to Headphones("Galaxy Buds2 Pro", "x", emptyList())))
        assertEquals("Mine · Galaxy Buds2 Pro", own.eqSaid("Buds"))
        assertEquals(own, Library.json.decodeFromString<Settings>(Library.json.encodeToString(own)))
    }

    @Test fun aFingerDrawsTheCurve() {
        assertEquals(listOf(0f, 2f, 4f, 6f) + List(6) { 0f }, drawn(FLAT, 0 to 0f, 3 to 6.1f))
        assertEquals(listOf(0f, 0f, 6f, 4f, 2f) + List(5) { 0f }, drawn(FLAT.toMutableList().also { it[4] = 2f }, 4 to 2f, 2 to 6f))
        assertEquals(12f, drawn(FLAT, 5 to 0f, 5 to 40f)[5], 0f)
        assertEquals(listOf(0f, 0f, 1f, -1.5f), listOf(0.3f, -0.7f, 0.9f, -1.4f).map(::snapped))
    }

    @Test fun readsAutoEq() {
        val all = headphoneModels(
            "# Recommended Results\nThis list has [more](./INDEX.md).\n\n- [Sony WH-1000XM4](./oratory1990/over-ear/Sony%20WH-1000XM4)\n" +
                "- [1MORE Aero (ANC On)](./HypetheSonics/GRAS%20RA0045%20in-ear/1MORE%20Aero%20(ANC%20On))\n- [Sony WH-1000XM4 (worn)](./Regan%20Cipher/over-ear/Sony%20WH-1000XM4%20(worn))\n- [Apple AirPods Pro](./x/Apple%20AirPods%20Pro)\n",
        )
        assertEquals(4, all.size)
        assertEquals("HypetheSonics/GRAS%20RA0045%20in-ear/1MORE%20Aero%20(ANC%20On)", all[1].path)
        assertEquals("Regan Cipher", all[2].by)
        fun names(q: String) = findHeadphones(all, q).map { it.name }
        assertEquals(listOf("Sony WH-1000XM4", "Sony WH-1000XM4 (worn)"), names("wh1000xm4"))
        assertEquals(listOf("1MORE Aero (ANC On)"), names("aero 1more"))
        assertTrue(names("").isEmpty())
        // by the names they connect with
        fun guess(name: String) = guessHeadphones(all, name).firstOrNull()?.name
        assertEquals("Sony WH-1000XM4", guess("LE_WH-1000XM4"))
        assertEquals("Apple AirPods Pro", guess("Sam's AirPods Pro"))
        assertEquals(null, guess("Car audio"))

        val f = parametric("Preamp: -6.1 dB\nFilter 1: ON LSC Fc 105 Hz Gain -4.2 dB Q 0.70\nFilter 2: ON PK Fc 143 Hz Gain -5.2 dB Q 1.10\nFilter 3: OFF PK Fc 1 Hz Gain 1 dB Q 1\nFilter 4: ON PK Fc x Hz Gain NaN dB Q 1")
        assertEquals(listOf(EqFilter(Shape.Low, 105f, -4.2f, 0.7f), EqFilter(Shape.Peak, 143f, -5.2f, 1.1f)), f)
    }
}
