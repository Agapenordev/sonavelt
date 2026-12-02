// The desktop's tests for the logic this app ports (library.rs, sources.rs, recommend.rs, updater.rs),
// so both versions agree on the same inputs.
package app.sonavelt

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PortTest {
    private fun yt(id: String, artist: String, secs: Double = 200.0) = Track(id, artist, "y:$id", secs)
    private fun radio(name: String, tags: String) = Track(name, "DE · $tags", "r:http://$name")

    @Test fun m3uExport() =
        assertEquals("#EXTM3U\n#EXTINF:250,AURORA - Runaway\nhttps://www.youtube.com/watch?v=d_HlPboLRL8\n", toM3u(listOf(Track("Runaway", "AURORA", "y:d_HlPboLRL8", 249.6))))

    @Test fun fancyLettersBecomeAscii() {
        assertEquals("slowed + BOLD 2", plainText("𝘴𝘭𝘰𝘸𝘦𝘥 + 𝐁𝐎𝐋𝐃 𝟐"))
        assertEquals("Y A E S S I F Y · Lofi x", plainText("ʏ ᴀ ᴇ ꜱ ꜱ ɪ ꜰ ʏ · Ｌｏｆｉ x"))
    }

    @Test fun genresMatchWholeWordsAndStationTags() {
        val station = Track("Deep Space", "DE · deep house, lo-fi", "r:http://x")
        assertTrue(inGenre(yt("Brazilian PHONK mix", "x"), "phonk"))
        assertFalse(inGenre(yt("Phonky Town", "x"), "phonk"))
        assertTrue(inGenre(station, "deep house") && !inGenre(station, "lofi") && inGenre(station, "lo-fi"))
        val lib = Library()
        lib.feedback.hiddenGenres += "phonk"
        assertTrue(lib.dismissed(yt("Sahara (Phonk)", "x")) && !lib.dismissed(yt("Runaway", "AURORA")))
    }

    @Test fun unheartingAndHidingDismiss() {
        val lib = Library()
        val s = yt("NEW SAMARA - YA 7OUMA", "Samara Officiel")
        lib.feedback.unliked += s
        assertTrue(lib.dismissed(s))
        lib.feedback.hiddenArtists += artistKey("Samara Officiel")
        assertEquals("samara", artistKey("Samara Officiel"))
        assertEquals("arctic monkeys", artistKey("Official Arctic Monkeys"))
        assertTrue("artist named in a lyric channel's title", lib.dismissed(yt("Samara - Yammi", "7clouds")))
        assertFalse(lib.dismissed(yt("Lana Del Rey - Video Games", "Lana Del Rey")))
        lib.feedback.hiddenArtists += artistKey("Billie Eilish")
        assertTrue("song - artist titles", lib.dismissed(yt("lovely - billie eilish ft. khalid (slowed n reverb)", "starclouds")))
        assertFalse("word boundary", byArtist(yt("Samaradise - X", "Other"), "samara"))
    }

    @Test fun libraryRoundTripsAndToleratesMissingFields() {
        val lib = Library.json.decodeFromString<Library>("""{"favorites":[{"title":"a","artist":"b","src":"y:1"}],"future_field":1}""")
        assertEquals(1, lib.favorites.size)
        assertEquals(Settings(), lib.settings)
        val back = Library.json.decodeFromString<Library>(Library.json.encodeToString(lib))
        assertEquals("y:1", back.favorites[0].src)
    }

    @Test fun icyTitles() {
        assertEquals("Boards of Canada - Roygbiv", parseIcy("StreamTitle='Boards of Canada - Roygbiv';StreamUrl='';\u0000\u0000"))
        assertEquals("It's Here - Song", parseIcy("StreamTitle='It's Here - Song';"))
        assertNull(parseIcy("StreamTitle='';"))
        assertNull(parseIcy("StreamUrl='x';"))
        assertNull(parseIcy("StreamTitle='Tracklist: https://dancewave.online/';"))
    }

    @Test fun lrcLinesWithSeveralTimestamps() {
        val got = parseLrc("[ar:Someone]\n[00:01.00]first\n[00:03.50][00:10.00]chorus\n[00:05.00]second")
        assertEquals(listOf(1.0 to "first", 3.5 to "chorus", 5.0 to "second", 10.0 to "chorus"), got)
        assertEquals(62.5 to "hello", parseLrc("[01:02.50] hello\n[ti:x]")[0])
    }

    @Test fun titleCleaning() = assertEquals("Daft Punk" to "One More Time", cleanTitle(yt("Daft Punk - One More Time (Official Video)", "x")))

    @Test fun talkAndUntaggedStationsAreNotMusic() {
        fun tagged(t: String) = JSONObject().put("tags", t)
        assertTrue(musicStation(tagged("club dance electronic house trance")))
        assertTrue(musicStation(tagged("80s,national,pop,public radio,variety")))
        assertFalse(musicStation(tagged("music,news,persian,rfe-rl,talk")))
        assertFalse(musicStation(tagged("aac,information,public radio,radio france")))
        assertFalse(musicStation(tagged("اسلامي,دين")))
        assertFalse(musicStation(tagged("")))
    }

    @Test fun lyricsPickTheRightSong() {
        fun hit(artist: String, duration: Double, synced: Boolean) = JSONObject().put("artistName", artist).put("trackName", "Dirty Dog").put("duration", duration)
            .put("plainLyrics", "words").also { if (synced) it.put("syncedLyrics", "[00:01.00] words") }
        val hits = listOf(hit("JMSN", 262.0, true), hit("David Kushner", 181.0, false), hit("David Kushner", 181.0, true))
        fun who(h: JSONObject?) = h?.let { it.getString("artistName") to it.has("syncedLyrics") }
        assertEquals("David Kushner" to true, who(bestLyrics(hits, "David Kushner", false, 183.0)))
        // a lyrics channel uploaded it: the length still finds it
        assertEquals("David Kushner" to true, who(bestLyrics(hits, "7clouds", false, 183.0)))
        assertNull(bestLyrics(hits, "7clouds", false, 400.0))
        assertEquals("JMSN" to true, who(bestLyrics(hits, "", false, null)))
        // "Marvel83' - Dirty Dog", an instrumental: another artist's song of the same length is not it
        assertNull(bestLyrics(hits, "Marvel83'", true, 183.0))
    }

    @Test fun pageIconsBestFirst() {
        val html = """<link rel="icon" href="/fav.ico"><link rel="apple-touch-icon" sizes="152x152" href="/a152.png"><meta property="og:image" content="//cdn.x/og.jpg">"""
        assertEquals(listOf("https://s.fm/a152.png", "https://cdn.x/og.jpg", "https://s.fm/apple-touch-icon.png"), pageIcons(html, "https://s.fm/live"))
    }

    @Test fun radioNamesAreShort() {
        assertEquals("1986 - Lost in Lights", radioName(yt("1986 - Lost in Lights – Vaporwave & Retrowave Night Drive", "x")))
        assertEquals("applause - lady gaga", radioName(yt("applause - lady gaga // slowed + reverb", "x")))
        assertEquals("Runaway", radioName(yt("Runaway", "x")))
    }

    private fun tasteWith(scripts: Set<String> = emptySet()) =
        Taste(emptyList(), emptySet(), emptySet(), false, emptyList(), emptyList(), emptyList(), emptyMap(), emptySet(), null, scripts)

    @Test fun clipsAndUnfamiliarLanguagesAreNotPicked() {
        val mix = listOf(yt("Kalax - Dream", "Kalax", 300.0), yt("Ultimate Prank On Girlfriend", "Fun Channel", 300.0), yt("मेरा गाना", "Some Singer", 240.0), yt("Кино - Группа крови", "Kino", 280.0))
        assertEquals(listOf("Kalax - Dream"), rank(listOf(Triple(1.0, "", mix)), tasteWith()).map { it.first.title })
        // a script you do listen to is welcome
        assertEquals(1, rank(listOf(Triple(1.0, "", listOf(yt("Кино - Группа крови", "Kino", 280.0)))), tasteWith(setOf("cyrillic"))).size)
    }

    @Test fun songSeedsMustBeEarnedAndFeedbackIsRespected() {
        val lib = Library(recent = mutableListOf(yt("once", "Samara Officiel"), yt("a1", "Ann"), yt("a2", "Ann"), yt("b1", "Bob"), yt("skip", "Sid")), favorites = mutableListOf(yt("d1", "Dan")))
        lib.plays.putAll(mapOf("y:once" to 1, "y:a1" to 5, "y:a2" to 3, "y:b1" to 40, "y:skip" to 4))
        lib.feedback.skips["y:skip"] = 4
        fun seeds() = taste(lib).interests.flatMap { it.seeds }.map { it.first.title }
        val s = seeds()
        assertEquals("most listened leads: $s", "b1", s[0])
        assertTrue("favorites qualify: $s", "d1" in s)
        assertTrue("one per artist: $s", "a1" in s && "a2" !in s)
        assertFalse("one play isn't a taste: $s", "once" in s)
        assertFalse("every play skipped: $s", "skip" in s)
        lib.feedback.unliked += yt("d1", "Dan")
        lib.favorites.clear()
        assertFalse("un-hearted songs stop being seeds", "d1" in seeds())
    }

    @Test fun aTestListenIsNotATaste() {
        val tried = yt("tried", "Tess")
        val loved = yt("loved", "Lou")
        val station = radio("dropin", "dance")
        val lib = Library(recent = mutableListOf(tried, loved, station))
        lib.listened.putAll(mapOf(tried.key to 20.0, loved.key to 210.0, station.key to 40.0))
        lib.plays[tried.key] = 2 // old-style counts from starting it twice
        val t = taste(lib)
        assertEquals(listOf("loved"), t.interests.flatMap { it.seeds }.map { it.first.title })
        assertTrue("40 s of a station is not a genre interest", t.interests.none { it.stations.isNotEmpty() })
    }

    @Test fun blendInterleavesByWeight() {
        val a = (1..10).map { yt("a$it", "A$it") }
        val b = (1..10).map { yt("b$it", "B$it") }
        val made = blend(listOf(0.75 to a, 0.25 to b), 8).map { it.title }
        assertEquals(8, made.size)
        assertEquals("a1", made[0])
        assertTrue("the smaller interest still gets its share: $made", made.count { it.startsWith("b") } >= 2)
    }

    @Test fun versionOrdering() {
        assertTrue(Updater.newer("0.2.0", "0.1.0"))
        assertTrue(Updater.newer("0.10.0", "0.9.3"))
        assertTrue(Updater.newer("1.0", "0.9.9"))
        assertFalse(Updater.newer("0.1.0", "0.1.0"))
        assertFalse(Updater.newer("0.0.9", "0.1.0"))
        assertFalse(Updater.newer("", "0.1.0"))
    }
}
