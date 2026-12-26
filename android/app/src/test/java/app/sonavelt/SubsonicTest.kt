package app.sonavelt

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException

class SubsonicTest {
    @Test
    fun addressesAsPeopleTypeThem() {
        assertEquals("https://music.example.com", Server.tidy(" music.example.com/ "))
        assertEquals("http://192.168.1.5:4533", Server.tidy("http://192.168.1.5:4533"))
        assertEquals("https://x.org/navidrome", Server.tidy("https://x.org/navidrome/rest/"))
    }

    @Test
    fun signsInWithoutThePassword() {
        // the example in the API's own documentation
        val s = Server.of("x.org", "joe", "sesame", "c19b2d")
        assertEquals("26719a1196d2a940705a59634eb18eab", s.token)
        val url = s.address("stream", "id" to "a&u=x")
        assertTrue("id=a%26u%3Dx" in url && "t=${s.token}" in url && "s=c19b2d" in url)
        assertFalse("sesame" in url)
    }

    @Test
    fun readsItsSongs() {
        val t = Server.song(JSONObject("""{"id":"a/1","title":"Love","album":"Blue","artist":"Ann","coverArt":"mf-1","duration":189}"""))!!
        assertEquals(Track("Love", "Ann", "s:a/1", 189.0, "mf-1", "Blue"), t)
        assertTrue(t.isServer && t.isLocal)
        assertNull(Server.song(JSONObject("""{"id":"","title":"x"}""")))
        assertNull(Server.song(JSONObject("""{"id":"v","title":"x","isVideo":true}""")))
    }

    @Test
    fun saysWhatIsWrong() {
        fun why(body: String) = assertThrows(IOException::class.java) { Server.answer(body) }.message
        assertEquals("Wrong username or password", why("""{"subsonic-response":{"status":"failed","error":{"code":40,"message":"x"}}}"""))
        assertEquals("Trial over", why("""{"subsonic-response":{"status":"failed","error":{"code":60,"message":"Trial over"}}}"""))
        assertEquals("There's no Subsonic server at that address", why("<html>"))
        assertEquals("ok", Server.answer("""{"subsonic-response":{"status":"ok"}}""").getString("status"))
    }
}
