// The desktop's sync tests (sync.rs) and its shared fixture, so both platforms merge the same way.
package app.sonavelt

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.util.TreeMap

class SyncTest {
    private fun t(id: String, at: Long) = TrackEntry(id, at, "Song ${id.removePrefix("y:")}", "Band")
    private fun gone(id: String, at: Long) = Gone(id, at)
    private fun <E> set(items: List<E>, gone: List<Gone> = emptyList()) = SyncSet(items, gone)
    private fun favs(s: SyncSet<TrackEntry>) = Docs(favorites = s)
    private fun ids(s: SyncSet<TrackEntry>) = s.items.map { it.id }
    private fun entry(id: String, at: Long, name: String) = ListEntry(id, at, name)
    private fun lists(index: SyncSet<ListEntry>, vararg lists: Pair<String, ListDoc<TrackEntry>>) = Docs(index = index, lists = mapOf(*lists))
    private fun list(orderAt: Long, order: List<String>, items: List<TrackEntry>) = ListDoc(orderAt, order, SyncSet(items))
    private fun yt(id: String) = Track("Song $id", "Band", "y:$id")
    private fun local(path: String) = Track(path, "", "l:$path")
    private fun keys(list: List<Track>) = list.map { it.key }

    @Test fun setMergeNewerWins() {
        val removed = favs(set(emptyList(), listOf(gone("y:a", 7))))
        var m = merge(favs(set(listOf(t("y:a", 5)))), removed)
        assertTrue(m.favorites.items.isEmpty())
        assertEquals(listOf(gone("y:a", 7)), m.favorites.gone)
        m = merge(favs(set(listOf(t("y:a", 8)))), removed)
        assertEquals(listOf("y:a"), ids(m.favorites))
        assertTrue(m.favorites.gone.isEmpty())
    }

    @Test fun setMergeTieKeepsItem() {
        val m = merge(favs(set(listOf(t("y:a", 7)))), favs(set(emptyList(), listOf(gone("y:a", 7)))))
        assertEquals(listOf("y:a"), ids(m.favorites))
    }

    @Test fun mergeIsCommutative() {
        val a = favs(set(listOf(t("y:a", 5), t("y:b", 7), t("y:c", 3)), listOf(gone("y:d", 4)))).copy(
            feedback = FeedbackDoc(genres = set(listOf(PlainEntry("phonk", 2)))),
            index = set(listOf(entry("p1", 1, "Gym"), entry("p2", 4, "Run"))),
            lists = mapOf("p1" to list(5, listOf("y:a", "y:b"), listOf(t("y:a", 1), t("y:b", 2))), "p2" to list(4, listOf("y:x"), listOf(t("y:x", 4)))),
        )
        val b = favs(set(listOf(t("y:d", 6), t("y:b", 7).copy(title = "Other")), listOf(gone("y:a", 9), gone("y:c", 3)))).copy(
            feedback = FeedbackDoc(genres = set(emptyList(), listOf(gone("phonk", 2)))),
            index = set(listOf(entry("p1", 1, "Arm").copy(pinned = true), entry("p0", 2, "Gym"))),
            lists = mapOf("p1" to list(5, listOf("y:b", "y:c"), listOf(t("y:b", 2), t("y:c", 3))), "p0" to list(2, listOf("y:z"), listOf(t("y:z", 2)))),
        )
        assertEquals(merge(a, b), merge(b, a))
    }

    @Test fun diffNewAndRemoved() {
        val d = diff(favs(set(listOf(t("y:b", 0)))), favs(set(listOf(t("y:a", 1)))), 100)
        assertEquals(listOf(t("y:b", 100)), d.favorites.items)
        assertEquals(listOf(gone("y:a", 100)), d.favorites.gone)
    }

    @Test fun diffKeepsOldTimestamps() {
        val d = diff(favs(set(listOf(t("y:a", 0)))), favs(set(listOf(t("y:a", 1)))), 100)
        assertEquals(listOf(t("y:a", 1)), d.favorites.items)
        assertTrue(d.favorites.gone.isEmpty())
    }

    @Test fun repeatsAreKept() {
        val lib = Library()
        lib.playlists["Mix"] = mutableListOf(yt("x"), yt("x"))
        val v = view(lib, Docs())
        val pid = lib.playlistIds.getValue("Mix")
        assertEquals(listOf("y:x", "y:x #2"), v.lists.getValue(pid).order)
        val d = diff(v, Docs(), 10)
        val m = merge(d, d)
        assertEquals(2, m.lists.getValue(pid).set.items.size)
        val other = Library()
        apply(m, other)
        assertEquals(listOf(yt("x"), yt("x")), other.playlists["Mix"])
    }

    @Test fun radioUrlEndingInHashStaysIntact() {
        val radio = yt("r").copy(src = "r:http://x/live#2")
        val lib = Library()
        lib.playlists["Radio"] = mutableListOf(radio, radio)
        val v = view(lib, Docs())
        assertEquals(listOf("r:http://x/live#2", "r:http://x/live#2 #2"), v.lists.getValue(lib.playlistIds.getValue("Radio")).order)
        val other = Library()
        apply(diff(v, Docs(), 10), other)
        assertEquals(listOf(radio, radio), other.playlists["Radio"])
    }

    @Test fun absentListDocIsNotInvented() {
        val remote = lists(set(listOf(entry("p", 5, "Gym"))))
        var lib = Library()
        var snapshot = syncOnce(lib, Docs(), remote, 10)
        assertEquals(emptyList<Track>(), lib.playlists["Gym"])
        assertNull(diff(view(lib, snapshot), snapshot, 20).docJson("playlist:p", 20))
        // a playlist emptied on purpose still sends its removals
        lib = Library()
        lib.playlists["Run"] = mutableListOf(yt("a"))
        snapshot = syncOnce(lib, Docs(), Docs(), 10)
        lib.playlists.getValue("Run").clear()
        val local = diff(view(lib, snapshot), snapshot, 20)
        assertEquals(listOf(gone("y:a", 20)), local.lists.getValue(lib.playlistIds.getValue("Run")).set.gone)
    }

