package app.sonavelt

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class WordsTest {
    private val file = """version: "1.0"
lines:
- text: "I can't sleep until "
  start_ms: 10004
  end_ms: 12000
  words:
  - text: "I "
    start_ms: 10004
    end_ms: 10200
  - text: "can't "
    start_ms: 10200
    end_ms: 10600
  - text: "sleep "
    start_ms: 10900
    end_ms: 11200
  - text: un
    start_ms: 11200
    end_ms: 11400
  - text: 'til '
    start_ms: 11400
    end_ms: 12000
- text: No words here
  start_ms: 13000
  end_ms: 14000
- text: "\"Quoted\" "
  start_ms: 15000
  words:
  - text: "\"Quoted\" "
    start_ms: 15000
    end_ms: 15500
  end_ms: 16000
plain: |
  - text: x
"""

    @Test fun readsLinesAndTheirWords() {
        val s = sheet(file)
        assertEquals(listOf("I can't sleep until" to 5, "No words here" to 0, "\"Quoted\"" to 1), s.map { it.text to it.words.size })
        assertEquals(listOf(2, 8, 14, 16, 20), s[0].words.map { it.end })
        assertTrue(sheet("").isEmpty())
        // words without an end last to the next one, the last one to the line's
        val open = sheet("lines:\n- text: a b\n  start_ms: 1000\n  end_ms: 3000\n  words:\n  - text: 'a '\n    start_ms: 1000\n  - text: b\n    start_ms: 1500\n")
        assertEquals(listOf(Word(0.0, 0.5, 2), Word(0.5, 2.0, 3)), open[0].words)
    }

    @Test fun lettersLightUpAsTheyAreSung() {
        val w = sheet(file)[0].words
        assertEquals(0f, sung(w, -0.5))
        assertEquals("half of a word", 1f, sung(w, 0.098), 0.01f)
        assertEquals("between two words", 8f, sung(w, 0.7))
        assertEquals(20f, sung(w, 60.0))
    }

    @Test fun timesOutOfOrderNeverGoBack() {
        val f = "lines:\n- text: a b\n  start_ms: 1000\n  words:\n  - text: 'a '\n    start_ms: 1500\n    end_ms: 1200\n  - text: b\n    start_ms: 1100\n    end_ms: 1300\n"
        val w = sheet(f)[0].words
        assertEquals(2, w.size)
        assertTrue("$w", w[0].from <= w[0].to && w[0].to <= w[1].from && w[1].from <= w[1].to)
    }

    /** A file of two-word lines at these times. */
    private fun timed(lines: List<Pair<Double, String>>) = "lines:\n" + lines.joinToString("") { (t, s) ->
        val (a, b) = s.split(' ')
        val ms = t * 1000
        "- text: $s\n  start_ms: $ms\n  end_ms: ${ms + 900}\n  words:\n  - text: '$a '\n    start_ms: $ms\n  - text: $b\n    start_ms: ${ms + 400}\n"
    }

    @Test fun wordsGoWhereTheLinesWereTimedByHand() {
        val song = listOf(10.0 to "Hello darkness", 14.0 to "Mountains calling", 18.0 to "Rivers running", 22.0 to "Hello darkness", 26.0 to "Goodnight moon")
        fun shifted(by: Double) = timed(song.map { (t, s) -> t + by to s })
        // tenths of a second are the hand's; a second and more is another beginning
        assertEquals(10.3, fitWords(shifted(0.3), song)!!.lines[0].first, 1e-6)
        val moved = fitWords(shifted(3.0), song)!!
        assertTrue(moved.lines.zip(song).all { (a, b) -> kotlin.math.abs(a.first - b.first) < 1e-6 } && moved.words.all { it.size == 2 })
        // a line that lost its place goes back to it, without its words
        val one = timed(song.mapIndexed { i, l -> if (i == 2) 21.0 to l.second else l })
        val s = fitWords(one, song)!!
        assertEquals(listOf(18.0, 0, 2), listOf(s.lines[2].first, s.words[2].size, s.words[3].size))
        // another recording, and another song
        val slower = timed(song.mapIndexed { i, l -> 10.0 + 6 * i to l.second })
        assertNull(fitWords(slower, song))
        assertNull(fitWords(timed(song.map { it.first to "Something else" }), song))
        assertNull(fitWords("", song))
        assertEquals(5, bestWords(listOf(slower, one, timed(song)), song)!!.agrees)
    }
}
