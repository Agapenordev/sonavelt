package app.sonavelt

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ElsewhereTest {
    private fun song(id: String) = Track(id, "A", "y:$id", 200.0)

    @Test fun aQueueGoesAlongWithoutTheFiles() {
        val queue = (0 until 300).map { if (it == 48) Track("x", "A", "l:content://x") else song("$it") }
        val p = Playing.of(queue, 50, 12.0)!!
        assertEquals(Triple(120, 19, "y:50"), Triple(p.queue.size, p.index, p.queue[p.index].id))
        val back = Playing.read(p.json())!!
        assertEquals(p, back)
        assertEquals(queue[50], back.tracks()[back.index])
        assertNull(Playing.of(queue, 48, 0.0))
        assertNull(Playing.of(emptyList(), 0, 0.0))
        for (bad in listOf("{}", "x", """{"v":2,"queue":[{"id":"y:a"}]}""", """{"v":1,"index":1,"queue":[{"id":"y:a"}]}""", """{"v":1,"queue":[{"id":"l:/etc/passwd"}]}"""))
            assertNull(bad, Playing.read(bad))
        // as the desktop writes it
        assertEquals(12.5, Playing.read("""{"v":1,"device":"pc","name":"PC","at":5,"going":true,"position":12.5,"index":0,"queue":[{"id":"y:a","at":0,"title":"T","artist":"A","duration":200.0,"album":null,"art":null}]}""")!!.position, 0.0)
    }

    @Test fun aSongThatPlaysOnIsFurtherByNow() {
        val p = Playing.of(listOf(song("a")), 0, 20.0)!!.copy(at = 1000, going = true)
        assertEquals(50.0, p.place(1030), 0.0)
        assertEquals(20.0, p.place(1190), 0.0)
        assertEquals(20.0, p.copy(going = false).place(1030), 0.0)
    }

    @Test fun onlyALaterOneFromAnotherDeviceIsOffered() {
        assertTrue(isName("Pixel 8") && isName("هاتف") && !isName("-"))
        val p = Playing(device = "pc", at = 1000)
        assertTrue(p.offered("phone", 900, 1010) && p.offered("", 0, 1010))
        assertFalse(p.offered("pc", 900, 1010) || p.offered("phone", 1000, 1010) || p.offered("phone", 900, 1000 + 86_400))
    }
}