    @Test fun durationTiesCompareNumerically() {
        fun with(d: Double?) = t("y:a", 1).copy(duration = d)
        assertTrue(with(10.0).winsTie(with(2.0)) && !with(2.0).winsTie(with(10.0)))
        assertTrue(!with(-0.0).winsTie(with(0.0)) && !with(0.0).winsTie(with(-0.0)))
        assertTrue(with(0.0).winsTie(with(null)))
    }

    @Test fun orderFollowsNewerSide() {
        val a = Docs(lists = mapOf("p" to list(5, listOf("y:1", "y:2", "y:3"), listOf(t("y:1", 1), t("y:2", 1), t("y:3", 1)))))
        val b = Docs(lists = mapOf("p" to list(9, listOf("y:3", "y:1"), listOf(t("y:1", 1), t("y:3", 1)))))
        assertEquals(listOf("y:3", "y:1", "y:2"), merge(a, b).lists.getValue("p").order)
    }

    @Test fun sameNameListsFold() {
        val index = set(listOf(entry("b1", 5, "Gym"), entry("a1", 3, "Gym")))
        val d = lists(index, "a1" to list(3, listOf("y:a"), listOf(t("y:a", 3))), "b1" to list(5, listOf("y:b"), listOf(t("y:b", 4))))
        val m = merge(d, Docs())
        assertEquals(listOf(entry("a1", 3, "Gym")), m.index.items)
        assertEquals(listOf(gone("b1", 6)), m.index.gone)
        assertEquals(listOf("y:a", "y:b"), ids(m.lists.getValue("a1").set))
        assertEquals(listOf("y:b", "y:a"), m.lists.getValue("a1").order)
    }

    @Test fun songsAfterDeleteBringListBack() {
        var a = lists(set(listOf(entry("p", 5, "Gym"))), "p" to list(12, listOf("y:a"), listOf(t("y:a", 12))))
        val b = lists(set(emptyList(), listOf(gone("p", 10))))
        val m = merge(a, b)
        assertEquals(listOf(entry("p", 5, "Gym")), m.index.items)
        assertTrue(m.index.gone.isEmpty())
        // without the newer song the delete wins
        a = a.copy(lists = mapOf("p" to list(5, listOf("y:a"), listOf(t("y:a", 5)))))
        assertTrue(merge(a, b).index.items.isEmpty())
    }

    @Test fun localFilesNeverSentAndStayPut() {
        val lib = Library()
        lib.playlists["P"] = mutableListOf(local("/a"), yt("b"))
        lib.favorites += listOf(local("/f"), yt("f"))
        lib.feedback.hidden += listOf("l:/h", "y:h")
        val v = view(lib, Docs())
        val pid = lib.playlistIds.getValue("P")
        assertEquals(listOf("y:b"), v.lists.getValue(pid).order)
        assertEquals(listOf("y:b"), ids(v.lists.getValue(pid).set))
        assertEquals(listOf("y:f"), ids(v.favorites))
        assertEquals(listOf("y:h"), v.feedback.hidden.items.map { it.id })
        val merged = diff(v, Docs(), 5)
        val l = merged.lists.getValue(pid)
        apply(merged.copy(lists = merged.lists + (pid to l.copy(order = l.order + "y:c", set = l.set.copy(items = l.set.items + t("y:c", 6))))), lib)
        assertEquals(listOf(local("/a"), yt("b"), yt("c")), lib.playlists["P"])
        assertEquals(listOf(local("/f"), yt("f")), lib.favorites)
        assertEquals(listOf("l:/h", "y:h"), lib.feedback.hidden)
    }

    @Test fun picturesAreNeverSentAndStayPut() {
        val photo = picture("https://x/a.jpg", "Artist")
        val lib = Library()
        lib.favorites += listOf(photo, yt("f"))
        lib.playlists["P"] = mutableListOf(yt("b"), photo)
        val v = view(lib, Docs())
        assertEquals(listOf("y:f"), ids(v.favorites))
        assertEquals(listOf("y:b"), v.lists.getValue(lib.playlistIds.getValue("P")).order)
        apply(diff(v, Docs(), 5), lib)
        assertEquals(listOf(photo, yt("f")), lib.favorites)
        assertEquals(listOf(yt("b"), photo), lib.playlists["P"])
    }

    @Test fun viewAssignsAndDropsPlaylistIds() {
        val lib = Library()
        lib.playlists["Kept"] = mutableListOf()
        lib.playlists["New"] = mutableListOf()
        lib.playlistIds["Kept"] = "00000000000000aa"
        lib.playlistIds["Deleted"] = "00000000000000bb"
        lib.pinned += "Kept"
        val v = view(lib, Docs())
        assertEquals(2, lib.playlistIds.size)
        assertEquals("00000000000000aa", lib.playlistIds["Kept"])
        assertTrue(Regex("[0-9a-f]{16}").matches(lib.playlistIds.getValue("New")))
        assertTrue(v.index.items.any { it.id == "00000000000000aa" && it.pinned && it.name == "Kept" })
        // an id lost by an older version saving the library comes back from the snapshot
        val snapshot = Docs(index = set(listOf(entry("00000000000000cc", 1, "New"))))
        lib.playlistIds.remove("New")
        view(lib, snapshot)
        assertEquals("00000000000000cc", lib.playlistIds["New"])
    }

    @Test fun diffBumpsIndexAndOrderChanges() {
        val snap = lists(
            set(listOf(entry("p", 1, "Gym"), entry("q", 1, "Run"))),
            "p" to list(1, listOf("y:a", "y:b"), listOf(t("y:a", 1), t("y:b", 1))),
        )
        val v = lists(
            set(listOf(entry("p", 0, "Gym").copy(pinned = true), entry("q", 0, "Run"))),
            "p" to list(0, listOf("y:b", "y:a"), listOf(t("y:b", 0), t("y:a", 0))),
        )
        val d = diff(v, snap, 100)
        assertEquals(listOf("p" to 100L, "q" to 1L), d.index.items.map { it.id to it.at })
        assertEquals(100L, d.lists.getValue("p").orderAt)
        assertEquals(listOf("y:a", "y:b"), ids(d.lists.getValue("p").set))
        assertTrue(d.lists.getValue("p").set.items.all { it.at == 1L })
    }

