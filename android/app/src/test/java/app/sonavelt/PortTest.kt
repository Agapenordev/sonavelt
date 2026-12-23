// The desktop's tests for the logic this app ports (library.rs, sources.rs, recommend.rs, updater.rs),
// so both versions agree on the same inputs.
package app.sonavelt

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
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
        val r = releasesFrom(body, "Lady Gaga", 10)
        assertEquals(
            listOf(Triple("MAYHEM", "Album", "2025"), Triple("Abracadabra", "Single", ""), Triple("The Fame Monster", "EP", ""), Triple("(Untitled)", "Single", "")),
            r.map { Triple(it.title, it.kind, it.year) },
        )
        assertEquals("https://c/1", r[0].cover)
        assertEquals(1, releasesFrom(body, "Lady Gaga", 1).size)
    }

    @Test fun anAlbumOpensOnlyWithItsOwnSongs() {
        fun pick(names: List<String>, t: String) = closestAlbum(names.map { it to emptyList<Track>() }, t)?.first
        assertEquals("Harlequin", pick(listOf("Harlequin (Deluxe)", "Harlequin"), "Harlequin"))
        assertEquals("Harlequin (Deluxe)", pick(listOf("Chromatica", "Harlequin (Deluxe)"), "Harlequin"))
        assertNull(pick(listOf("Chromatica"), "Harlequin"))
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
        assertEquals(listOf("upright720", "avc720"), bestVideo(answer, 720))
        assertEquals("the smallest there is", 1, bestVideo(answer, 144).size)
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

    @Test fun searchResultsBecomeClipsOnceAndWithoutLiveOnes() {
        fun video(id: String, length: String) = """{"videoRenderer":{"videoId":"$id","title":{"runs":[{"text":"A "},{"text":"title"}]},"lengthText":{"simpleText":"$length"},
            "ownerText":{"runs":[{"text":"Someone","navigationEndpoint":{"browseEndpoint":{"browseId":"UCx"}}}]},"shortViewCountText":{"simpleText":"1.2M views"},"publishedTimeText":{"simpleText":"3 years ago"}}}"""
        val more = """{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"next"}}}}"""
        val r = found(JSONObject("""{"a":[${video("aaaaaaaaaaa", "1:00")},${video("bbbbbbbbbbb", "")},${video("aaaaaaaaaaa", "1:00")},$more]}"""))
        assertEquals(listOf(Clip("aaaaaaaaaaa", "A title", "Someone", "UCx", null, "1.2M views", "3 years ago", 60.0)), r.clips)
        assertEquals("next", r.more)
    }

    @Test fun aRelatedVideoIsReadFromItsLabels() {
        val c = fromLockup(JSONObject("""{"contentId":"aaaaaaaaaaa","contentType":"LOCKUP_CONTENT_TYPE_VIDEO","contentImage":{"x":[{"thumbnailBadgeViewModel":{"text":"5:01"}}]},
            "metadata":{"lockupMetadataViewModel":{"title":{"content":"Title"},"metadata":{"rows":[{"metadataParts":[{"text":{"content":"Someone"}}]},{"metadataParts":[
            {"text":{"content":"3.7M"},"accessibilityLabel":"3.7 million views"},{"text":{"content":"4y ago"},"accessibilityLabel":"4 years ago"}]}]}}}}"""))
        assertEquals(Clip("aaaaaaaaaaa", "Title", "Someone", "", null, "3.7M views", "4 years ago", 301.0), c)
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

    @Test fun aFeedTakesFromEachListInTurn() {
        fun list(vararg ids: String) = ids.map { Clip(it) }
        assertEquals(listOf("a", "d", "b", "e", "c"), inTurn(listOf(list("a", "b", "c"), list("d"), list("b", "e"))).map { it.id })
        assertEquals(emptyList<Clip>(), inTurn(emptyList()))
    }

    @Test fun watchedVideosAreKept() {
        val lib = Library().apply { watched.add(Clip("aaaaaaaaaaa", "Title", avatar = "https://example.com/a.jpg", length = 60.0)) }
        assertEquals(lib.watched, Library.json.decodeFromString<Library>(Library.json.encodeToString(lib)).watched)
    }
}
