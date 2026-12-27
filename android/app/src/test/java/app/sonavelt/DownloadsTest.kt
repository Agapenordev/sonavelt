package app.sonavelt

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.io.IOException
import java.nio.file.Files

class DownloadsTest {
    private fun song(id: String, src: String = "y:$id") = Track(id, "Someone", src)

    @Test fun aSongHasAFileOfItsOwnThatStaysInItsFolder() {
        val files = File("/files")
        assertEquals(File("/files/songs/y-aB3_-x"), songFile(files, "y:aB3_-x"))
        // a server's id is whatever the server likes
        val odd = listOf("s:../../library.json", "s:a/b", "s:a b", "s:" + "x".repeat(200)).map { songFile(files, it) }
        assertTrue(odd.all { it.parentFile == File("/files/songs") && it.name.length == 64 })
        assertEquals(4, odd.toSet().size)
        assertFalse(songFile(files, "y:one") == songFile(files, "s:one"))
        assertEquals(listOf(true, true, false, false), listOf("y:a", "s:a", "r:http://a", "l:content://a").map { canDownload(song("a", it)) })
    }

    @Test fun onlyAWholeSongGetsItsName() {
        val dir = Files.createTempDirectory("songs").toFile()
        val to = File(dir, "y-a")
        fun parts(vararg sizes: Int): (ByteArray) -> Int { val left = sizes.toMutableList(); return { buf -> left.removeFirstOrNull()?.also { n -> buf.fill(7, 0, n) } ?: -1 } }
        assertThrows(IOException::class.java) { fill(to, 30, read = parts(10, 10)) }
        assertThrows(IOException::class.java) { fill(to, null, read = parts()) }
        assertThrows(IOException::class.java) { fill(to, 20, { false }, parts(10, 10)) }
        assertThrows(IOException::class.java) { fill(to, 20) { throw IOException("gone") } }
        assertEquals("nothing is left of those", 0, dir.list()!!.size)
        assertEquals(20, fill(to, 20, read = parts(10, 10)))
        assertEquals(listOf("y-a" to 20L), dir.listFiles()!!.map { it.name to it.length() })
        dir.deleteRecursively()
    }

    @Test fun aSongThatFailsWaitsBehindTheOthers() {
        val all = listOf("a", "b", "c").map { song(it) }
        assertEquals("a", nextDownload(all, emptySet(), emptyMap())?.title)
        assertEquals("c", nextDownload(all, setOf("y:b"), mapOf("y:a" to 1))?.title)
        assertEquals("its turn again", "a", nextDownload(all, setOf("y:b", "y:c"), mapOf("y:a" to 2))?.title)
        assertNull(nextDownload(all, setOf("y:b", "y:c"), mapOf("y:a" to 3)))
    }

    @Test fun offlineTheNextSongIsOneThatIsHere() {
        val queue = listOf("a", "b", "c", "d").map { song(it) }
        assertEquals(3, nextOffline(queue, 1) { it.title in listOf("a", "d") })
        assertNull(nextOffline(queue, 1) { it.title == "a" })
    }

    @Test fun downloadsAreKeptInTheLibraryAndAnOlderOneHasNone() {
        assertTrue(Library.json.decodeFromString<Library>("""{"favorites":[]}""").downloads.isEmpty())
        val lib = Library().apply { downloads += song("a") }
        assertEquals(listOf(song("a")), Library.json.decodeFromString<Library>(Library.json.encodeToString(lib)).downloads)
    }
}