    @Test fun massRemovalNeedsConfirm() {
        var snap = favs(set((0 until 21).map { t("y:$it", 1) }))
        var local = favs(set(emptyList(), (0 until 21).map { gone("y:$it", 9) }))
        assertEquals(21, removals(snap, local))
        assertTrue(needsConfirm(snap, local))
        snap = lists(set(listOf(entry("p", 1, "Gym"))), "p" to list(1, emptyList(), (0 until 12).map { t("y:$it", 1) }))
        fun losing(n: Int) = snap.copy(lists = mapOf("p" to ListDoc(1, emptyList(), set((n until 12).map { t("y:$it", 1) }, (0 until n).map { gone("y:$it", 9) }))))
        assertEquals(5, removals(snap, losing(5)))
        assertFalse(needsConfirm(snap, losing(5)))
        assertTrue(needsConfirm(snap, losing(7)))
        // deleting the playlist removes all twelve
        local = snap.copy(index = set(emptyList(), listOf(gone("p", 9))))
        assertEquals(12, removals(snap, local))
        assertTrue(needsConfirm(snap, local))
    }

    @Test fun higherVersionIsUnsupported() {
        val d = Docs()
        assertEquals(DocError.Unsupported, d.putDoc("favorites", """{"v":2,"set":{"items":[],"gone":[]},"more":1}"""))
        assertEquals(DocError.Malformed, d.putDoc("favorites", """{"v":1,"set":"""))
        assertEquals(DocError.Malformed, d.putDoc("albums", """{"v":1,"set":{"items":[],"gone":[]}}"""))
        assertEquals(DocError.Malformed, d.putDoc("favorites", """{"v":1}"""))
        assertEquals(DocError.Malformed, d.putDoc("favorites", """{"v":1,"set":{"items":[{"id":"y:a","at":-3}],"gone":[]}}"""))
        assertNull(d.putDoc("favorites", """{"v":1,"set":{"items":[{"id":"y:a","at":3}],"gone":[]}}"""))
        assertEquals(listOf("y:a"), ids(d.favorites))
    }

