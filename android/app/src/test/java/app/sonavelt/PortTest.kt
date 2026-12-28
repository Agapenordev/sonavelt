// The desktop's tests for the logic this app ports (library.rs, sources.rs, recommend.rs, updater.rs),
// so both versions agree on the same inputs.
package app.sonavelt

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class PortTest {
    private fun yt(id: String, artist: String, secs: Double = 200.0) = Track(id, artist, "y:$id", secs)
    private fun radio(name: String, tags: String) = Track(name, "DE · $tags", "r:http://$name")

    @Test fun m3uExport() =
        assertEquals("#EXTM3U\n#EXTINF:250,AURORA - Runaway\nhttps://www.youtube.com/watch?v=d_HlPboLRL8\n", toM3u(listOf(Track("Runaway", "AURORA", "y:d_HlPboLRL8", 249.6))))

    @Test fun stationsAreOnTheWebAndOutside() {
        fun at(url: String) = station(JSONObject().put("name", "FM").put("url_resolved", url).put("favicon", "file:///x.png").put("homepage", "https://fm.example"))
        assertEquals("https://fm.example", at("https://fm.example/live")!!.art)
        for (other in listOf("file:///sdcard/song.mp3", "content://x", "data:,", "")) assertNull(other, at(other))
        fun public(ip: String) = Outside.isPublic(java.net.InetAddress.getByName(ip))
        for (ip in listOf("127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.100.1.1", "0.0.0.0", "224.0.0.1", "::", "::1", "fe80::1",
            "fd00::1", "ff02::1", "::ffff:192.168.1.1", "64:ff9b::10.0.0.1", "2002:c0a8:101::1")) assertFalse(ip, public(ip))
        for (ip in listOf("1.1.1.1", "172.32.0.1", "100.128.0.1", "198.18.0.5", "2606:4700:4700::1111", "64:ff9b::1.1.1.1")) assertTrue(ip, public(ip))
        // nothing on this computer is asked
        val here = okhttp3.mockwebserver.MockWebServer().apply { enqueue(okhttp3.mockwebserver.MockResponse().setBody("x")); start() }
        assertNull(Outside.bytes(here.url("/").toString()))
        assertEquals(0, here.requestCount)
        here.shutdown()
    }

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

    @Test fun bothSidesAreThereUntilOneIsChosen() {
        val old = Library.json.decodeFromString<Library>("""{"settings":{}}""").settings
        assertTrue(old.sides == null && old.music && old.youtube)
        val music = Library.json.decodeFromString<Library>("""{"settings":{"sides":"Music"}}""").settings
        assertTrue(music.music && !music.youtube)
        assertTrue(old.copy(sides = Sides.YouTube).let { it.youtube && !it.music })
        // it opens on music, unless told otherwise or there is none
        assertTrue(!old.startsOnYoutube && old.copy(sides = Sides.YouTube).startsOnYoutube && old.copy(opensYoutube = true).startsOnYoutube)
        assertFalse(music.copy(opensYoutube = true).startsOnYoutube)
    }

    @Test fun pictureCacheDropsWhatWasUsedLongestAgo() {
        val dir = java.nio.file.Files.createTempDirectory("art").toFile()
        listOf("new" to 3, "old" to 1, "mid" to 2).forEach { (name, day) -> java.io.File(dir, name).apply { writeBytes(ByteArray(100)); setLastModified(day * 86_400_000L) } }
        prune(dir, 300)
        assertEquals(3, dir.list()!!.size)
        prune(dir, 250)
        assertEquals(setOf("mid", "new"), dir.list()!!.toSet())
        dir.deleteRecursively()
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
        for (t in listOf("Blue - Lottery", "Blue ft. Elton John - Sorry", "Blue, Elton John – Sorry", "Blue: Sorry", "Elton John ft. Blue - Sorry")) assertTrue(t, byArtist(yt(t, "Other"), "blue"))
        for (t in listOf("Blue Monday", "Blue Bayou", "Blue Monday - New Order")) assertFalse(t, byArtist(yt(t, "Other"), "blue"))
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

    @Test fun speedEditTitlesLoseTheirTags() {
        for ((title, song) in listOf(
            "lana del rey - summertime sadness | slowed & reverb (lyrics)" to ("lana del rey" to "summertime sadness"),
            "tame impala ~ the less i know the better ﾉ slowed + reverb ﾉ" to ("tame impala" to "the less i know the better"),
            "Glass Animals - Heat Waves ( s l o w e d + r e v e r b )" to ("Glass Animals" to "Heat Waves"),
            "b a d  r o m a n c e : ( slowed + reverb )" to ("x" to "bad romance"),
            "Lady Gaga-Judas (S L O W E D):" to ("Lady Gaga" to "Judas"),
            "Avicii - Wake Me Up ultra slowed" to ("Avicii" to "Wake Me Up"),
            "Nightcore - Rockefeller Street" to ("x" to "Rockefeller Street"),
            "Avicii - Wake Me Up" to ("Avicii" to "Wake Me Up"),
        )) assertEquals(song, cleanTitle(yt(title, "x")))
    }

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
        assertEquals("David Kushner" to true, who(bestLyrics(hits, "David Kushner", false, "Dirty Dog", 183.0)))
        // a lyrics channel uploaded it: the length still finds it
        assertEquals("David Kushner" to true, who(bestLyrics(hits, "7clouds", false, "Dirty Dog", 183.0)))
        assertNull(bestLyrics(hits, "7clouds", false, "Dirty Dog", 400.0))
        assertEquals("JMSN" to true, who(bestLyrics(hits, "", false, "Dirty Dog", null)))
        // "Marvel83' - Dirty Dog", an instrumental: another artist's song of the same length is not it
        assertNull(bestLyrics(hits, "Marvel83'", true, "Dirty Dog", 183.0))
        val versions = listOf(hit("Band", 186.0, true), hit("Band", 181.0, true))
        assertEquals(181.0, bestLyrics(versions, "Band", true, "Dirty Dog", 180.0)!!.getDouble("duration"), 0.0)
        // a slowed upload: the recording most were timed to, not the one nearest in length
        fun timed(length: Double, at: String) = JSONObject("""{"artistName":"Band","trackName":"Song","duration":$length,"syncedLyrics":"[00:$at]a"}""")
        assertEquals(237.0, usualLength(listOf(timed(241.0, "01.00"), timed(237.0, "01.00"), timed(214.0, "01.00"), timed(237.5, "01.00")), "Band", "Song")!!, 0.5)
        // three timings of one recording: the middle one
        assertEquals("[00:07.48]a", bestLyrics(listOf(timed(200.0, "10.78"), timed(200.0, "07.38"), timed(200.0, "07.48")), "Band", true, "Song", 200.0)!!.getString("syncedLyrics"))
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

    @Test fun stationsYouHeartOrKeepOnAreATaste() {
        val pop = radio("hits", "pop, top 40")
        val latin = radio("salsa", "salsa, latin")
        val brief = radio("talk", "rock")
        val lib = Library(recent = mutableListOf(pop, latin, brief), favorites = mutableListOf(latin))
        lib.listened.putAll(mapOf(pop.key to 900.0, latin.key to 10.0, brief.key to 30.0))
        assertEquals(setOf("Pop", "Latin"), taste(lib).interests.map { it.title }.toSet())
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

    @Test fun an_update_signed_with_another_key_is_refused_with_the_reason() {
        assertNull(Updater.refusal(setOf("release"), setOf("release")))
        assertTrue(Updater.refusal(setOf("debug"), setOf("release"))!!.contains("another key"))
        // unreadable: Android decides
        assertNull(Updater.refusal(null, setOf("release")))
        assertNull(Updater.refusal(setOf("release"), emptySet()))
    }

    @Test fun youtubeTitlesAreShownWithoutUploadNotes() {
        fun s(title: String, ch: String) = shown(Track(title, ch, "y:x"))
        assertEquals("Runaway" to "AURORA", s("AURORA - Runaway (Official Video)", "AURORAVEVO"))
        assertEquals("Runaway" to "AURORA", s("Runaway", "AURORA - Topic"))
        assertEquals("Top 40 Songs This Week - November 28th" to "Top Hits", s("Top 40 Songs This Week - November 28th", "Top Hits"))
        assertEquals("Song (Remix)" to "Fan", s("Song (Remix) [Lyrics]", "Fan"))
        assertEquals("(Official Video)" to "Band", s("(Official Video)", "Band"))
        assertEquals("Bohemian Rhapsody" to "Queen", s("Queen – Bohemian Rhapsody (Official Video Remastered)", "Queen Official"))
        assertEquals("Numb" to "Linkin Park", s("Numb (Official Music Video) [4K UPGRADE] – Linkin Park", "Linkin Park"))
    }

    @Test fun recentSearchesAreNewestFirstAndUnique() {
        val lib = Library()
        listOf("aurora", "daft punk", "AURORA").forEach { lib.searched(it) }
        assertEquals(listOf("AURORA", "daft punk"), lib.searches)
        assertFalse(lib.searched("https://youtu.be/x"))
        (1..10).forEach { lib.searched("q$it") }
        assertEquals(8, lib.searches.size)
        assertEquals("q10", lib.searches.first())
    }

    @Test fun searchMatches() {
        val list = listOf(yt("b", "Zed", 300.0), yt("a", "Amy", 100.0), radio("Groove Salad", "ambient"))
        assertEquals(listOf("a"), findIn(sequenceOf(list, list), "amy").map { it.title })
    }

    @Test fun lyricTimingMatchesTheRecording() {
        var t = Track("Demo Artist-Song (slowed +reverb)", "Uploader", "y:test", 267.0)
        assertEquals("Demo Artist" to "Song", cleanTitle(t))
        val hit = JSONObject().put("duration", 220.0).put("syncedLyrics", "[01:50.50]halfway\n[offset:+500]")
        val l = lyricsFrom(t, hit)
        assertTrue(l.synced)
        assertEquals(132.25, l.lines[0].first, 0.001)
        // measured on a real upload: 308 s from a 265 s song, really slowed 1.153 times
        t = t.copy(title = "lana del rey - summertime sadness (𝘴𝘭𝘰𝘸𝘦𝘥 + 𝘳𝘦𝘷𝘦𝘳𝘣)", duration = 308.0)
        assertEquals("lana del rey" to "summertime sadness", cleanTitle(t))
        val real = JSONObject().put("duration", 265.0).put("syncedLyrics", "[01:39.32]Oh, oh-oh, oh-oh")
        assertEquals(99.32 * 1.153, lyricsFrom(t, real).lines[0].first, 0.15)
        t = t.copy(title = "Song (sped-up)", duration = 180.0)
        assertEquals(90.0, lyricsFrom(t, hit).lines[0].first, 0.0)
        // a music video with a long intro: out of step, so shown unsynced
        t = t.copy(title = "Song (Official Video)")
        assertFalse(lyricsFrom(t, hit).synced)
        t = t.copy(duration = 224.0)
        assertEquals(110.0, lyricsFrom(t, hit).lines[0].first, 0.0)
    }

    @Test fun lyricsWaitOutAVideosIntroAndSkits() {
        // a 12 s intro and a 20 s skit after the first chorus; an outro changes nothing
        val parts = listOf(150.0 to 170.0, 0.0 to 12.0, 230.0 to 260.0)
        assertEquals(22.0, lyricTime(10.0, parts), 0.0)
        assertEquals(172.0, lyricTime(140.0, parts), 0.0)
        assertEquals(10.0, lyricTime(10.0, emptyList()), 0.0)
    }

    @Test fun lyricsLineUpWithTheUploadBySound() {
        // onsets of a 90 s recording; the upload opens with 6 s of something else, then plays it 1.15 times slower
        val rnd = java.util.Random(7)
        val rec = FloatArray(90 * FPS) { if (rnd.nextInt(6) == 0) rnd.nextFloat() else 0f }
        val intro = FloatArray(6 * FPS) { rnd.nextFloat() * 0.2f }
        assertEquals(1.0 to 6 * FPS, bestFit(rec, intro + rec + FloatArray(30 * FPS), null))
        val slow = stretch(rec, 1.15)
        val (ratio, lag) = bestFit(rec, intro + slow + FloatArray(30 * FPS), 1.17)!!
        assertEquals(1.15, ratio, 0.0005)
        assertEquals(6 * FPS, lag)
        // another song doesn't line up anywhere
        val other = FloatArray(150 * FPS) { if (rnd.nextInt(6) == 0) rnd.nextFloat() else 0f }
        assertNull(bestFit(rec, other, null))
        assertNull(bestFit(rec, other, 1.15))
    }

    @Test fun audioComesFromTheOriginalTrack() {
        fun f(mime: String, rate: Int, more: String = "") = """{"mimeType":"$mime","averageBitrate":$rate,"url":"u$rate"$more}"""
        val formats = listOf(f("video/mp4", 900), f("audio/webm", 130), f("audio/mp4", 128), f("audio/webm", 150, ""","isDrc":true"""), f("audio/webm", 160, ""","audioTrack":{"audioIsDefault":false}"""))
        assertEquals("u130", bestAudio(org.json.JSONObject("""{"streamingData":{"adaptiveFormats":[${formats.joinToString(",")}]}}""")))
        assertNull(bestAudio(org.json.JSONObject("""{"playabilityStatus":{"status":"LOGIN_REQUIRED"}}""")))
    }

    @Test fun spotifyLinksGiveKindAndId() {
        assertEquals("playlist" to "37i9dQZF1DXcBWIGoYBM5M", spotifyLink("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=ab12"))
        assertEquals("album" to "4yP0hdKOZPNshxUOjY0cZj", spotifyLink("open.spotify.com/intl-de/album/4yP0hdKOZPNshxUOjY0cZj"))
        assertNull(spotifyLink("https://open.spotify.com/track/abc"))
        assertNull(spotifyLink("https://example.com/playlist/abc"))
    }

    @Test fun spotifyEmbedPageGivesNameAndSongs() {
        val html = """<html><script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Road trip","coverArt":{"sources":[{"url":"https://i.scdn.co/image/small","width":60},{"url":"https://i.scdn.co/image/big","width":640}]},"trackList":[{"title":"Dreams","subtitle":"Fleetwood\u00a0Mac","duration":257800},{"title":"","subtitle":"x"}]}}}}}}</script></html>"""
        val (name, songs, cover) = spotifyEmbed(html)!!
        assertEquals("Road trip", name)
        assertEquals("https://i.scdn.co/image/big", cover)
        assertEquals(listOf(Wanted("Dreams", "Fleetwood Mac", 257.8)), songs)
        assertNull(spotifyEmbed("<html></html>"))
    }

    @Test fun playlistFilesBecomeSongs() {
        val (tracks, wanted) = fromM3u("#EXTM3U\n#EXTINF:250,AURORA - Runaway\nhttps://www.youtube.com/watch?v=d_HlPboLRL8\n#EXTINF:-1,Groove Salad\nhttp://ice.somafm.com/groovesalad\n#EXTINF:212,Daft Punk - One More Time\n/home/x/Music/one.flac\nC:\\Music\\Track 2.mp3\n")
        assertEquals(listOf("y:d_HlPboLRL8", "r:http://ice.somafm.com/groovesalad"), tracks.map { it.src })
        assertEquals("Runaway" to "AURORA", tracks[0].title to tracks[0].artist)
        assertEquals(listOf(Wanted("One More Time", "Daft Punk", 212.0), Wanted("Track 2", "", null)), wanted)
        val csv = "Track URI,Track Name,Artist Name(s),Duration (ms)\nspotify:track:1,\"Dreams, Live\",Fleetwood Mac;Stevie Nicks,257800\n,,,\n"
        assertEquals(listOf(Wanted("Dreams, Live", "Fleetwood Mac, Stevie Nicks", 257.8)), fromSpotifyCsv(csv))
        assertEquals("d_HlPboLRL8", youtubeId("https://youtu.be/d_HlPboLRL8?t=3"))
        assertNull(youtubeId("https://example.com/x"))
    }

    @Test fun youtubeNeedsAYoutubeHostAndAVParameter() {
        val (tracks, _) = fromM3u("https://stream.example.com/live?rev=abcdefghijk\nhttps://stream.example.net/live?dev=ABCDEFGHIJK\n")
        assertEquals(listOf("r:https://stream.example.com/live?rev=abcdefghijk", "r:https://stream.example.net/live?dev=ABCDEFGHIJK"), tracks.map { it.src })
        assertEquals("abcdefghijk", youtubeId("https://www.youtube.com/watch?v=abcdefghijk"))
        assertEquals("abcdefghijk", youtubeId("https://m.youtube.com/watch?feature=x&v=abcdefghijk"))
        assertEquals("abcdefghijk", youtubeId("https://youtube.com/shorts/abcdefghijk?feature=share"))
        assertNull(youtubeId("https://stream.example.com/live?v=abcdefghijk"))
    }

    @Test fun aDroppedConnectionIsAskedAgainBeforeAStationCountsAsGone() {
        val (song, station, file) = listOf("y:a", "r:http://x/", "l:content://x").map { Track("t", "a", it) }
        assertEquals(listOf(Recover.Again, Recover.Move, Recover.Tell), (0..2).map { recover(station, true, it) })
        assertEquals(listOf(Recover.Again, Recover.Tell), (0..1).map { recover(song, true, it) })
        assertEquals(listOf(Recover.Wait, Recover.Wait, Recover.Tell), listOf(recover(station, false, 1), recover(song, false, 0), recover(file, false, 0)))
    }

    @Test fun theClosestLengthWins() {
        fun pick(secs: Double?) = bestMatch(listOf(yt("live", "x", 300.0), yt("song", "x", 212.0), yt("edit", "x", 205.0)), secs)!!.title
        assertEquals("song", pick(211.0))
        assertEquals("live", pick(null))
        assertEquals("live", pick(100.0))
    }

    @Test fun everyArtistShowsBeforeAnyoneGetsASecondAlbum() {
        fun a(t: String) = AlbumPick(t, "")
        assertEquals(listOf("A1", "B1", "B2", "A2"), mixArtists(listOf(listOf(a("A1"), a("b1"), a("A2")), listOf(a("B1"), a("B2")))).map { it.title })
    }

    @Test fun artistPhotosOnlyForTheSameNameWithFans() {
        val body = JSONObject(
            """{"data":[{"id":1,"name":"KeyChange","nb_fan":6,"picture_xl":"https://x/artist/abc/1.jpg"},
            {"id":2,"name":"Lady Gaga","nb_fan":9000000,"picture_xl":"https://x/artist/def/1.jpg"},
            {"id":3,"name":"Nobody","nb_fan":5000,"picture_xl":"https://x/images/artist//1.jpg"}]}""",
        )
        assertEquals("Lady Gaga" to "https://x/artist/def/1.jpg", artistMatch(body, "lady gaga")?.let { it.name to it.photo })
        assertNull(artistMatch(body, "keychange"))
        assertNull(artistMatch(body, "nobody"))
    }

    @Test fun artistsSeveralOfYoursLeadToComeFirstAndYoursAreLeftOut() {
        fun a(id: Long, fans: Long) = ArtistInfo("a$id", "", id, fans)
        val yours = listOf(1L to "One", 2L to "Two")
        val lists = listOf(listOf(a(10, 5), a(11, 900), a(2, 1)), listOf(a(10, 5), a(12, 50)))
        assertEquals(listOf(10L to "One", 11L to "One", 12L to "Two"), rankRelated(lists, yours).map { (a, why) -> a.id to why })
    }

    @Test fun releasesAreTheBestKnownOnceEachWithoutCompilations() {
        val body = JSONObject(
            """{"data": [
            {"title": "Mayhem", "record_type": "album", "fans": 10, "release_date": "2025-09-03", "cover_xl": "https://c/2"},
            {"title": "MAYHEM", "record_type": "album", "fans": 40, "release_date": "2025-03-07", "cover_xl": "https://c/1"},
            {"title": "Hits", "record_type": "compile", "fans": 99},
            {"title": "Abracadabra", "record_type": "single", "fans": 30},
            {"title": "The Fame Monster", "record_type": "ep", "fans": 20},
            {"title": "Mayhem (Deluxe) [Remastered]", "record_type": "album", "fans": 5},
            {"title": "(Untitled)", "record_type": "single", "fans": 1}
        ]}""",
        )
        val r = releasesFrom(body, "Lady Gaga")
        assertEquals(
            listOf(Triple("MAYHEM", "Album", "2025"), Triple("Abracadabra", "Single", ""), Triple("The Fame Monster", "EP", ""), Triple("(Untitled)", "Single", "")),
            r.map { Triple(it.title, it.kind, it.year) },
        )
        assertEquals("https://c/1", r[0].cover)
    }

    @Test fun anAlbumOpensOnlyWithItsOwnSongs() {
        fun r(title: String, artist: String, year: String = "2001", kind: String = "Album") = Release(title, artist, kind, year, "$title $artist $kind")
        fun pick(found: List<Release>, artist: String, title: String) = closestRelease(found, AlbumPick(title, artist, year = "2001"))?.list
        val hits = listOf(r("Greatest Hits", "Ice Cubes"), r("Greatest Hits", "Ice Cube", "2001", "Single"), r("Greatest Hits", "Ice Cube"))
        assertEquals("Greatest Hits Ice Cube Album", pick(hits, "Ice Cube", "Greatest Hits"))
        assertNull(pick(hits, "Queen", "Greatest Hits"))
        assertNull(pick(hits, "Ice Cube", "Death Certificate"))
        val same = listOf(r("Harlequin (Deluxe)", "Lady Gaga"), r("Harlequin", "Lady Gaga & Someone"))
        assertEquals("Harlequin Lady Gaga & Someone Album", pick(same, "Lady Gaga", "Harlequin"))
        assertEquals("Harlequin (Deluxe) Lady Gaga Album", pick(same.take(1), "Lady Gaga", "Harlequin"))
        val world = listOf(r("World", "Fairouz"), r("Maverick", "Various Artists"), r("Old", "Various Artists", "1986"))
        assertNotNull(pick(world, "Fairuz", "World"))
        assertNotNull(pick(world, "Hans Zimmer", "Maverick"))
        assertNull(pick(world, "Hans Zimmer", "Old"))
    }

    @Test fun releasesSayWhoseTheyAre() {
        fun read(about: String): Triple<String, String, String>? {
            fun text(t: String) = JSONObject().put("musicResponsiveListItemFlexColumnRenderer", JSONObject("""{"text":{"runs":[{"text":"$t"}]}}"""))
            val row = JSONObject("""{"menu":{"playlistId":"OLAK5uy_a"}}""").put("flexColumns", org.json.JSONArray(listOf(text("Greatest Hits"), text(about))))
            return release(row)?.let { Triple(it.kind, it.artist, it.year) }
        }
        assertEquals(Triple("Album", "Ice Cube", "2001"), read("Album • Ice Cube • 2001"))
        assertEquals(Triple("EP", "Air", ""), read("EP • Air"))
        assertNull(read("Artist"))
    }

    // SONAVELT_LIVE=1 ./gradlew testDebugUnitTest --tests '*PortTest*'
    @Test fun albumsLive() {
        org.junit.Assume.assumeTrue("asks Deezer and YouTube Music", System.getenv("SONAVELT_LIVE") == "1")
        val cache = java.nio.file.Files.createTempDirectory("albums").toFile()
        val listed = albumsFor(cache, listOf("Lady Gaga")).first
        assertTrue(listed.size > 5)
        assertEquals(listed.map { it.title }, albumsFor(cache, listOf("Lady Gaga")).first.map { it.title })
        val songs = albumTracks(cache, AlbumPick("Greatest Hits", "Ice Cube", year = "2001"))
        assertTrue(songs.size >= 15 && songs[0].artist == "Ice Cube")
    }

    @Test fun newSongsTakeTurnsAndSkipWhatYouHave() {
        fun t(id: String) = Track(id, "x", "y:$id")
        val mix = Track("Top 40 this week", "x", "y:top", 547.0)
        val a = listOf(t("a1"), t("a2"), t("a3"))
        val b = listOf(t("b1"), t("a1"), mix, t("b2"))
        assertEquals(listOf("a1", "b1", "a3", "b2"), fresh(listOf(a, b), setOf(t("a2").key)).map { it.title })
    }

    @Test fun groupsKeepSongOrderAndPutTheBiggestFirst() {
        val songs = listOf(Track("a", "One", "y:a"), Track("b", "Two", "y:b"), Track("c", "Two", "y:c"), Track("d", "", "y:d"))
        val g = group(songs) { t -> t.artist.takeIf { it.isNotEmpty() }?.let { it.lowercase() to it } }
        assertEquals(listOf("Two", "One"), g.map { it.first })
        assertEquals(listOf("b", "c"), g[0].second.map { it.title })
    }

    @Test fun theSingerIsTheSideOfTheDashYouKnow() {
        fun y(title: String, ch: String) = Track(title, ch, "y:x")
        assertEquals("Lady Gaga", singer(y("Lady Gaga - Applause (slowed + reverb)", "veil")))
        assertEquals("Daft Punk", singer(y("Daft Punk - Get Lucky ft. Pharrell Williams", "Daft Punk")))
        assertEquals("Kordhell", singer(y("Kordhell x Scarlxrd - Live Another Day", "Kordhell")))
        assertEquals("AURORA", singer(y("Runaway", "AURORA - Topic")))
        val songs = listOf(
            y("Lady Gaga - Applause (slowed + reverb)", "veil"),
            y("lady gaga - applause // slowed + reverb", "darkedxz"),
            y("poker face - lady gaga ( slowed + reverb )", "v e i l"),
            y("lady gaga-applause (slowed +reverb)", "aqua.noir7"),
            y("Timecop1983 - On the Run", "Timecop1983"),
            y("Ocean Drive - Night Ride", "someone"),
        )
        val known = singers(songs)
        assertEquals(listOf("lady gaga", "lady gaga", "lady gaga", "lady gaga", "timecop1983", "ocean drive"), songs.map { singer(it, known).lowercase() })
        assertEquals("JAY-Z", singer(y("Jay-Z Empire State", "JAY-Z"), known))
        assertEquals("Daddy Yankee", singer(y("Con Calma - Daddy Yankee & Snow (Lyrics)", "Musical Reality"), known))
        assertEquals("Born This Way", withoutEdition("Born This Way (International Special Edition Version)"))
    }

    @Test fun releaseNotesAndThisVersionsChanges() {
        val log = "# Changelog\n\n## 0.7.0\n\n- Discover\n- Notifications\n\n## 0.6.0\n- Older\n"
        assertEquals(listOf("Discover", "Notifications"), Updater.changes(log, "0.7.0"))
        assertEquals(emptyList<String>(), Updater.changes(log, "0.5.0"))
        assertEquals(listOf("Faster albums"), Updater.notes("## What's changed\n* Faster albums by @someone in https://x/1\n"))
        // every version says what changed: the build put this version's lines in
        assertTrue(Updater.whatsNew.isNotEmpty())
    }

    @Test fun aLogoOnWhiteComesOffIt() {
        val white = argb(255, 255, 255)
        val img = Px(64, 64, IntArray(64 * 64) { i ->
            val d = Math.hypot(i % 64 - 31.5, i / 64 - 31.5)
            if (d >= 10 && d < 26) argb(250, 140, 20) else white
        })
        val fitted = fitLogo(img)!!
        assertTrue("a dark tile, not a white one", (fitted[0, 0] shr 16 and 255) < 60)
    }

    @Test fun picturesToTheEdgeStayAndSmudgesAreLeftOut() {
        val photo = Px(64, 64, IntArray(64 * 64) { i -> val (x, y) = i % 64 to i / 64; argb((x * 37 + y * 91) % 256, (x * 11) % 256, (y * 53) % 256) })
        assertTrue(fitLogo(photo)!!.p.contentEquals(photo.p))
        assertNull(fitLogo(Px(128, 128, IntArray(128 * 128) { i -> argb(i % 128, i / 128, 120) })))
        assertNull(fitLogo(Px(64, 64, IntArray(64 * 64) { argb(250, 214, 90) })))
    }

    @Test fun offtopicSegmentsOnlyForThisVideo() {
        val json = org.json.JSONArray("""[{"videoID":"abc","segments":[{"segment":[0.0,12.5],"actionType":"skip"},{"segment":[30,30.5],"actionType":"skip"},{"segment":[40,60],"actionType":"mute"}]},{"videoID":"other","segments":[{"segment":[1,90],"actionType":"skip"}]}]""")
        assertEquals(listOf(0.0 to 12.5), segmentsOf(json, "abc"))
    }

    @Test fun `home renews itself and keeps its picks when offline`() {
        val shelf = { name: String -> Shelf(name, "", emptyList()) }
        val picks = Home(nowSecs(), listOf(shelf("Made for you"), shelf("Stations")))
        val offline = Home(nowSecs(), listOf(shelf("Stations")))
        assertFalse(picks.due())
        assertTrue(picks.copy(madeAt = nowSecs() - 1801).due())
        assertTrue(offline.due())
        assertSame(picks, offline.orKeep(picks))
        assertSame(picks, picks.orKeep(offline))
        assertSame(offline, offline.orKeep(Home()))
    }

    @Test fun whatFollowsTheQueueIsNewAndMixed() {
        fun t(title: String, secs: Double = 200.0) = yt(title, title.substringBefore(" - "), secs)
        val lib = Library()
        lib.recent += t("Artist - Heard")
        lib.feedback.hiddenArtists += "nope"
        val mix = listOf(
            t("Artist - Playing (Official Video)"), t("Artist - Heard [Lyrics]"), t("Nope - Song"), t("Other - Two hours of rain", 7200.0),
            t("Artist - One"), t("Artist - One (Audio)"), t("Artist - Two"), t("Artist - Three"), t("Artist - Four"), t("Other - Five"),
        )
        assertEquals(listOf("Artist - One", "Artist - Two", "Artist - Three", "Other - Five"), followUps(mix, lib, listOf(t("Artist - Playing"))).map { it.title })
    }

    @Test fun videoIsTheLargestThatFitsAndVp9First() {
        fun f(mime: String, w: Int, h: Int, name: String) = """{"mimeType":"$mime","width":$w,"height":$h,"url":"$name"}"""
        val (vp9, avc) = """video/webm; codecs=\"vp9\"""" to """video/mp4; codecs=\"avc1.4d401f\""""
        val answer = JSONObject("""{"streamingData":{"adaptiveFormats":[${listOf(
            f(avc, 1920, 1080, "avc1080"), f(avc, 1280, 720, "avc720"), f(vp9, 720, 1280, "upright720"),
            f("""video/webm; codecs=\"vp09.02.51\"""", 1280, 720, "hdr"), f("""audio/webm; codecs=\"opus\"""", 0, 0, "sound"),
        ).joinToString()}]}}""")
        assertEquals(listOf("upright720", "avc720"), bestVideo(answer, 720).map { it.url })
        assertEquals("the smallest there is", 1, bestVideo(answer, 144).size)
        val all = bestVideo(answer, QUALITY_MOST)
        assertEquals(listOf(720, 1080, 720, 720), listOf(0, 1440, 1000, 144).map { pictureFor(all, it)!!.height })
    }

    @Test fun linksToVideosAreRecognized() {
        for (l in listOf("https://www.youtube.com/watch?v=abcdefghi_1&t=10", "https://youtu.be/abcdefghi_1?si=x", " https://m.youtube.com/watch?list=PL1&v=abcdefghi_1 ", "https://youtube.com/shorts/abcdefghi_1"))
            assertEquals(l, "abcdefghi_1", videoId(l))
        for (l in listOf("abcdefghi_1", "https://example.com/watch?v=abcdefghi_1", "https://www.youtube.com/@channel", "https://youtu.be/short")) assertNull(l, videoId(l))
    }

    @Test fun aLengthIsReadAndLiveHasNone() {
        assertEquals(440.0, seconds("7:20")!!, 0.0)
        assertEquals(3723.0, seconds("1:02:03")!!, 0.0)
        assertNull(seconds("LIVE"))
        assertNull(seconds(""))
        assertEquals(listOf("7:20", "1:02:03"), listOf(fmtTime(440.0), fmtTime(3723.0)))
    }

    @Test fun searchResultsBecomeClipsOnceAndWithoutThoseNotBegun() {
        fun video(id: String, length: String) = """{"videoRenderer":{"videoId":"$id","title":{"runs":[{"text":"A "},{"text":"title"}]},"lengthText":{"simpleText":"$length"},
            "ownerText":{"runs":[{"text":"Someone","navigationEndpoint":{"browseEndpoint":{"browseId":"UCx"}}}]},"shortViewCountText":{"simpleText":"1.2M views"},"publishedTimeText":{"simpleText":"3 years ago"}}}"""
        val more = """{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"next"}}}}"""
        val r = found(JSONObject("""{"a":[${video("aaaaaaaaaaa", "1:00")},${video("bbbbbbbbbbb", "")},${video("aaaaaaaaaaa", "1:00")},$more]}"""))
        assertEquals(listOf(Clip("aaaaaaaaaaa", "A title", "Someone", "UCx", null, "1.2M views", "3 years ago", 60.0)), r.clips)
        assertEquals("next", r.more)
    }

    @Test fun aLiveStreamIsListedWithWhoIsWatching() {
        val found = found(JSONObject("""{"a":[{"videoRenderer":{"videoId":"aaaaaaaaaaa","title":{"simpleText":"News"},"badges":[{"metadataBadgeRenderer":{"style":"BADGE_STYLE_TYPE_LIVE_NOW"}}],
            "shortViewCountText":{"runs":[{"text":"622"},{"text":" watching"}]}}}]}""")).clips.single()
        assertEquals(listOf(true, 0.0, "622 watching"), listOf(found.live, found.length, found.views))
        val c = fromLockup(JSONObject("""{"contentId":"aaaaaaaaaaa","contentType":"LOCKUP_CONTENT_TYPE_VIDEO",
            "contentImage":{"x":[{"thumbnailBadgeViewModel":{"text":"LIVE","badgeStyle":"THUMBNAIL_OVERLAY_BADGE_STYLE_LIVE"}}]},
            "metadata":{"lockupMetadataViewModel":{"title":{"content":"News"},"metadata":{"rows":[{"metadataParts":[{"text":{"content":"Someone"}}]},{"metadataParts":[{"text":{"content":"2.9K watching"}}]}]}}}}"""))!!
        assertEquals(listOf(true, "Someone", "2.9K watching"), listOf(c.live, c.channel, c.views))
        // over by the next start: it isn't kept as live
        assertFalse(Library.json.decodeFromString<Clip>(Library.json.encodeToString(c)).live)
    }

    @Test fun onlyABroadcastThatIsOnHasAList() {
        fun answer(live: Boolean, url: String) = JSONObject("""{"videoDetails":{"isLive":$live},"streamingData":{"hlsManifestUrl":"$url"}}""")
        assertEquals("https://manifest.googlevideo.com/a", liveList(answer(true, "https://manifest.googlevideo.com/a")))
        assertNull(liveList(answer(false, "https://manifest.googlevideo.com/a")))
        assertNull(liveList(answer(true, "http://elsewhere/")))
        assertNull(liveList(JSONObject("{}")))
    }

    @Test fun aRelatedVideoIsReadFromItsLabels() {
        val c = fromLockup(JSONObject("""{"contentId":"aaaaaaaaaaa","contentType":"LOCKUP_CONTENT_TYPE_VIDEO","contentImage":{"x":[{"thumbnailBadgeViewModel":{"text":"5:01"}}]},
            "metadata":{"lockupMetadataViewModel":{"title":{"content":"Title"},"metadata":{"rows":[{"metadataParts":[{"text":{"content":"Someone"}}]},{"metadataParts":[
            {"text":{"content":"3.7M"},"accessibilityLabel":"3.7 million views"},{"text":{"content":"4y ago"},"accessibilityLabel":"4 years ago"}]}]}}}}"""))
        assertEquals(Clip("aaaaaaaaaaa", "Title", "Someone", "", null, "3.7M views", "4 years ago", 301.0), c)
    }

    @Test fun aVideoBySeveralChannelsIsTheFirstOnes() {
        fun one(id: String, name: String) = """{"listItemViewModel":{"title":{"content":"$name","commandRuns":[{"onTap":{"browseEndpoint":{"browseId":"$id"}}}]},
            "subtitle":{"content":"\u200e\u2068@one\u2069 \u2022 \u206812M subscribers\u2069"},"leadingAccessory":{"avatarViewModel":{"image":{"sources":[{"url":"https://a.example/p.jpg"}]}}}}}"""
        assertEquals(Channel(a24, "One", "https://a.example/p.jpg", subscribers = "12M subscribers"), maker(JSONObject("""{"navigationEndpoint":{"listItems":[${one(a24, "One")},${one(b24, "Two")}]}}""")))
    }

    @Test fun descriptionLinksKeepTheirPlaceAfterAnEmoji() {
        fun watch(id: String) = """{"innertubeCommand":{"watchEndpoint":{"videoId":"$id","startTimeSeconds":62}}}"""
        val web = """{"innertubeCommand":{"urlEndpoint":{"url":"https://www.youtube.com/redirect?event=x&q=https%3A%2F%2Fexample.com%2Fa"}}}"""
        val (text, links) = described(JSONObject("""{"content":"\uD83D\uDE00 1:02 part, example.com/a","commandRuns":[{"startIndex":3,"length":4,"onTap":${watch("aaaaaaaaaaa")}},
            {"startIndex":14,"length":13,"onTap":$web},{"startIndex":400,"length":5,"onTap":${watch("aaaaaaaaaaa")}}]}"""), "aaaaaaaaaaa")
        assertEquals(listOf("1:02" to Link.Time(62.0), "example.com/a" to Link.Web("https://example.com/a")), links.map { (r, l) -> text.substring(r) to l })
    }

    @Test fun onlyWebLinksLeaveTheApp() {
        assertNull(outside("https://www.youtube.com/redirect?q=file%3A%2F%2F%2Fetc"))
        assertNull(outside("javascript:alert(1)"))
        assertEquals("https://example.com", outside("https://example.com"))
    }

    @Test fun everyPageIsOnOneSideAndSettingsOnBoth() {
        assertEquals(listOf(true, true, true, false, null), listOf(View.Videos, View.Watched, View.Watch(Clip("a")), View.Home, View.Settings).map { it.videos })
    }

    @Test fun aFeedMixesYourChannelsWithWhatIsNearYourVideos() {
        fun clip(id: String, by: String = id) = Clip(id, channelId = by)
        val own = listOf(clip("new1", "mine"), clip("new2", "mine"))
        val related = listOf(listOf(clip("a"), clip("b"), clip("both"), clip("new1", "mine")), listOf(clip("c"), clip("both"), clip("far", "watched")))
        val got = blend(own, related, mapOf("watched" to 1.0)).map { it.id }
        // yours first, then what's beside two of your videos, then what's by a channel you watch; the second of one channel last
        assertEquals(listOf("new1", "both", "far"), got.take(3))
        assertEquals("new2", got.last())
        // no Shorts, and what's far down only from a channel you watch
        val long = List(12) { clip("$it") } + clip("popular") + clip("yours", "watched")
        val near = blend(emptyList(), listOf(listOf(clip("s").copy(length = 30.0), clip("t").copy(title = "A #Shorts")) + long), mapOf("watched" to 1.0)).map { it.id }
        assertTrue("yours" in near && "popular" !in near && "s" !in near && "t" !in near)
        assertEquals(got.distinct(), got)
        assertEquals(emptyList<Clip>(), blend(emptyList(), emptyList(), emptyMap()))
    }

    @Test fun theFeedStartsFromYourHistoryLikesAndChannels() {
        val lib = Library().apply {
            // a Short, one left at once and one that may be either say nothing
            watched.addAll(listOf(Clip("x1", channelId = "x", length = 40.0), Clip("x2", channelId = "x", length = 900.0, stopped = 5.0), Clip("x3", channelId = "x")))
            repeat(30) { watched.add(Clip("w$it", channelId = "often", length = 600.0)) }
            liked.add(Clip("liked", channelId = "once"))
            disliked.add("w1")
            channels.add(Channel("sub"))
        }
        val got = seeds(lib, listOf(Clip("new")), emptySet())
        assertEquals("w0", got.first())
        assertEquals(5, got.size)
        assertTrue("liked" in got && "new" in got && "w1" !in got)
        assertTrue(got.any { it.drop(1).toIntOrNull().let { n -> n != null && n >= 15 } })
        // each only once, until none are left
        assertTrue(seeds(lib, emptyList(), got.toSet()).none { it in got })
        assertEquals(emptyList<String>(), seeds(Library(), emptyList(), emptySet()))
        val close = closeness(lib)
        assertTrue("x" !in close)
        val now = 100 * 86400L
        fun new(id: String, by: String, days: Int, length: Double = 600.0) = Clip(id, channelId = by, length = length, published = now - days * 86400L)
        val news = newsFor(listOf(new("other", "z", 1), new("often", "often", 3), new("old", "often", 70), new("short", "often", 0, 50.0)), close, now)
        assertEquals(listOf("often", "other"), news.map { it.id })
        assertTrue(close["often"]!! > close["sub"]!! && close["sub"]!! > close["once"]!!)
    }

    @Test fun aChannelIsKnownByItsLink() {
        fun own(s: String) = channelLink(s)?.removePrefix("https://www.youtube.com/")
        assertEquals(listOf("@name", "@name", "channel/UCx"), listOf(" @name ", "https://youtube.com/@name/playlists?view=1", "https://www.youtube.com/channel/UCx/videos").map(::own))
        for (no in listOf("", "@", "@a b", "name", "https://www.youtube.com/", "https://www.youtube.com/watch?v=aaaaaaaaaaa", "https://example.com/@name")) assertNull(no, own(no))
    }

    @Test fun aFilterIsWrittenAsYouTubeReadsIt() {
        assertEquals(listOf("EgIQAQ==", "EgQIBBAB"), listOf(Filter().params(), Filter(date = 3).params()))
        assertEquals("CAMSCRABGAJwAcgBAQ==", Filter(length = 3, popular = true, features = 0b1010).params())
        assertTrue(Filter(length = 4).fits(Clip("a", length = 3600.0)) && !Filter(length = 4).fits(Clip("a", length = 1500.0)))
    }

    @Test fun theHistoryIsByDayWithItsShortsApart() {
        val zone = java.time.ZoneId.of("Europe/Berlin")
        val today = java.time.LocalDate.of(2026, 12, 23)
        fun at(day: String) = java.time.LocalDate.parse(day).atTime(0, 30).atZone(zone).toEpochSecond()
        assertEquals(listOf("Today", "Yesterday", "Monday", "Dec 16", "Dec 31, 2025"), listOf("2026-12-23", "2026-12-22", "2026-12-21", "2026-12-16", "2025-12-31").map { dayName(at(it), today, zone) })
        val clips = listOf(
            Clip("a", "Cats", length = 600.0, seen = at("2026-12-23")), Clip("b", "Dogs", length = 30.0),
            Clip("c", "More cats", "Zoo", length = 600.0, stopped = 100.0, seen = at("2026-12-22")), Clip("d", "Birds"),
        )
        fun shown(kind: Kind, find: String = "") = days(clips, kind, find, today, zone).map { d -> Triple(d.name, d.videos.map { it.id }, d.shorts.map { it.id }) }
        val none = emptyList<String>()
        assertEquals(listOf(Triple("Today", listOf("a"), none), Triple("Yesterday", listOf("c"), listOf("b")), Triple("Earlier", listOf("d"), none)), shown(Kind.All))
        assertEquals(listOf(Triple("Yesterday", none, listOf("b"))), shown(Kind.Shorts))
        assertEquals(listOf(Triple("Yesterday", listOf("c"), none)), shown(Kind.Unfinished))
        assertEquals(listOf(Triple("Yesterday", listOf("c"), none)), shown(Kind.All, "cats zoo"))
        // what's brought in later finds its place, and fills in when what was there was watched
        val lib = Library().apply { watched += listOf(Clip("new", seen = 50), Clip("old")) }
        lib.bring(Brought(watched = listOf(Clip("mid", seen = 40), Clip("old", seen = 10))))
        assertEquals(listOf("new" to 50L, "mid" to 40L, "old" to 10L), lib.watched.map { it.id to it.seen })
    }

    @Test fun datesAreReadAsGoogleWritesThem() {
        val zone = java.time.ZoneId.of("Europe/Berlin")
        val noon = java.time.Instant.parse("2026-12-23T12:27:11Z").epochSecond
        for (s in listOf("Dec 23, 2026, 1:27:11\u202fPM CET", "23 Dec 2026, 13:27:11 CET", "23.12.2026, 13:27:11 MEZ")) assertEquals(s, noon, written(s, zone))
        for (s in listOf("", "Jan 1", "Watched 2024", "99.99.2024, 1:2:3")) assertNull(written(s, zone))
        val e = assertThrows(java.io.IOException::class.java) { readTakeout("playlists.csv", "Playlist ID,Add new videos to top,Playlist Title (Original),Language,Created,Updated,Order,Visibility\nPLabc,False,Trips,,2023-01-01,2023-01-01,Manual,Private\n".byteInputStream()) }
        assertTrue(e.message!!.startsWith("This file only has the names"))
    }

    @Test fun watchedVideosAreKept() {
        val lib = Library().apply { watched.add(Clip("aaaaaaaaaaa", "Title", avatar = "https://example.com/a.jpg", length = 60.0)) }
        assertEquals(lib.watched, Library.json.decodeFromString<Library>(Library.json.encodeToString(lib)).watched)
    }

    private val a24 = "UCaaaaaaaaaaaaaaaaaaaaaa"
    private val b24 = "UCbbbbbbbbbbbbbbbbbbbbbb"

    @Test fun aChannelsFeedIsRead() {
        val c = parseFeed("""<feed><title>Videos</title><entry><id>yt:video:aaaaaaaaaaa</id><yt:videoId>aaaaaaaaaaa</yt:videoId>
            <yt:channelId>$a24</yt:channelId><title>Salt &amp; &quot;pepper&quot;</title><author><name>Someone</name></author>
            <published>2026-12-15T14:00:01+00:00</published><media:group><media:title>x</media:title>
            <media:statistics views="1383287"/></media:group></entry><entry><title>broken</title></entry></feed>""").single()
        assertEquals(Clip("aaaaaaaaaaa", "Salt & \"pepper\"", "Someone", a24, views = "1.3M views", published = 1_797_343_201), c)
        assertEquals("2 hours ago", c.aged(1_797_343_201 + 7300))
    }

    @Test fun timesAndCountsInWords() {
        assertEquals(listOf("just now", "1 minute ago", "1 day ago", "1 week ago", "1 year ago"), listOf(5L, 60, 86_400, 86_400 * 8, 86_400 * 400).map { Clip("a", published = 1).aged(1 + it) })
        assertEquals(listOf("999", "1K", "1.4K", "23K", "2M", "34M"), listOf(999L, 1000, 1499, 23_456, 2_000_000, 34_567_890).map(::short))
        assertEquals(listOf("1.8B views", "No views"), listOf("1,848,951,425 views", "No views").map(::brief))
    }

    @Test fun commentsAreReadWithTheirRepliesAndMarks() {
        fun more(t: String) = """{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"$t"}}}}"""
        fun body(id: String) = """{"payload":{"commentEntityPayload":{"properties":{"commentId":"$id","content":{"content":"At 1:02","commandRuns":[{"startIndex":3,"length":4,"onTap":{"innertubeCommand":{"watchEndpoint":{"videoId":"abcdefghijk","startTimeSeconds":62}}}}]},"publishedTime":"1 day ago"},
            "author":{"displayName":"@me","channelId":"UCx","isCreator":true},"toolbar":{"likeCountNotliked":"12"}}}}"""
        val c = parseComments(JSONObject("""{"items":[{"continuationItems":[{"commentsHeaderRenderer":{"countText":{"runs":[{"text":"1,946"},{"text":" Comments"}]},
            "sortMenu":{"subMenuItems":[{"title":"Top","serviceEndpoint":{"continuationCommand":{"token":"top"}}}]}}}]},
            {"continuationItems":[{"commentThreadRenderer":{"replies":{"commentRepliesRenderer":{"contents":[${more("replies")}],"viewReplies":{"buttonRenderer":{"text":{"runs":[{"text":"3 replies"}]}}}}},
            "commentViewModel":{"commentViewModel":{"commentId":"a","toolbarStateKey":"ka","pinnedText":"Pinned"}}}},${more("next")}]}],
            "mutations":[${body("a")},{"payload":{"engagementToolbarStateEntityPayload":{"key":"ka","heartState":"TOOLBAR_HEART_STATE_HEARTED"}}}]}"""), "abcdefghijk")
        assertEquals(listOf("1,946", "next", listOf("Top" to "top")), listOf(c.count, c.more, c.orders))
        assertEquals(listOf(Comment("a", "@me", "UCx", null, "At 1:02", listOf(3..6 to Link.Time(62.0)), "1 day ago", "12", "3 replies" to "replies", pinned = true, creator = true, heart = true)), c.list)
        val replies = parseComments(JSONObject("""{"continuationItems":[{"commentViewModel":{"commentId":"b"}}],"mutations":[${body("b")}]}"""), "abcdefghijk")
        assertEquals(listOf(1, null), listOf(replies.list.size, replies.more))
    }

    private fun comment(id: String) = Comment(id, replies = "1 reply" to "r$id")

    @Test fun commentsGoOnAndChangeOrder() {
        val t = Talk()
        assertEquals("first", t.ask(Part.Order(0), "first"))
        assertNull("already on its way", t.ask(Part.Order(0), "first"))
        t.answer(Part.Order(0), Result.success(Comments("5", listOf(comment("a")), "m", listOf("Top" to "top", "Newest" to "new"))))
        assertEquals("m", t.ask(Part.More, "first"))
        t.answer(Part.More, Result.success(Comments(list = listOf(comment("a"), comment("b")))))
        assertEquals(listOf(2, null), listOf(t.all.list.size, t.ask(Part.More, "first")))
        assertEquals("new", t.ask(Part.Order(1), "first"))
        t.answer(Part.Order(1), Result.success(Comments(list = listOf(comment("b")))))
        assertEquals(listOf(1, "5", 2, 1), listOf(t.order, t.all.count, t.all.orders.size, t.all.list.size))
    }

    @Test fun repliesAreAskedForOnceAndGoOn() {
        val t = Talk().apply { ask(Part.Order(0), "first"); answer(Part.Order(0), Result.success(Comments(list = listOf(comment("a"))))) }
        val part = Part.Replies("a")
        assertTrue(t.fold("a"))
        assertEquals("ra", t.ask(part, ""))
        assertNull(t.ask(part, ""))
        t.answer(part, Result.success(Comments(list = listOf(comment("x")), more = "more")))
        assertEquals("more", t.ask(part, ""))
        assertFalse("closed, and there when opened again", t.fold("a") || t.fold("a"))
    }

    @Test fun subtitlesAreReadAndShownByTime() {
        val cues = parseSubtitles("""<?xml version="1.0"?><transcript><text start="0.5" dur="2">Don&amp;#39;t
 stop</text><text start="2" dur="3">two</text><text start="4" dur="1"> </text><text start="9" dur="1">last</text></transcript>""")
        fun shown(at: Double) = cuesAt(cues, at).map { it.text }
        for (t in listOf(0.1, 6.0, 20.0)) assertEquals(emptyList<String>(), shown(t))
        assertEquals(listOf("Don't\nstop"), shown(1.0))
        assertEquals(listOf("Don't\nstop", "two"), shown(2.2))
        assertEquals(listOf("two"), shown(3.0))
        assertEquals(listOf("last"), shown(9.0))
        assertEquals(emptyList<Cue>(), cuesAt(emptyList(), 1.0))
    }

    @Test fun yourLanguageIsFoundAgainInTheSameKindFirst() {
        val all = listOf(Caption("de"), Caption("en", auto = true), Caption("en-GB"))
        assertEquals("en-GB", pickCaption(all, "en")?.lang)
        assertEquals("en", pickCaption(all.take(2), "en-US")?.lang)
        assertEquals("en:auto", pickCaption(all, "en:auto")?.key)
        assertNull(pickCaption(all, "fr"))
        assertNull(pickCaption(all, ""))
    }

    private fun brought(vararg files: Pair<String, String>) = Takeout().apply { files.forEach { (name, text) -> take(name, text) } }.all()
    private fun ids(clips: List<Clip>) = clips.map { it.id }

    @Test fun channelsAreReadFromEveryKindOfFile() {
        val both = listOf(Channel(a24, "One, \"two\""), Channel(b24, "Three & four"))
        val csv = "Channel Id,Channel Url,Channel Title\n$a24,http://www.youtube.com/channel/$a24,\"One, \"\"two\"\"\"\n$b24,http://www.youtube.com/channel/$b24,Three & four\n\n"
        val opml = """<opml><outline text="x"><outline text="One, &quot;two&quot;" type="rss" xmlUrl="https://www.youtube.com/feeds/videos.xml?channel_id=$a24"/>
            <outline title="Three &amp; four" xmlUrl="https://www.youtube.com/feeds/videos.xml?channel_id=$b24"/></outline></opml>"""
        val newpipe = """{"app_version":"0.27","subscriptions":[{"service_id":0,"url":"https://www.youtube.com/channel/$a24","name":"One, \"two\""},
            {"service_id":1,"url":"https://soundcloud.com/x","name":"No"},{"service_id":0,"url":"https://www.youtube.com/channel/$b24","name":"Three & four"}]}"""
        val freetube = """{"_id":"allChannels","subscriptions":[{"id":"$a24","name":"One, \"two\""}]}
{"subscriptions":[{"id":"$b24","name":"Three & four"},{"id":"$a24","name":"again"}]}"""
        for (text in listOf(csv, opml, newpipe, freetube)) assertEquals(both, brought("x" to text).channels)
        val zip = java.io.ByteArrayOutputStream()
        java.util.zip.ZipOutputStream(zip).use { z ->
            for ((name, text) in listOf("Takeout/comments.csv" to "Comment ID,Channel ID\nx,$a24", "Takeout/abos.csv" to csv, "Takeout/playlists/Trips-videos.csv" to "Video ID,Time\naaaaaaaaaaa,2023-07-17T17:52:49+00:00\n")) { z.putNextEntry(java.util.zip.ZipEntry(name)); z.write(text.toByteArray()) }
        }
        val all = readTakeout("takeout.zip", zip.toByteArray().inputStream())
        assertEquals(both to listOf("Trips" to listOf(Clip("aaaaaaaaaaa"))), all.channels to all.lists)
        assertEquals(both, readTakeout("x.csv", csv.byteInputStream()).channels)
        assertThrows(java.io.IOException::class.java) { readTakeout("x", "".byteInputStream()) }
    }

    @Test fun otherTablesOfAnExportAreNothingOfYours() {
        for (s in listOf("Comment ID,Channel ID,Text\nx,$a24,hello\n$a24,2024-01-01,hello", "Video ID,Approx Duration (ms),Title\naaaaaaaaaaa,1234,Mine", "", "{\"a\":1}", "{broken", "<html><body>hi</body></html>")) assertEquals(s, Brought(), brought("x.csv" to s))
    }

    @Test fun playlistsComeWithTheirOwnNames() {
        fun table(vararg ids: String) = ids.fold("Video ID,Playlist Video Creation Timestamp\n") { s, id -> "$s$id,2023-07-17T17:52:49+00:00\n" }
        val b = brought(
            "Takeout/YouTube/playlists/Rock_Pop-videos.csv" to table("aaaaaaaaaaa", "bbbbbbbbbbb", "aaaaaaaaaaa"),
            "Takeout/YouTube/playlists/Trip-to - Oslo-videos.csv" to table("ccccccccccc"),
            "Takeout/YouTube/playlists/Watch later-videos.csv" to table("ddddddddddd"),
            "Takeout/YouTube/playlists/playlists.csv" to "Playlist ID,Add new videos to top,Playlist Title (Original),Language,Created,Updated,Order,Visibility\nPLabc,False,Rock/Pop,,2023-01-01,2023-01-01,Manual,Private\n",
        )
        assertEquals(listOf("Rock/Pop" to listOf("aaaaaaaaaaa", "bbbbbbbbbbb"), "Trip-to - Oslo" to listOf("ccccccccccc")), b.lists.map { (n, c) -> n to ids(c) })
        assertEquals(listOf("ddddddddddd"), ids(b.later))
        val listed = brought("Watch later-videos.csv" to table("ddddddddddd"), "playlists.csv" to "Playlist ID,Add new videos to top,Playlist Title (Original),Playlist Title (Original) Language,Playlist Create Timestamp,Playlist Update Timestamp,Playlist Video Order,Playlist Visibility\nPLaaaaaaaaaaa,True,Watch later,en_US,2026-01-01T00:00:00+00:00,2026-01-01T00:00:00+00:00,Manual,Private\n\n")
        assertEquals(0 to listOf("ddddddddddd"), listed.lists.size to ids(listed.later))
        // before 2023 a table told about its playlist first
        val old = "Playlist Id,Channel Id,Time Created,Time Updated,Title,Description,Visibility\nPLabc,UCx,2020-01-01 00:00:00 UTC,2020-01-01,Old,,Private\n\nVideo Id,Time Added\naaaaaaaaaaa,2020-01-01 00:00:00 UTC\n"
        assertEquals("Old", brought("Old.csv" to old).lists[0].first)
        // another language: every table ends the same way
        val de = brought("A-B-Filme.csv" to table("aaaaaaaaaaa"), "C-Filme.csv" to table("bbbbbbbbbbb"), "Später ansehen-Filme.csv" to table("ccccccccccc"))
        assertEquals(Triple("A-B", "C", 1), Triple(de.lists[0].first, de.lists[1].first, de.later.size))
    }

    @Test fun historyIsReadAsAPageAndAsJson() {
        val page = """<html><div class="outer-cell mdl-cell"><p class="mdl-typography--title">YouTube<br></p><div class="content-cell">Watched <a href="https://www.youtube.com/watch?v=aaaaaaaaaaa">Tom &amp; Jerry</a><br><a href="https://www.youtube.com/channel/$a24">Toons</a><br>Jan 1</div></div>
            <div class="outer-cell"><p class="mdl-typography--title">YouTube Music<br></p>Watched <a href="https://www.youtube.com/watch?v=bbbbbbbbbbb">Song</a></div>
            <div class="outer-cell"><p>YouTube</p>Watched <a href="https://www.youtube.com/watch?v=ccccccccccc">Buy</a> From Google Ads</div>
            <div class="outer-cell"><p>YouTube</p>Watched <a href="https://www.youtube.com/watch?v=ddddddddddd">https://www.youtube.com/watch?v=ddddddddddd</a></div></html>"""
        assertEquals(listOf(Clip("aaaaaaaaaaa", "Tom & Jerry", "Toons", a24)), brought("watch-history.html" to page).watched)
        fun line(id: String, title: String) = """{"header":"YouTube","title":"$title","titleUrl":"https://www.youtube.com/watch?v=$id","subtitles":[{"name":"Toons","url":"https://www.youtube.com/channel/$a24"}]}"""
        fun json(all: List<String>) = brought("watch-history.json" to all.joinToString(",", "[", "]")).watched
        assertEquals(listOf(Clip("aaaaaaaaaaa", "One", "Toons", a24), Clip("bbbbbbbbbbb", "One two", "Toons", a24)), json(listOf(line("aaaaaaaaaaa", "Watched One"), line("bbbbbbbbbbb", "Watched One two"))))
        val german = json(List(30) { line("aaaaaaaaa%02d".format(it), "${if (it % 2 == 0) "Eins" else "Zwei"} mal angesehen") })
        assertEquals(Triple(30, "Eins", "Zwei"), Triple(german.size, german[0].title, german[1].title))
        // one cut short still gives what it holds
        assertEquals(1, brought("watch-history.json" to "[" + line("aaaaaaaaaaa", "Watched One") + ",{\"title\":\"Wat").watched.size)
    }

    @Test fun otherAppsBringPlaylistsAndHistory() {
        val b = brought("freetube-playlists.db" to """{"playlistName":"Trips","videos":[{"videoId":"aaaaaaaaaaa","title":"Oslo","author":"Me","lengthSeconds":61}]}
            {"playlistName":"Empty","videos":[]}""")
        assertEquals(listOf("Trips" to listOf(Clip("aaaaaaaaaaa", "Oslo", "Me", length = 61.0))), b.lists)
        val w = brought("freetube-history.db" to """{"videoId":"aaaaaaaaaaa","title":"Old","timeWatched":5,"watchProgress":30.5,"lengthSeconds":60}
            {"videoId":"bbbbbbbbbbb","title":"New","timeWatched":9}""").watched
        assertEquals(listOf("bbbbbbbbbbb", "aaaaaaaaaaa") to 30.5, ids(w) to w[1].stopped)
        val i = brought("x.json" to """{"subscriptions":["$a24"],"watch_history":["aaaaaaaaaaa","bbbbbbbbbbb"],"playlists":[{"title":"P","videos":["ccccccccccc"]}]}""")
        assertEquals(Triple(1, listOf("bbbbbbbbbbb", "aaaaaaaaaaa"), listOf("ccccccccccc")), Triple(i.channels.size, ids(i.watched), ids(i.lists[0].second)))
        assertEquals(listOf("ccccccccccc"), ids(brought("x.json" to """{"format":"Piped","version":1,"playlists":[{"name":"Q","type":"playlist","videos":["https://youtube.com/watch?v=ccccccccccc"]}]}""").lists[0].second))
    }

    @Test fun whatAFileBringsJoinsWhatIsThere() {
        val lib = Library()
        lib.watchLater += Clip("a", "Mine")
        lib.changeList(lib.videoList("Trips").id) { it.copy(clips = listOf(Clip("x", "Mine"))) }
        lib.bring(Brought(listOf(Channel(a24)), listOf("New" to listOf(Clip("z")), "Trips" to listOf(Clip("x"), Clip("y"))), listOf(Clip("a"), Clip("b")), watched = List(WATCHED + 5) { Clip("$it") }))
        assertEquals(listOf("New" to listOf("z"), "Trips" to listOf("x", "y")), lib.videoLists.map { it.name to ids(it.clips) })
        assertEquals(Triple("Mine", listOf("a", "b"), WATCHED), Triple(lib.watchLater[0].title, ids(lib.watchLater), lib.watched.size))
        assertEquals(1, lib.channels.size)
    }

    @Test fun aPlaylistPlaysOnUntilItsEnd() {
        val line = Line("x", View.Later, listOf(Clip("a"), Clip("b")))
        assertEquals(listOf("b", null, "a", null), listOf(line.near("a", 1), line.near("b", 1), line.near("b", -1), line.near("other", 1)).map { it?.id })
        assertEquals(listOf("1 min", "45 min", "2 hr", "3 hr 20 min"), listOf(10.0, 2700.0, 7200.0, 12_000.0).map(::long))
        assertEquals("PL1234567890abc", playlistId("https://www.youtube.com/playlist?list=PL1234567890abc&si=x"))
        assertNull(playlistId("https://www.youtube.com/watch?v=aaaaaaaaaaa&list=PL1234567890abc"))
    }

    @Test fun newVideosComeNewestFirstAndMarkTheirChannel() {
        val all = listOf(Channel(a24), Channel(b24))
        fun v(id: String, published: Long) = Clip(id, published = published)
        val n = News()
        assertEquals(2, n.due(all, 1000).size)
        n.add(listOf(a24 to listOf(v("1", 10), v("2", 5)), b24 to listOf(v("3", 7))), 1000)
        assertEquals(listOf("1", "3", "2"), n.list(all).map { it.id })
        assertTrue("what was there when you came is no news", n.due(all, 1000 + NEWS_FRESH - 1).isEmpty() && n.complete(all) && !n.unseen(a24))
        n.add(listOf(a24 to listOf(v("4", 2000))), 2100)
        assertTrue(n.unseen(a24) && !n.unseen(b24) && n.saw(a24, 2200) && !n.unseen(a24))
        assertEquals("a channel you left takes its videos along", 1, n.list(all.drop(1)).size)
        assertEquals(n.list(all), Library.json.decodeFromString<News>(n.json()).list(all))
    }

    @Test fun aVideoGoesOnWhereItStoppedUnlessItWasNearlyOver() {
        fun at(stopped: Double, length: Double = 600.0) = resumeAt(Clip("a", length = length, stopped = stopped))
        assertEquals(listOf(0.0, 0.0, 100.0, 0.0, 0.0), listOf(at(0.0), at(9.0), at(100.0), at(590.0), at(20.0, 30.0)))
    }

    @Test fun hiddenAndDislikedVideosAreNotOffered() {
        val lib = Library()
        val c = Clip("a", channelId = "c")
        assertTrue(wanted(lib, c))
        lib.disliked += "a"
        assertFalse(wanted(lib, c))
        lib.disliked.clear(); lib.feedback.hiddenChannels += "c"
        assertFalse(wanted(lib, c))
    }

    @Test fun theChapterOfAMoment() {
        val all = listOf(Chapter("Start", 0.0), Chapter("Middle", 60.0))
        assertEquals(listOf("Start", "Middle", null), listOf(chapterAt(all, 59.9), chapterAt(all, 60.0), chapterAt(emptyList(), 5.0)).map { it?.title })
    }

    @Test fun anArabicNameLeavesTheNumbersAfterItInPlace() {
        assertEquals("\u2068أثير\u2069 · 243K views", dotted("أثير", "", "243K views"))
        assertEquals("Atheer · 243K views", dotted("Atheer", "243K views"))
    }

    @Test fun aFewPagesStandInForFeedsThatAreDown() {
        val n = News()
        n.add(listOf("old" to emptyList()), 5)
        n.add(listOf("late" to emptyList()), 9)
        assertEquals(listOf("new", "old", "late"), n.instead(listOf("late", "old", "new")))
        assertEquals(12, n.instead((0 until 40).map { "$it" }).size)
        assertEquals(listOf(25_200L, 86_400L, 1_209_600L, null, null), listOf("7 hours ago", "1 day ago", "Streamed 2 weeks ago", "just now", "").map(::since))
    }

    @Test fun aChannelsPageIsReadPartByPart() {
        val post = """{"postId":"Ugk1","publishedTimeText":{"simpleText":"2 days ago"},"voteCount":{"simpleText":"1.2K"},
            "contentText":{"runs":[{"text":"New one: "},{"text":"watch","navigationEndpoint":{"watchEndpoint":{"videoId":"aaaaaaaaaaa"}}}]},
            "backstageAttachment":{"backstageImageRenderer":{"image":{"thumbnails":[{"url":"https://e.com/s.jpg","width":100,"height":50},{"url":"https://e.com/l.jpg","width":800,"height":400}]}}}}"""
        val set = """{"contentId":"PLa","contentType":"LOCKUP_CONTENT_TYPE_PLAYLIST",
            "contentImage":{"thumbnailBadgeViewModel":{"text":"11 videos"},"image":{"sources":[{"url":"https://e.com/c.jpg","width":1}]}},
            "metadata":{"lockupMetadataViewModel":{"title":{"content":"Talks"}}}}"""
        val p = parseChannel(JSONObject("""{"metadata":{"channelMetadataRenderer":{"title":"Someone","description":"Short."}},
            "header":{"pageHeaderRenderer":{"content":{"pageHeaderViewModel":{"title":{"attachmentRuns":[{"imageName":"CHECK_CIRCLE_FILLED"}]},
                "metadata":{"metadataParts":[{"text":{"content":"@some"}},{"text":{"content":"1M subscribers"}},{"text":{"content":"257 videos"}}]},
                "attribution":{"attributionViewModel":{"suffix":{"content":"and 3 more links"}}},"more":{"continuationCommand":{"token":"about"}}}}}},
            "contents":[{"tabRenderer":{"title":"Home"}},{"tabRenderer":{"title":"Shorts","endpoint":{"browseEndpoint":{"params":"s"}}}},
                {"tabRenderer":{"title":"Posts","endpoint":{"browseEndpoint":{"params":"p"}}}},
                {"shelfRenderer":{"title":{"simpleText":"Playlists"},"content":{"lockupViewModel":$set}}},
                {"shelfRenderer":{"title":{"simpleText":"Shorts"},"content":{}}},
                {"shelfRenderer":{"title":{"simpleText":"Posts"},"content":{"postRenderer":$post}}}]}"""), "UCaaaaaaaaaaaaaaaaaaaaaa")!!
        assertEquals(listOf("@some", "1M subscribers", "257 videos", "and 3 more links", "about"), listOf(p.channel.handle, p.channel.subscribers, p.count, p.links, p.more))
        assertTrue(p.verified)
        assertEquals(listOf(ChannelTab.Posts to "p"), p.tabs)
        // what has nothing to show, like Shorts, isn't there
        assertEquals(listOf("Playlists", "Posts"), p.shelves.map { it.title })
        assertEquals(ClipSet("PLa", "Talks", "11 videos", "https://e.com/c.jpg"), p.shelves[0].sets[0])
        val got = p.shelves[1].posts[0]
        assertEquals("New one: watch", got.text)
        assertEquals(listOf(9..13 to Link.Video("aaaaaaaaaaa")), got.links)
        assertEquals(listOf("https://e.com/l.jpg" to 2f), got.pictures)

        val a = parseAbout(JSONObject("""{"aboutChannelViewModel":{"description":"All of it","country":"Norway","joinedDateText":{"content":"Joined Aug 7, 2018"},
            "links":[{"channelExternalLinkViewModel":{"title":{"content":"Site"},"link":{"content":"example.com"}}}]}}"""))!!
        assertEquals(listOf("All of it", "Norway", "Joined Aug 7, 2018"), listOf(a.text, a.country, a.joined))
        assertEquals(listOf(Triple("Site", "example.com", "https://example.com")), a.links)
        assertEquals(Ic.X_LOGO, mark("https://www.x.com/someone"))
    }
}
