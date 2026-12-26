package app.sonavelt

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ListensTest {
    @Test fun aListenNamesTheArtistAndTheSong() {
        val l = Listen.of(Track("Lana Del Rey - Born To Die (Official Video)", "LanaDelReyVEVO", "y:x", 200.0), 7)!!
        assertEquals("Lana Del Rey" to "Born To Die", l.artist to l.title)
        val sent = l.payload(false)
        assertEquals(7L, sent.getLong("listened_at"))
        assertEquals(200_000L, sent.getJSONObject("track_metadata").getJSONObject("additional_info").getLong("duration_ms"))
        assertFalse(sent.getJSONObject("track_metadata").has("release_name") || l.payload(true).has("listened_at"))
        assertNull(Listen.of(Track("FM", "DE", "r:https://x"), 7))
        assertNull(Listen.of(Track("Track 1", "", "l:content://x"), 7))
    }

    @Test fun halfASongOrFourMinutesCounts() {
        assertTrue(!counts(99.0, 200.0) && counts(100.0, 200.0))
        assertTrue(!counts(239.0, 3600.0) && counts(240.0, 3600.0) && !counts(200.0, null))
    }
}
