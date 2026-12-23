// Sync on this device: the pairing link as the desktop writes it, sync.json, the status line, when syncs start and
// the order things are saved in. The desktop's tests of the same (sync.rs, main.rs), where there are some.
package app.sonavelt

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

class SyncDeviceTest {
    private val nsec = Nostr.Identity.generate().nsec()
    private fun state() = SyncState(nsec, listOf("wss://a.example/x?y=1", "wss://b.example"))
    private fun tempDir() = Files.createTempDirectory("sonavelt-sync").toFile()

    @Test fun pairLinkIsTheDesktopsBothWays() {
        // as sync.rs pair_uri writes it: `: / ? & = # % space` as %XX, nothing else touched
        val desktop = "sonavelt-sync:$nsec?relay=wss%3A%2F%2Fa.example%2Fx%3Fy%3D1&relay=wss%3A%2F%2Fb.example"
        assertEquals(desktop, state().pairUri())
        assertEquals(nsec to state().relays, parsePair("  $desktop\n"))
        assertEquals("sonavelt-sync:$nsec", SyncState(nsec).pairUri())
    }

    @Test fun bareNsecGetsDefaultRelays() {
        assertEquals(nsec to Nostr.DEFAULT_RELAYS, parsePair(" $nsec "))
        assertEquals(nsec to Nostr.DEFAULT_RELAYS, parsePair("sonavelt-sync:$nsec"))
    }

    @Test fun pairKeepsOnlyWssRelays() {
        assertEquals(listOf("wss://ok.example"), parsePair("sonavelt-sync:$nsec?relay=ws%3A%2F%2Fa&relay=https%3A%2F%2Fb&relay=wss%3A%2F%2Fok.example")!!.second)
        assertEquals(Nostr.DEFAULT_RELAYS, parsePair("sonavelt-sync:$nsec?relay=ws%3A%2F%2Fa")!!.second)
    }

    @Test fun pastedRelaysAreCappedAndCleaned() {
        val q = (0 until 12).joinToString("") { "&relay=wss%3A%2F%2Fr$it.example" } + "&relay=wss%3A%2F%2F" + "a".repeat(300)
        assertEquals(8, parsePair("$nsec?$q")!!.second.size)
        val dirty = "$nsec?relay=wss%3A%2F%2Fa%20b&relay=wss%3A%2F%2Fa%0Ab&relay=wss%3A%2F%2F" + "a".repeat(300)
        assertEquals(Nostr.DEFAULT_RELAYS, parsePair(dirty)!!.second)
        assertEquals("%+1A", pctDecode("%+1%41"))
        assertEquals("wss://é", pctDecode("wss://%C3%A9"))
        // 256 bytes, not characters: 2-byte é makes this 6 + 2 * 126 = 258
        assertEquals(Nostr.DEFAULT_RELAYS, parsePair("$nsec?relay=wss%3A%2F%2F" + "é".repeat(126))!!.second)
    }

    @Test fun typedRelaysKeepWssLinesOnce() {
        val text = "  wss://a.example \nhttps://b.example\n\nwss://a.example\nws://c.example\nwss://\nwss://d e\nwss://f.example"
        assertEquals(listOf("wss://a.example", "wss://f.example"), relayLines(text))
        assertEquals(8, relayLines((0 until 12).joinToString("") { "wss://r$it.example\n" }).size)
        assertTrue(relayLines("relay.damus.io\n").isEmpty())
        assertEquals(listOf("wss://a.example"), relayLines("wss://a.example\r\n"))
    }

    @Test fun badPairTextIsRefused() {
        for (bad in listOf("hello", "", "sonavelt-sync:", "sonavelt-sync:nsec1abc?relay=wss%3A%2F%2Fa", "%", "é?relay=%zz")) assertNull(bad, parsePair(bad))
    }

    @Test fun stateSavesLoadsAndForgets() {
        val f = File(tempDir(), "sync.json")
        assertNull(SyncState.load(f))
        val s = state()
        s.lastSync = 7
        s.snapshot.favorites = SyncSet(listOf(TrackEntry("y:a", 5, "A", "B")))
        s.snapshot.lists = mapOf("b1" to ListDoc(3, listOf("y:a")), "a1" to ListDoc())
        assertTrue(SyncState.save(f, s.encode()).isSuccess)
        assertFalse(File(f.path + ".tmp").exists())
        val back = SyncState.load(f)!!
        assertEquals(s, back)
        assertEquals("loaded lists are in code point order, as the merge builds them", listOf("a1", "b1"), back.snapshot.lists.keys.toList())
        f.writeText("not json")
        assertNull(SyncState.load(f))
        assertEquals("kept, not written over", "not json", File(f.parentFile, "sync.unreadable.json").readText())
        assertTrue(SyncState.forget(f).isSuccess)
        assertFalse(f.exists())
        assertTrue("already gone is not an error", SyncState.forget(f).isSuccess)
        val folder = File(tempDir(), "sync.json").also { it.mkdirs(); File(it, "x").writeText("x") }
        assertTrue(SyncState.forget(folder).isFailure)
    }