    @Test fun docJsonMatchesContract() {
        val fav = TrackEntry("y:abc", 1766300000, "Song", "Band", 201.5, null, null)
        var d = favs(set(listOf(fav), listOf(gone("y:def", 1766300100))))
        assertEquals(
            """{"v":1,"set":{"items":[{"id":"y:abc","at":1766300000,"title":"Song","artist":"Band","duration":201.5,"album":null,"art":null}],"gone":[{"id":"y:def","at":1766300100}]}}""",
            d.docJson("favorites", 1766300200),
        )
        d = Docs(
            feedback = FeedbackDoc(genres = set(listOf(PlainEntry("phonk", 1)))),
            index = set(listOf(entry("0123456789abcdef", 2, "Gym"))),
            lists = mapOf("0123456789abcdef" to list(3, listOf("y:a"), listOf(t("y:a", 3)))),
        )
        assertEquals(
            """{"v":1,"unliked":{"items":[],"gone":[]},"hidden":{"items":[],"gone":[]},"artists":{"items":[],"gone":[]},"genres":{"items":[{"id":"phonk","at":1}],"gone":[]}}""",
            d.docJson("feedback", 10),
        )
        assertEquals(
            """{"v":1,"set":{"items":[{"id":"0123456789abcdef","at":2,"name":"Gym","pinned":false,"cover":null}],"gone":[]}}""",
            d.docJson("playlists", 10),
        )
        assertTrue(d.docJson("playlist:0123456789abcdef", 10)!!.startsWith("""{"v":1,"order_at":3,"order":["y:a"],"set":{"items":[{"id":"y:a""""))
        assertNull(d.docJson("playlist:ffffffffffffffff", 10))
        val back = Docs()
        for (name in listOf("favorites", "feedback", "playlists", "playlist:0123456789abcdef")) assertNull(back.putDoc(name, d.docJson(name, 10)!!))
        assertEquals(d, back)
    }

    @Test fun idsSortInCodePointOrder() {
        // U+FF61 sorts before U+1F3B5 by code point, after it by UTF-16 unit
        assertTrue("\uFF61" > "\uD83C\uDFB5" && cmpCodePoints("\uFF61", "\uD83C\uDFB5") < 0)
        assertTrue(cmpCodePoints("ab", "abc") < 0 && cmpCodePoints("b", "abc") > 0 && cmpCodePoints("x", "x") == 0)
        val d = favs(set(listOf(t("y:\uD83C\uDFB5", 1), t("y:\uFF61", 1))))
        val items = Json.parseToJsonElement(d.docJson("favorites", 10)!!).jsonObject.getValue("set").jsonObject.getValue("items").jsonArray
        assertEquals(listOf("y:\uFF61", "y:\uD83C\uDFB5"), items.map { it.jsonObject.getValue("id").jsonPrimitive.content })
    }

    @Test fun oldTombstonesAreDropped() {
        val d = favs(set(emptyList(), listOf(gone("y:old", 1000), gone("y:new", 1000 + 89 * 86400L))))
        val json = d.docJson("favorites", 1000 + 91 * 86400L)!!
        assertTrue("y:old" !in json && "y:new" in json)
    }

    @Test fun fingerprintSeesChanges() {
        val lib = Library()
        val before = fingerprint(lib)
        lib.playlists["Gym"] = mutableListOf(yt("a"))
        val withList = fingerprint(lib)
        assertTrue(before != withList)
        lib.feedback.hiddenGenres += "phonk"
        val withGenre = fingerprint(lib)
        assertTrue(withList != withGenre)
        lib.plays["y:a"] = 3
        assertEquals(withGenre, fingerprint(lib))
    }

    @Test fun applyFollowsRenamesAndDeletes() {
        val lib = Library()
        lib.playlists["Old"] = mutableListOf(local("/a"), yt("b"))
        lib.playlists["Gone"] = mutableListOf(yt("c"))
        lib.playlistIds["Old"] = "p"
        lib.playlistIds["Gone"] = "q"
        val index = set(listOf(entry("p", 9, "New").copy(pinned = true, cover = "http://c")), listOf(gone("q", 9)))
        apply(lists(index, "p" to list(1, listOf("y:b"), listOf(t("y:b", 1)))), lib)
        assertEquals(listOf("New"), lib.playlists.keys.toList())
        assertEquals(listOf(local("/a"), yt("b")), lib.playlists["New"])
        assertTrue("New" in lib.pinned)
        assertEquals("http://c", lib.covers["New"])
        assertEquals(mapOf("New" to "p"), lib.playlistIds)
    }

    @Test fun pinnedSurvivesAndroidRoundTrip() {
        val pid = "0123456789abcdef"
        val desktop = lists(set(listOf(entry(pid, 5, "Gym").copy(pinned = true))), pid to list(5, listOf("y:a"), listOf(t("y:a", 5))))
        val lib = Library()
        val snapshot = syncOnce(lib, Docs(), desktop, 10)
        assertTrue("Gym" in lib.pinned)
        // through library.json, as the app saves and loads it
        val back = Library.json.decodeFromString(Library.serializer(), Library.json.encodeToString(Library.serializer(), lib))
        val v = view(back, snapshot)
        assertTrue(v.index.items.single().pinned)
        val d = diff(v, snapshot, 20)
        // nothing changed here, so the desktop's entry isn't overridden
        assertEquals(5L, d.index.items.single().at)
        assertTrue(merge(d, desktop).index.items.single().pinned)
        apply(merge(d, desktop), back)
        assertTrue("Gym" in back.pinned && view(back, snapshot).index.items.single().pinned)
    }

    /** One sync as `cycle` runs it: the merge, which is also the new snapshot and what goes back to the relays. */
    private fun syncOnce(lib: Library, snapshot: Docs, remote: Docs, now: Long): Docs {
        val merged = merge(diff(view(lib, snapshot), snapshot, now), remote)
        apply(merged, lib)
        return merged
    }

    @Test fun videoPlaylistsSyncWithTheirOrderNamesAndRemovals() {
        fun Library.edit(change: (VideoList) -> VideoList) = changeList(videoLists[0].id, change)
        val a = Library()
        a.videoList("Trips")
        a.edit { it.copy(clips = listOf(Clip("2", "Two"), Clip("1"), Clip("3", "Three"))) }
        var sa = syncOnce(a, Docs(), Docs(), 10)
        val b = Library()
        // the same playlist made there under its own id becomes one with it
        b.videoList("Trips")
        b.edit { it.copy(clips = listOf(Clip("1", "One"))) }
        var sb = syncOnce(b, Docs(), sa, 20)
        sa = syncOnce(a, sa, sb, 30)
        assertEquals(a.videoLists, b.videoLists)
        assertEquals(1, a.videoLists.size)
        assertTrue("a name another device knows fills the gap", a.videoLists[0].clips.any { it.title == "One" })
        b.edit { l -> l.copy(name = "Travel", clips = l.clips.filter { it.id != "2" }.reversed()) }
        sb = syncOnce(b, sb, sa, 40)
        sa = syncOnce(a, sa, sb, 50)
        assertEquals("Travel", a.videoLists[0].name)
        assertEquals(b.videoLists, a.videoLists)
        val back = Docs()
        for (name in listOf("video-playlists") + sb.videoLists.keys.map { "video-playlist:$it" }) assertNull(back.putDoc(name, sb.docJson(name, 50)!!))
        assertEquals(sb.videoIndex to sb.videoLists, back.videoIndex to back.videoLists)
        a.videoLists.clear()
        sa = syncOnce(a, sa, sb, 60)
        syncOnce(b, sb, sa, 70)
        assertTrue(b.videoLists.isEmpty())
    }

    @Test fun twoDevicesConverge() {
        val a = Library()
        val b = Library()
        a.favorites += listOf(yt("a"), yt("b"))
        a.playlists["Gym"] = mutableListOf(yt("x"), local("/p"))
        b.favorites += yt("c")
        b.playlists["Gym"] = mutableListOf(yt("y"))
        b.playlists["Run"] = mutableListOf(yt("z"))
        // A's "Gym" folds into B's, so A's local file has to move with it
        a.playlistIds["Gym"] = "bbbbbbbbbbbbbbbb"
        b.playlistIds["Gym"] = "aaaaaaaaaaaaaaaa"
        var sa = syncOnce(a, Docs(), Docs(), 10)
        var sb = syncOnce(b, Docs(), sa, 20)
        sa = syncOnce(a, sa, sb, 30)
        var relay = sa
        fun liked(l: Library) = keys(l.favorites).toSet()
        assertEquals(liked(a), liked(b))
        assertEquals(3, liked(a).size)
        assertEquals(a.playlistIds, b.playlistIds)
        assertEquals("aaaaaaaaaaaaaaaa", a.playlistIds["Gym"])
        assertEquals(listOf("y:y", "y:x"), keys(b.playlists.getValue("Gym")))
        assertEquals(listOf("y:y", "l:/p", "y:x"), keys(a.playlists.getValue("Gym")))
        assertEquals(listOf("y:z"), keys(a.playlists.getValue("Run")))
        // a removal on one device reaches the other, and a quiet round changes nothing
        a.favorites.removeAll { it.key == "y:a" }
        sa = syncOnce(a, sa, relay, 40)
        sb = syncOnce(b, sb, sa, 50)
        relay = sb
        assertTrue(b.favorites.none { it.key == "y:a" })
        assertEquals(relay, syncOnce(a, sa, relay, 60))
        assertEquals(relay, syncOnce(b, sb, relay, 70))
    }

    @Test fun videosAndChannelsTravelWithWhereYouStopped() {
        fun clip(id: String, stopped: Double = 0.0) = Clip(id, id, views = "5 views", length = 600.4, stopped = stopped)
        fun channel(id: String) = Channel(id, id)
        val a = Library(); val b = Library()
        val sa = SyncState(); val sb = SyncState()
        fun through(lib: Library, st: SyncState, relay: Map<String, String>, now: Long) =
            relay + (cycle(lib, st, relay, now, false) as Cycle.Done).publish.associateWith { st.snapshot.docJson(it, now)!! }
        assertFalse("nothing of YouTube, nothing to send", "videos" in through(a, sa, emptyMap(), 5))
        a.channels += listOf(channel("c1"), channel("c2"))
        a.watched += listOf(clip("v1", 100.3), clip("v2"))
        a.watchLater += clip("v3"); a.liked += clip("v1"); a.disliked += "bad"
        a.feedback.hiddenChannels += "c9"
        b.channels += listOf(channel("c2"), channel("c3"))
        var relay = through(a, sa, emptyMap(), 10)
        relay = through(b, sb, relay, 20)
        relay = through(a, sa, relay, 30)
        fun ids(l: Library) = l.channels.map { it.id }.toSet()
        assertEquals(setOf("c1", "c2", "c3"), ids(a)); assertEquals(ids(a), ids(b))
        assertEquals(listOf(100.0, 600.0, "v2"), listOf(b.watched[0].stopped, b.watched[0].length, b.watched[1].id))
        assertEquals("what this device knows stays", listOf("5 views", 100.3), listOf(a.watched[0].views, a.watched[0].stopped))
        assertEquals(listOf("v3", "v1", a.disliked, a.feedback.hiddenChannels), listOf(b.watchLater[0].id, b.liked[0].id, b.disliked, b.feedback.hiddenChannels))
        // going on with it on the other device moves the place, and the video to the top
        b.watched[1] = b.watched[1].copy(stopped = 50.0, seen = 7, short = true)
        b.watched[0] = b.watched[0].copy(stopped = 300.0)
        b.channels.removeAll { it.id == "c1" }
        relay = through(b, sb, relay, 40)
        relay = through(a, sa, relay, 50)
        assertEquals(listOf(300.0, 50.0), a.watched.map { it.stopped })
        assertTrue("when, and that it's a Short, come along", a.watched.any { it.seen == 7L && it.short && it.views.isNotEmpty() })
        assertFalse("left out when there's nothing to say", "\"seen\":0" in relay.getValue("watched") || "\"short\":false" in relay.getValue("watched"))
        assertEquals(ids(b), ids(a))
        a.watched.clear()
        relay = through(a, sa, relay, 60)
        relay = through(b, sb, relay, 70)
        assertTrue(b.watched.isEmpty())
        assertEquals("a quiet round changes nothing", relay, through(a, sa, relay, 80))
        // a Sonavelt from before YouTube mode saved the library: what it left out isn't a removal
        val old = Library().apply { dropped = setOf("channels") }
        restoreDropped(old, sa.snapshot)
        assertEquals(ids(a) to 1, ids(old) to old.watchLater.size)
    }

    @Test fun fixtureMergeCases() {
        // Gradle runs unit tests in android/app; the fixture is the desktop's
        val fixture = Json.parseToJsonElement(File("../../src/sync_fixture.json").readText()).jsonObject
        val now = fixture.getValue("now").jsonPrimitive.long
        fun docs(v: kotlinx.serialization.json.JsonElement): Docs {
            val d = Docs()
            for ((name, doc) in v.jsonObject) assertNull(name, d.putDoc(name, doc.toString()))
            return d
        }
        val cases = fixture.getValue("merge").jsonArray
        assertTrue(cases.size >= 3)
        for (case in cases.map { it.jsonObject }) {
            val name = case.getValue("name").jsonPrimitive.content
            val local = docs(case.getValue("local"))
            val remote = docs(case.getValue("remote"))
            val merged = merge(local, remote)
            assertEquals(name, merged, merge(remote, local))
            for ((doc, want) in case.getValue("expected").jsonObject) {
                assertEquals("$name $doc", want, Json.parseToJsonElement(merged.docJson(doc, now)!!))
            }
        }
    }

    @Test fun fixtureCycleCases() {
        val fixture = Json.parseToJsonElement(File("../../src/sync_fixture.json").readText()).jsonObject
        val now = fixture.getValue("now").jsonPrimitive.long
        for (case in fixture.getValue("cycle").jsonArray.map { it.jsonObject }) {
            val snapshot = Docs()
            for ((name, doc) in case.getValue("snapshot").jsonObject) assertNull(name, snapshot.putDoc(name, doc.toString()))
            val lib = Library()
            apply(snapshot, lib)
            val st = SyncState(snapshot = snapshot, lastFull = now)
            val remote = case.getValue("remote").jsonObject.mapValues { it.value.toString() }
            val want = case.getValue("publish").jsonArray.map { it.jsonPrimitive.content }
            assertEquals(case.getValue("name").toString(), Cycle.Done(want), cycle(lib, st, remote, now, false))
            assertTrue(st.unsupported)
            assertEquals(snapshot.lists, st.snapshot.lists)
        }
    }

    @Test fun libraryLoadFailedOnlyWhenUnreadable() {
        val file = File(Files.createTempDirectory("sonavelt-lib").toFile(), "library.json")
        assertFalse(Library.load(file).loadFailed)
        file.writeText("not json {")
        assertTrue(Library.load(file).loadFailed)
        assertEquals("left where it is until the snapshot is reset", "not json {", file.readText())
        // an older library without the sync fields still loads
        file.writeText("{}")
        val lib = Library.load(file)
        assertFalse(lib.loadFailed)
        assertTrue(lib.playlistIds.isEmpty() && lib.pinned.isEmpty())
        assertFalse("loadFailed" in Library.json.encodeToString(Library.serializer(), Library().apply { loadFailed = true }))
        file.parentFile!!.deleteRecursively()
    }

    @Test fun reAddBeatsARemovalFromAClockThatIsAhead() {
        val clip = Clip("v", "A video")
        val lib = Library(favorites = mutableListOf(yt("x")), watchLater = mutableListOf(clip))
        val away = listOf(gone("y:x", now + 1000))
        val theirs = Docs(favorites = SyncSet(gone = away), videos = VideosDoc(later = SyncSet(gone = listOf(gone("v", now + 1000)))))
        val st = SyncState(lastFull = now)
        done(cycle(lib, st, listOf("favorites", "videos").associateWith { theirs.docJson(it, now)!! }, now, false))
        assertEquals(listOf("y:x"), keys(lib.favorites))
        assertEquals(listOf("v"), lib.watchLater.map { it.id })
        assertTrue(st.snapshot.favorites.items.single().at > now + 1000)
    }

    @Test fun syncStateHidesKeyAndKeepsDesktopNames() {
        val st = SyncState(nsec = "nsec1secret", relays = listOf("wss://a.example"), lastSync = 7, lastFull = 8)
        assertFalse("nsec1secret" in st.toString())
        val text = Library.json.encodeToString(SyncState.serializer(), st)
        assertTrue("\"last_sync\":7" in text && "\"last_full\":8" in text)
        assertEquals(st, Library.json.decodeFromString(SyncState.serializer(), text))
    }

    private val now = 1_766_300_000L

    /** What the relays would hold after publishing every doc in `docs`. */
    private fun relays(docs: Docs): Map<String, String> =
        (listOf("favorites", "feedback", "playlists") + docs.lists.keys.map { "playlist:$it" }).mapNotNull { n -> docs.docJson(n, now)?.let { n to it } }.toMap()

    /** A library synced once with nothing on the relays, and the relays as that sync left them. */
    private fun synced(lib: Library): Pair<SyncState, MutableMap<String, String>> {
        val st = SyncState(lastFull = now)
        assertTrue(cycle(lib, st, emptyMap(), now, false) is Cycle.Done)
        return st to relays(st.snapshot).toMutableMap()
    }

    private fun done(c: Cycle): List<String> = (c as? Cycle.Done ?: run { fail("asked to confirm: $c"); error("") }).publish

    @Test fun cycleKeepsChangeMadeDuringFetch() {
        val lib = Library()
        lib.favorites += yt("a")
        val (st, remote) = synced(lib)
        // the fetch was under way when this song was liked
        lib.favorites.add(0, yt("b"))
        val publish = done(cycle(lib, st, remote, now + 10, false))
        assertEquals(listOf("y:b", "y:a"), keys(lib.favorites))
        assertEquals(listOf("favorites"), publish)
    }

    @Test fun cycleAsksBeforeMassRemoval() {
        val lib = Library()
        lib.favorites += (0 until 30).map { yt("s$it") }
        val (st, remote) = synced(lib)
        lib.favorites.clear()
        val before = st.copy()
        assertEquals(Cycle.Confirm(30), cycle(lib, st, remote, now + 10, false))
        assertTrue(lib.favorites.isEmpty())
        assertEquals(before, st)
        val publish = done(cycle(lib, st, remote, now + 10, true))
        assertTrue(lib.favorites.isEmpty())
        assertEquals(listOf("favorites"), publish)
    }

    @Test fun confirmCountsOnlySongs() {
        val lib = Library()
        lib.favorites += (0 until 3).map { yt("s$it") }
        lib.playlists["Gym"] = (0 until 4).map { yt("g$it") }.toMutableList()
        lib.playlists["Run"] = (0 until 12).map { yt("r$it") }.toMutableList()
        val fb = lib.feedback
        fb.hiddenArtists += (0 until 40).map { "artist $it" }
        fb.hiddenGenres += (0 until 40).map { "genre $it" }
        fb.hidden += (0 until 40).map { "y:h$it" }
        fb.unliked += (0 until 40).map { yt("u$it") }
        val (st, remote) = synced(lib)
        // 160 feedback removals: no songs leave a list, so no question
        lib.feedback = Feedback()
        done(cycle(lib, st, remote, now + 10, false))
        // 1 liked song, 1 song of Gym, all 12 of the deleted Run: 14 songs, and Run lost more than half
        lib.favorites.removeAt(lib.favorites.lastIndex)
        lib.playlists.getValue("Gym").removeAt(3)
        lib.playlists.remove("Run")
        lib.feedback.hiddenGenres += "phonk"
        assertEquals(Cycle.Confirm(14), cycle(lib, st, remote, now + 20, false))
    }

    @Test fun keepRemovedBringsSongsBack() {
        val lib = Library()
        lib.favorites += (0 until 30).map { yt("s$it") }
        lib.playlists["Gym"] = mutableListOf(yt("g"))
        val (st, remote) = synced(lib)
        while (lib.favorites.size > 2) lib.favorites.removeAt(lib.favorites.lastIndex)
        lib.favorites += yt("new")
        lib.playlists.clear()
        keepRemoved(lib, st.snapshot, now + 10)
        assertEquals(31, lib.favorites.size)
        assertEquals(listOf("y:g"), keys(lib.playlists.getValue("Gym")))
        assertEquals(listOf("favorites"), done(cycle(lib, st, remote, now + 10, false)))
        assertTrue(st.snapshot.favorites.gone.isEmpty() && st.snapshot.index.gone.isEmpty())
    }

    @Test fun cycleNeverRunsOnFailedLoad() {
        val lib = Library().apply { loadFailed = true }
        lib.favorites += yt("a")
        val st = SyncState(lastFull = now)
        val remote = relays(favs(set(listOf(t("y:b", now)))))
        assertEquals(emptyList<String>(), done(cycle(lib, st, remote, now, false)))
        assertEquals(listOf("y:a"), keys(lib.favorites))
        assertTrue(lib.playlistIds.isEmpty())
        assertEquals(SyncState(lastFull = now), st)
    }

    @Test fun unreadableLibraryIsSetAsideOnlyAfterTheSnapshotIsReset() {
        val dir = Files.createTempDirectory("sonavelt-lib").toFile()
        val file = File(dir, "library.json")
        val aside = File(dir, "library.unreadable.json")
        file.writeText("not json {")
        aside.writeText("an older unreadable copy")
        val lib = Library.load(file)
        // the snapshot save fails: the file stays, and so does loadFailed, which stops saves and sync
        assertNotNull(setAsideUnreadable(lib, file) { assertTrue(file.exists()); IOException("disk full") })
        assertTrue(lib.loadFailed && file.exists())
        assertNull(setAsideUnreadable(lib, file) { assertTrue("reset first", file.exists()); null })
        assertFalse(lib.loadFailed || file.exists())
        // the older kept copy stays; this one goes beside it
        assertEquals("an older unreadable copy", aside.readText())
        assertEquals("not json {", File(dir, "library.unreadable-2.json").readText())
        dir.deleteRecursively()
    }

    @Test fun missingLibraryWaitsForSnapshotReset() {
        val dir = Files.createTempDirectory("sonavelt-lib").toFile()
        val file = File(dir, "library.json")
        val lib = Library.load(file)
        assertNotNull(setAsideUnreadable(lib, file) { IOException("disk full") })
        assertTrue(lib.loadFailed)
        assertNull(setAsideUnreadable(lib, file) { null })
        assertFalse(lib.loadFailed)
        assertFalse(File(dir, "library.unreadable.json").exists())
        dir.deleteRecursively()
    }

    @Test fun failedMoveKeepsTheLibraryUnsaved() {
        val dir = Files.createTempDirectory("sonavelt-lib").toFile()
        val file = File(dir, "library.json")
        file.writeText("not json {")
        val lib = Library.load(file)
        // a read-only folder, so the rename fails
        dir.setWritable(false)
        assertNotNull(setAsideUnreadable(lib, file) { null })
        dir.setWritable(true)
        assertTrue(lib.loadFailed)
        assertEquals("not json {", file.readText())
        dir.deleteRecursively()
    }

    @Test fun unreadableLibraryStartsOverAndOnlyAdds() {
        val first = Library()
        first.favorites += listOf(yt("a"), yt("b"))
        first.playlists["Gym"] = mutableListOf(yt("g"))
        val (st, remote) = synced(first)
        // the next launch couldn't read library.json: an empty library, and the snapshot reset as AppState does
        val lib = Library()
        st.snapshot = Docs()
        done(cycle(lib, st, remote, now + 10, false))
        assertEquals(listOf("y:a", "y:b"), keys(lib.favorites).sorted())
        assertEquals(listOf("y:g"), keys(lib.playlists.getValue("Gym")))
        assertTrue(st.snapshot.favorites.gone.isEmpty() && st.snapshot.index.gone.isEmpty())
    }

    @Test fun restoreResetsSnapshot() {
        val first = Library()
        first.favorites += listOf(yt("a"), yt("b"), yt("c"))
        val (_, remote) = synced(first)
        // a backup from before "b" and "c" were liked, with the snapshot reset as Restore backup does
        val lib = Library()
        lib.favorites += yt("a")
        val st = SyncState(lastFull = now)
        val publish = done(cycle(lib, st, remote, now + 10, false))
        assertEquals(listOf("y:a", "y:b", "y:c"), keys(lib.favorites).sorted())
        assertTrue(st.snapshot.favorites.gone.isEmpty())
        assertFalse("feedback" in publish)
    }

    @Test fun joiningTakesTheProfileAlreadyThere() {
        val a = Library().apply { profile = Profile("Sam") }
        val b = Library().apply { profile = Profile("Phone", "cGlj") }
        val sa = SyncState(lastFull = now)
        val sb = SyncState(lastFull = now)
        val relay = mutableMapOf<String, String>()
        fun sync(lib: Library, st: SyncState, at: Long) = done(cycle(lib, st, relay.toMap(), at, false)).also { names -> names.forEach { relay[it] = st.snapshot.docJson(it, at)!! } }
        sync(a, sa, now); sync(b, sb, now + 10); sync(a, sa, now + 20)
        assertEquals(Profile("Sam", "cGlj"), a.profile)
        assertEquals(a.profile, b.profile)
        // after that the newest edit wins, also a removal
        b.profile = Profile("Sam B")
        sync(b, sb, now + 30); sync(a, sa, now + 40)
        assertEquals(Profile("Sam B"), a.profile)
        assertTrue(sync(b, sb, now + 50).isEmpty())
    }

    @Test fun aSyncBringsNewPicksWhenItBringsTaste() {
        fun song(id: String) = Track(id, "", "y:$id")
        val lib = Library(recent = mutableListOf(song("a")))
        val before = SyncTaste(lib)
        assertFalse(before.wantsNewPicks(SyncTaste(lib), true))
        lib.recent.add(0, song("b"))
        assertFalse(before.wantsNewPicks(SyncTaste(lib), false))
        assertTrue(before.wantsNewPicks(SyncTaste(lib), true))
        lib.recent.addAll(listOf("c", "d", "e", "f").map(::song))
        assertTrue(before.wantsNewPicks(SyncTaste(lib), false))
        val then = SyncTaste(lib)
        lib.favorites.add(song("a"))
        assertTrue(then.wantsNewPicks(SyncTaste(lib), false))
    }

    @Test fun anOlderVersionCannotWipeTheProfileOrPins() {
        val file = File.createTempFile("library", ".json")
        fun reopen(json: String, st: SyncState): Library {
            file.writeText(json)
            return Library.load(file).also { restoreDropped(it, st.snapshot) }
        }
        val sam = Profile("Sam", "cGlj")
        val lib = Library(playlists = TreeMap(mapOf("Gym" to mutableListOf(Track("One", "Band", "y:1")))), pinned = mutableSetOf("Gym"), profile = sam)
        val st = SyncState(lastFull = 10)
        val names = (cycle(lib, st, emptyMap(), 10, false) as Cycle.Done).publish
        val relay = names.associateWith { st.snapshot.docJson(it, 10)!! }

        // 0.7.0 saves the library without the fields
        val saved = Json.parseToJsonElement(Library.json.encodeToString(lib)).jsonObject
        val old = reopen(JsonObject(saved - setOf("profile", "pinned", "playlistIds")).toString(), st)
        assertEquals(emptyList<String>(), (cycle(old, st, relay, 20, false) as Cycle.Done).publish)
        assertEquals(sam, old.profile)
        assertEquals(setOf("Gym"), old.pinned)

        // one you emptied yourself is in the file, and still goes everywhere
        old.profile = Profile()
        val cleared = reopen(Library.json.encodeToString(old), st)
        assertEquals(listOf("profile"), (cycle(cleared, st, relay, 30, false) as Cycle.Done).publish)
        assertEquals(Profile(), cleared.profile)
        file.delete()
    }

    @Test fun historyFollowsTheNewestPlay() {
        fun song(id: String) = Track(id, "", "y:$id")
        val file = Track("f", "", "l:/f")
        fun ids(l: Library) = l.recent.joinToString(" ") { it.key }
        fun Library.set(tracks: List<Track>) { recent.clear(); recent.addAll(tracks) }
        val a = Library()
        val b = Library()
        val sa = SyncState(lastFull = 10)
        val sb = SyncState(lastFull = 10)
        fun through(lib: Library, st: SyncState, relay: Map<String, String>, now: Long) =
            relay + (cycle(lib, st, relay, now, false) as Cycle.Done).publish.associateWith { st.snapshot.docJson(it, now)!! }
        // histories from before they synced interleave; a file stays where it was
        a.set(listOf(song("a1"), file, song("a2")))
        b.set(listOf(song("b1"), song("b2")))
        b.resume = 30.0
        var relay = through(a, sa, emptyMap(), 1000)
        relay = through(b, sb, relay, 1010)
        relay = through(a, sa, relay, 1020)
        assertEquals("y:a1 l:/f y:b1 y:a2 y:b2", ids(a))
        assertEquals("y:a1 y:b1 y:a2 y:b2", ids(b))
        assertEquals("the saved place was in another song", 0.0, b.resume, 0.0)
        // two plays between syncs keep their order, one of them a replay
        b.played(song("new"))
        b.played(song("b2"))
        relay = through(b, sb, relay, 2000)
        relay = through(a, sa, relay, 2010)
        assertEquals("y:b2 y:new y:a1 y:b1 y:a2", ids(b))
        assertEquals("y:b2 l:/f y:new y:a1 y:b1 y:a2", ids(a))
        // removed on one device, played again on the other since: the play stays, the other removal goes everywhere
        a.recent.removeAll { it.title == "new" || it.title == "a1" }
        b.played(song("new"))
        relay = through(b, sb, relay, 3000)
        relay = through(a, sa, relay, 3010)
        relay = through(b, sb, relay, 3020)
        assertEquals("y:new y:b2 y:b1 y:a2", ids(b))
        assertEquals("settled", relay, through(a, sa, relay, 3030))
        // the oldest fall off everywhere, without a trace that grows
        for (i in 59 downTo 0) b.played(song("n%02d".format(i)))
        relay = through(b, sb, relay, 4000)
        relay = through(a, sa, relay, 4010)
        assertEquals(RECENT + 1, a.recent.size)
        assertEquals("n00", a.recent[0].title)
        assertEquals(relay, through(b, sb, relay, 4020))
        assertTrue(sa.snapshot.recent.gone.size <= RECENT)
    }

    @Test fun newerProfileIsLeftAlone() {
        val lib = Library().apply { profile = Profile("Sam") }
        val st = SyncState(lastFull = now)
        assertFalse("profile" in done(cycle(lib, st, mapOf("profile" to """{"v":2}"""), now, false)))
        assertTrue(st.unsupported)
        assertEquals("Sam", lib.profile.name)
        assertEquals(ProfileDoc(), st.snapshot.profile)
        // once it can be read, the one already there wins as on any join
        done(cycle(lib, st, mapOf("profile" to """{"v":1,"name":{"value":"Alex","at":5}}"""), now + 10, false))
        assertEquals("Alex", lib.profile.name)
    }

    @Test fun cyclePublishesWhenRemoteDiffersEvenIfSnapshotMatches() {
        val lib = Library()
        lib.favorites += yt("a")
        val (st, remote) = synced(lib)
        assertTrue("nothing changed, nothing goes out", done(cycle(lib, st, remote, now + 10, false)).isEmpty())
        // a relay lost the doc, another holds an older one
        remote.remove("favorites")
        remote["feedback"] = Docs().docJson("feedback", now)!!.replace("\"unliked\"", "\"x\"")
        assertEquals(listOf("favorites"), done(cycle(lib, st, remote, now + 20, false)))
        val same = relays(st.snapshot)
        assertEquals("every doc once a week", listOf("favorites", "feedback", "playlists"), done(cycle(lib, st, same, now + 8 * 86400, false)))
    }

    @Test fun cycleSkipsUnsupportedDoc() {
        val lib = Library()
        lib.favorites += yt("a")
        val (st, remote) = synced(lib)
        remote["favorites"] = relays(favs(set(listOf(t("y:b", now))))).getValue("favorites").replace("\"v\":1", "\"v\":2")
        remote["feedback"] = "{not json"
        lib.favorites += yt("c")
        lib.feedback.hiddenGenres += "phonk"
        val publish = done(cycle(lib, st, remote, now + 10, false))
        assertTrue(st.unsupported)
        assertTrue("never written over a newer or unreadable doc: $publish", publish.isEmpty())
        assertEquals(listOf("y:a", "y:c"), keys(lib.favorites))
    }
}