    @Test fun saveReportsErrors() {
        val file = File(tempDir(), "file").also { it.writeText("x") }
        assertTrue(SyncState.save(File(file, "sync.json"), state().encode()).isFailure)
    }

    @Test fun syncLineSaysWhatMattersMost() {
        val now = 1_000_000L
        val st = SyncState(lastSync = now - 130)
        var status = SyncStatus(answered = 3, relays = 3)
        assertEquals("Synced 2 min ago", syncLine(status, st, false, now))
        status = status.copy(answered = 2)
        assertEquals("Synced 2 min ago · 1 of 3 relays not answering", syncLine(status, st, false, now))
        status = status.copy(error = "Waiting for a connection")
        assertEquals("Waiting for a connection", syncLine(status, st, false, now))
        st.unsupported = true
        assertEquals("Update Sonavelt to keep syncing", syncLine(status, st, false, now))
        status = status.copy(running = true)
        assertEquals("Syncing…", syncLine(status, st, false, now))
        assertEquals("Waiting for your answer", syncLine(status, st, true, now))
        assertEquals("Not synced yet", syncLine(SyncStatus(), SyncState(), false, now))
        for ((ago, line) in listOf(5L to "Synced just now", 7_200L to "Synced 2 h ago", 90_000L to "Synced yesterday", 3 * 86_400L to "Synced 3 days ago")) {
            assertEquals(line, syncLine(SyncStatus(), SyncState(lastSync = now - ago), false, now))
        }
    }

    @Test fun comingBackSyncsAtMostOnceAMinute() {
        val c = SyncClock()
        assertFalse(c.ready(0))
        c.opened(1_000)
        assertTrue("first time on screen", c.ready(1_000))
        c.started(1_000, open = true)
        assertFalse(c.ready(1_000))
        c.opened(30_000)
        assertFalse("back within a minute", c.ready(30_000))
        c.opened(61_000)
        assertTrue(c.ready(61_000))
    }

    @Test fun anEditSyncsFiveSecondsLaterAndTheLatestWins() {
        val c = SyncClock()
        c.started(0, open = true)
        c.edited(10_000)
        c.edited(12_000)
        assertFalse(c.ready(16_000))
        assertTrue(c.ready(17_000))
        // made just before leaving the app, it still goes out
        c.closed()
        assertTrue(c.ready(17_000))
    }

    @Test fun pollsOnlyWhileOpen() {
        val c = SyncClock()
        c.started(0, open = true)
        assertFalse(c.ready(299_999))
        assertTrue(c.ready(300_000))
        c.closed()
        assertFalse("no syncing in the background on its own", c.ready(900_000))
        c.started(0, open = false)
        assertFalse(c.ready(900_000))
    }

    @Test fun leavingAndComingBackWithinAMinuteKeepsPolling() {
        val c = SyncClock()
        c.started(1_000, open = true)
        c.closed()
        c.opened(30_000)
        assertFalse(c.ready(300_999))
        assertTrue(c.ready(301_000))
        // a change's sync isn't pushed back by coming back
        c.started(400_000, open = true)
        c.edited(410_000)
        c.closed()
        c.opened(420_000)
        assertTrue(c.ready(415_000))
    }

    @Test fun libraryIsSavedBeforeTheStateAndAFailureStopsIt() = runBlocking {
        val saved = mutableListOf<String>()
        assertNull(saveInOrder({ saved += "library"; null }, { saved += "state"; null }))
        assertEquals(listOf("library", "state"), saved)
        saved.clear()
        val err = saveInOrder({ saved += "library"; java.io.IOException("No space left on device") }, { saved += "state"; null })
        assertEquals("Couldn't save your library: No space left on device", err)
        assertEquals("the state never runs ahead of the library on disk", listOf("library"), saved)
        assertEquals("Couldn't save sync state: denied", saveInOrder({ null }, { java.io.IOException("denied") }))
    }

    @Test fun deletingAPlaylistForgetsItsPinAndId() {
        val lib = Library()
        lib.playlists["Gym"] = mutableListOf(Track("A", "B", "y:a"))
        lib.playlists["Road"] = mutableListOf()
        lib.covers["Gym"] = "https://x/c.jpg"
        lib.pinned += setOf("Gym", "Road")
        lib.playlistIds["Gym"] = "00000000000000aa"
        lib.playlistIds["Road"] = "00000000000000bb"
        lib.deletePlaylist("Gym")
        assertEquals(setOf("Road"), lib.playlists.keys)
        assertTrue(lib.covers.isEmpty())
        assertEquals(setOf("Road"), lib.pinned)
        assertEquals(mapOf("Road" to "00000000000000bb"), lib.playlistIds.toMap())
        // a new playlist with the name gets a new id rather than the deleted one's
        lib.playlists["Gym"] = mutableListOf()
        assertTrue(view(lib, Docs()).index.items.none { it.id == "00000000000000aa" })
    }
}
