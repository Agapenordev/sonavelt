// The desktop's relay tests (relay.rs), the official NIP-44 vectors and the shared fixture, so both platforms read each other's events.
package app.sonavelt

import app.sonavelt.Nostr.Event
import app.sonavelt.Nostr.Identity
import app.sonavelt.Nostr.RelayMsg
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.SocketPolicy
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.File
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.util.Base64
import java.util.zip.Deflater
import java.util.zip.GZIPOutputStream
import kotlin.concurrent.thread

class NostrTest {
    @Test fun aClockThatIsBehindStillGetsItsChangesKept() {
        val id = Nostr.Identity.generate()
        val events = Nostr.seal(id, "favorites", "{}", 2000) + Nostr.seal(id, "feedback", "{}", 1500)
        val others = Nostr.seal(Nostr.Identity.generate(), "favorites", "{}", 5000)
        val newest = Nostr.newest(id, events + events[0].copy(createdAt = 9_999_999) + others)
        assertEquals(listOf(2001L, 2001L, 3000L), listOf(1700L, 2000L, 3000L).map { Nostr.Fetched(emptyMap(), emptyList(), newest).stamp(it) })
    }

    private val json = Json { ignoreUnknownKeys = true }

    // Gradle runs unit tests in android/app; the fixture is the desktop's
    private fun fixture() = Json.parseToJsonElement(File("../../src/sync_fixture.json").readText()).jsonObject

    private fun fixtureId() = Identity.fromHex(fixture().getValue("secret_key").jsonPrimitive.content)!!

    private fun hex(s: String) = s.chunked(2).map { it.toInt(16).toByte() }.toByteArray()

    private fun favorites(n: Int): String {
        val items = (0 until n).joinToString(",") {
            """{"id":"y:${"%06d".format(it)}","at":1766300000,"title":"Song number $it","artist":"Band ${it % 97}","duration":201.5,"album":null,"art":null}"""
        }
        return """{"v":1,"set":{"items":[$items],"gone":[]}}"""
    }

    private fun dTagOf(e: Event) = e.tags.first { it.firstOrNull() == "d" }[1]

    @Test fun nip44OfficialVectors() {
        val v = Json.parseToJsonElement(javaClass.getResource("/nip44.json")!!.readText()).jsonObject.getValue("v2").jsonObject
        val valid = v.getValue("valid").jsonObject
        val cases = valid.getValue("encrypt_decrypt").jsonArray
        assertEquals(5, cases.size)
        for (c in cases.map { it.jsonObject }) {
            val s = { k: String -> c.getValue(k).jsonPrimitive.content }
            val (sec1, sec2) = hex(s("sec1")) to hex(s("sec2"))
            val conv = Nip44.conversationKey(sec1, Identity.fromHex(s("sec2"))!!.pubkey)
            assertEquals(s("conversation_key"), conv.toHex())
            assertEquals(s("conversation_key"), Nip44.conversationKey(sec2, Identity.fromHex(s("sec1"))!!.pubkey).toHex())
            assertEquals(s("payload"), Nip44.encrypt(s("plaintext"), conv, hex(s("nonce"))))
            assertEquals(s("plaintext"), Nip44.decrypt(s("payload"), conv))
        }
        val lens = valid.getValue("calc_padded_len").jsonArray
        assertTrue(lens.size > 20)
        for (pair in lens) assertEquals(pair.jsonArray[1].jsonPrimitive.int, Nip44.paddedLen(pair.jsonArray[0].jsonPrimitive.int))

        val invalid = v.getValue("invalid").jsonObject.getValue("decrypt").jsonArray.map { it.jsonObject }
        assertTrue(invalid.any { "MAC" in it.getValue("note").jsonPrimitive.content })
        assertTrue(invalid.any { "version" in it.getValue("note").jsonPrimitive.content })
        for (c in invalid) {
            val note = c.getValue("note").jsonPrimitive.content
            assertThrows(note, Exception::class.java) {
                Nip44.decrypt(c.getValue("payload").jsonPrimitive.content, hex(c.getValue("conversation_key").jsonPrimitive.content))
            }
        }
        val conv = hex(cases[0].jsonObject.getValue("conversation_key").jsonPrimitive.content)
        assertThrows(Exception::class.java) { Nip44.encrypt("", conv) }
        assertThrows(Exception::class.java) { Nip44.encrypt("x".repeat(65_536), conv) }
        assertEquals("x".repeat(65_535), Nip44.decrypt(Nip44.encrypt("x".repeat(65_535), conv), conv))
    }

    @Test fun decryptsRustFixture() {
        val id = fixtureId()
        val sealed = fixture().getValue("relay").jsonObject.getValue("sealed").jsonObject
        val event = json.decodeFromJsonElement<Event>(sealed.getValue("event"))
        assertEquals(event.pubkey, id.pubkeyHex)
        assertEquals(event.id, Nostr.eventId(event.pubkey, event.createdAt, event.kind, event.tags, event.content))
        assertTrue(Nostr.verify(event))
        val docs = Nostr.open(id, listOf(event))
        assertEquals(sealed.getValue("doc").jsonPrimitive.content, docs[sealed.getValue("name").jsonPrimitive.content])
    }

    @Test fun dTagMatchesRust() {
        val id = fixtureId()
        val want = fixture().getValue("relay").jsonObject.getValue("d").jsonObject
        assertEquals(3, want.size)
        for ((name, tag) in want) {
            val got = Nostr.dTag(id, name)
            assertEquals(name, tag.jsonPrimitive.content, got)
            assertEquals(32, got.length)
            assertFalse("favorites" in got || "playlist" in got)
        }
        assertNotEquals(Nostr.dTag(id, "favorites"), Nostr.dTag(id, "feedback"))
        assertNotEquals(Nostr.dTag(id, "favorites"), Nostr.dTag(Identity.generate(), "favorites"))
    }

    @Test fun nsecIsBech32() {
        // NIP-19's own example
        val id = Identity.fromNsec("nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5")!!
        assertEquals(Identity.fromHex("67dea2ed018072d675f5415ecfaed7d2597555e202d85b3d65ea4e58d2d92ffa")!!.pubkeyHex, id.pubkeyHex)
        assertEquals("nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5", id.nsec())
        assertEquals(id.pubkeyHex, Identity.fromNsec("  NSEC1VL029MGPSPEDVA04G90VLTKH6FVH240ZQTV9K0T9AF8935KE9LAQSNLFE5\n")!!.pubkeyHex)
        for (bad in listOf("", "nsec1nope", "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe6",
                "npub1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5", "nsec1Vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5")) {
            assertNull(bad, Identity.fromNsec(bad))
        }
        assertFalse("nsec" in Identity.generate().toString())
    }

    @Test fun everyDocumentComesBack() {
        val id = Nostr.Identity.generate()
        fun index(pid: String) = """{"v":1,"set":{"items":[{"id":"$pid","at":5,"name":"Mix","pinned":false,"cover":null}],"gone":[]}}"""
        val plain = listOf("favorites", "feedback", "profile", "recent", "channels", "videos", "watched", "playlist:a", "video-playlist:b")
        val sent = plain.associateWith { """{"v":1}""" } + mapOf("playlists" to index("a"), "video-playlists" to index("b"))
        assertEquals(sent, Nostr.open(id, sent.flatMap { (name, json) -> Nostr.seal(id, name, json, 1766400000) }))
    }

    @Test fun sealOpenRoundtrip() {
        val id = Identity.generate()
        val doc = favorites(3)
        val events = Nostr.seal(id, "favorites", doc, 1766400000)
        assertEquals(1, events.size)
        assertEquals(30078, events[0].kind)
        assertEquals(1766400000, events[0].createdAt)
        assertEquals(listOf(listOf("d", Nostr.dTag(id, "favorites"))), events[0].tags)
        assertTrue(Nostr.verify(events[0]))
        assertEquals(mapOf("favorites" to doc), Nostr.open(id, events))
        val again = Identity.fromNsec(id.nsec())!!
        assertEquals(Nostr.dTag(id, "favorites"), Nostr.dTag(again, "favorites"))
        assertNull(Identity.fromNsec("nsec1nope"))
    }

    @Test fun bigDocSplitsAndRejoins() {
        val id = Identity.generate()
        val doc = favorites(5000)
        val events = Nostr.seal(id, "favorites", doc, 1766400000)
        assertTrue(events.size > 1)
        assertEquals(events.size, events.map(::dTagOf).toSet().size)
        assertEquals(Nostr.dTag(id, "favorites#1"), dTagOf(events[1]))
        assertEquals(doc, Nostr.open(id, events)["favorites"])
    }

    @Test fun missingPartMeansAbsent() {
        val id = Identity.generate()
        val events = Nostr.seal(id, "favorites", favorites(5000), 1766400000)
        assertTrue(Nostr.open(id, events.filterIndexed { i, _ -> i != 1 }).isEmpty())
        assertTrue(Nostr.open(id, events.drop(1)).isEmpty())
    }

    @Test fun partsOfTwoGenerationsAreAbsent() {
        val id = Identity.generate()
        val old = Nostr.seal(id, "favorites", favorites(5000), 1766400000)
        val new = Nostr.seal(id, "favorites", favorites(4000), 1766400100)
        assertTrue(Nostr.open(id, listOf(new[0], old[1])).isEmpty())
    }

    @Test fun newestEventWinsAndPlaylistsResolve() {
        val id = Identity.generate()
        val list = """{"v":1,"order_at":5,"order":[],"set":{"items":[],"gone":[]}}"""
        val index = """{"v":1,"set":{"items":[{"id":"0123456789abcdef","at":5,"name":"Gym","pinned":false,"cover":null}],"gone":[{"id":"fedcba9876543210","at":6}]}}"""
        val events = Nostr.seal(id, "favorites", favorites(2), 100) + Nostr.seal(id, "favorites", favorites(3), 200) +
            Nostr.seal(id, "playlists", index, 300) + Nostr.seal(id, "playlist:0123456789abcdef", list, 300) +
            Nostr.seal(id, "playlist:fedcba9876543210", list, 300) + Nostr.seal(id, "playlist:1111111111111111", list, 300)
        val docs = Nostr.open(id, events)
        assertEquals(favorites(3), docs["favorites"])
        assertEquals(list, docs["playlist:0123456789abcdef"])
        assertTrue("playlist:fedcba9876543210" in docs)
        assertFalse("playlist:1111111111111111" in docs)
    }

    @Test fun forgedEventIgnored() {
        val id = Identity.generate()
        val doc = favorites(3)
        val good = Nostr.seal(id, "favorites", doc, 100)
        val other = Identity.generate()
        val d = listOf(listOf("d", Nostr.dTag(id, "favorites")))
        // an attacker who knows the d tag still can't sign as us
        val foreign = Nostr.sign(other, 30078, d, good[0].content, 300)
        val forged = good[0].copy(content = "A" + good[0].content)
        val badSig = good[0].copy(sig = foreign.sig)
        // right author and d tag, wrong kind: only the kind check can drop it
        val note = Nostr.sign(id, 30079, d, good[0].content, 500)
        val untagged = Nostr.sign(id, 30078, listOf(listOf("e", "x")), good[0].content, 500)
        val wrongId = good[0].copy(createdAt = 600)
        val events = listOf(foreign, forged, badSig, note, untagged, wrongId)
        assertTrue(Nostr.open(id, events).isEmpty())
        assertEquals(doc, Nostr.open(id, events + good)["favorites"])
    }

    @Test fun lowestIdWinsATie() {
        val id = Identity.generate()
        val a = Nostr.seal(id, "favorites", favorites(2), 100)[0]
        val b = Nostr.seal(id, "favorites", favorites(3), 100)[0]
        val want = if (a.id < b.id) favorites(2) else favorites(3)
        assertEquals(want, Nostr.open(id, listOf(a, b))["favorites"])
        assertEquals(want, Nostr.open(id, listOf(b, a))["favorites"])
    }

    @Test fun unreadablePlaintextMeansAbsent() {
        val id = Identity.generate()
        val d = listOf(listOf("d", Nostr.dTag(id, "favorites")))
        val signed = { plain: String -> Nostr.sign(id, 30078, d, Nip44.encrypt(plain, Nip44.conversationKey(id.secret, id.pubkey)), 100) }
        val notGzip = Base64.getEncoder().encodeToString("plain text".toByteArray())
        val stamp = Nostr.sha256Hex(notGzip.toByteArray()).take(16)
        val badB64 = "!!!not base64"
        val badStamp = Nostr.sha256Hex(badB64.toByteArray()).take(16)
        for (plain in listOf("nonsense", "S1|$badStamp|0|1|$badB64", "S1|$stamp|0|1|$notGzip", "S1|0000000000000000|0|1|AAAA", "S1|$stamp|0|0|$notGzip")) {
            assertTrue(plain, Nostr.open(id, listOf(signed(plain))).isEmpty())
        }
    }

    @Test fun oversizedDocsAreAbsentNotCut() {
        val gz = ByteArrayOutputStream().also { out -> GZIPOutputStream(out).use { it.write("0123456789".toByteArray()) } }.toByteArray()
        assertEquals("0123456789", Nostr.gunzip(gz, 10))
        assertNull(Nostr.gunzip(gz, 9))
        val notUtf8 = ByteArrayOutputStream().also { out -> GZIPOutputStream(out).use { it.write(byteArrayOf(0xff.toByte(), 0xfe.toByte())) } }.toByteArray()
        assertNull(Nostr.gunzip(notUtf8, 10))
    }

    @Test fun relayMessages() {
        val id = fixtureId()
        val req = Json.parseToJsonElement(Nostr.reqMsg("s1", id)).jsonArray
        assertEquals("REQ", req[0].jsonPrimitive.content)
        assertEquals("s1", req[1].jsonPrimitive.content)
        assertEquals(30078, req[2].jsonObject.getValue("kinds").jsonArray[0].jsonPrimitive.int)
        assertEquals(id.pubkeyHex, req[2].jsonObject.getValue("authors").jsonArray[0].jsonPrimitive.content)

        val sealed = fixture().getValue("relay").jsonObject.getValue("sealed").jsonObject.getValue("event")
        val line = buildJsonArray { add(JsonPrimitive("EVENT")); add(JsonPrimitive("s1")); add(sealed) }.toString()
        assertTrue(Nostr.parseRelayMsg(line) is RelayMsg.Ev)
        assertEquals(RelayMsg.Eose, Nostr.parseRelayMsg("""["EOSE","s1"]"""))
        assertEquals(RelayMsg.Ok("ab", false, "blocked: no"), Nostr.parseRelayMsg("""["OK","ab",false,"blocked: no"]"""))
        assertEquals(RelayMsg.Ok("ab", true, ""), Nostr.parseRelayMsg("""["OK","ab",true,""]"""))
        assertEquals(RelayMsg.Other, Nostr.parseRelayMsg("""["NOTICE","slow down"]"""))
        for (junk in listOf("", "nope", "[]", "{}", """["EVENT"]""", """["EVENT","s",{"id":1}]""", """["OK",1,2]""", """["OK","ab","true"]""", "[1,2,3]")) {
            assertEquals(junk, RelayMsg.Other, Nostr.parseRelayMsg(junk))
        }
        val ev = json.decodeFromJsonElement<Event>(sealed)
        val m = Json.parseToJsonElement(Nostr.eventMsg(ev)).jsonArray
        assertEquals("EVENT", m[0].jsonPrimitive.content)
        assertEquals(sealed, m[1])
        assertEquals("""["CLOSE","s1"]""", Nostr.closeMsg("s1"))
    }

    @Test fun eventIdEscapesLikeNip01() {
        val content = "line\nquote\" back\\ tab\t cr\r bs\b ff\u000c nul\u0000 é 🎵"
        val text = Nostr.serialize("ab", 1, 1, listOf(listOf("d", "x")), content)
        assertEquals("""[0,"ab",1,1,[["d","x"]],"line\nquote\" back\\ tab\t cr\r bs\b ff\f nul\u0000 é 🎵"]""", text)
    }

    @Test fun relayUrls() {
        assertEquals("wss://relay.example.com", Nostr.relayUrl("wss://relay.example.com", false))
        assertEquals("wss://relay.example.com:7777/path", Nostr.relayUrl("wss://relay.example.com:7777/path", false))
        for (bad in listOf("", "https://x.com", "wss://", "wss://:1", "wss://x.com:notaport", "wss://x.com:99999999999", "wss://x.com:65536", "wss://x.com:\u0663", "wss://u@x.com", "wss://[::1]:80", "relay.damus.io", "ws://127.0.0.1:80")) {
            assertNull(bad, Nostr.relayUrl(bad, false))
        }
        assertEquals("ws://127.0.0.1:80", Nostr.relayUrl("ws://127.0.0.1:80", true))
    }

    private val servers = mutableListOf<MockWebServer>()

    @After fun stopServers() = servers.forEach { runCatching { it.shutdown() } }

    private fun relay(response: MockResponse): String {
        val server = MockWebServer().also { servers += it }
        server.enqueue(response)
        server.start()
        return "ws://${server.hostName}:${server.port}"
    }

    private fun wsRelay(onText: (WebSocket, String) -> Unit) = relay(MockResponse().withWebSocketUpgrade(object : WebSocketListener() {
        override fun onMessage(webSocket: WebSocket, text: String) = onText(webSocket, text)

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
            webSocket.close(1000, null)
        }
    }))

    /** Says nothing at all: takes the connection and never answers the handshake. */
    private fun silentRelay() = relay(MockResponse().setSocketPolicy(SocketPolicy.NO_RESPONSE))

    /** Finishes the websocket handshake, then says nothing. */
    private fun muteRelay() = wsRelay { _, _ -> }

    /** Answers REQ with these events and EOSE, and OKs every EVENT. */
    private fun goodRelay(events: List<Event>, accept: Boolean = true) = wsRelay { ws, text ->
        val msg = Json.parseToJsonElement(text).jsonArray
        when (msg[0].jsonPrimitive.content) {
            "REQ" -> {
                val sub = msg[1].jsonPrimitive.content
                for (e in events) ws.send("""["EVENT","$sub",${Json.encodeToString(Event.serializer(), e)}]""")
                ws.send("""["EOSE","$sub"]""")
            }
            "EVENT" -> ws.send("""["OK","${msg[1].jsonObject.getValue("id").jsonPrimitive.content}",$accept,""]""")
        }
    }

    @Test fun stallingRelaysHitTheDeadline() {
        val id = fixtureId()
        val events = Nostr.seal(id, "favorites", favorites(3), 1766400000)
        for ((kind, make) in listOf("silent" to ::silentRelay, "mute" to ::muteRelay)) {
            var t = System.nanoTime()
            val (got, answered) = Nostr.fetchWithin(listOf(make()), id, 1000, plain = true)
            assertEquals(kind, 0 to 0, got.size to answered.size)
            assertTrue("fetch $kind: ${(System.nanoTime() - t) / 1_000_000} ms", System.nanoTime() - t < 2_000_000_000)

            t = System.nanoTime()
            assertEquals(kind, emptyList<String>(), Nostr.publishWithin(listOf(make()), events, 1000, plain = true))
            assertTrue("publish $kind: ${(System.nanoTime() - t) / 1_000_000} ms", System.nanoTime() - t < 2_000_000_000)
        }
    }

    @Test fun unresolvableOrRefusedRelaysReturnQuickly() {
        val id = fixtureId()
        val t = System.nanoTime()
        assertTrue(Nostr.fetchWithin(listOf("wss://nonexistent.invalid", "ws://127.0.0.1:1", "wss://", "http://x.com"), id, 1000, plain = true).second.isEmpty())
        assertTrue("${(System.nanoTime() - t) / 1_000_000} ms", System.nanoTime() - t < 2_000_000_000)
        assertEquals(emptyList<String>(), Nostr.publishWithin(listOf("ws://127.0.0.1:1"), Nostr.seal(id, "favorites", favorites(1), 1), 1000, plain = true))
        // plain ws:// is for tests only
        assertTrue(Nostr.fetch(listOf(goodRelay(emptyList())), id).second.isEmpty())
    }

    @Test fun fetchReturnsEventsAndNamesTheRelaysThatAnswered() {
        val id = fixtureId()
        val events = Nostr.seal(id, "favorites", favorites(3), 1766400000)
        // another author's event, and one of ours of another kind, are dropped as they arrive
        val foreign = Nostr.seal(Identity.generate(), "favorites", favorites(1), 1766400000)
        val otherKind = events[0].let { Nostr.sign(id, 1, it.tags, it.content, it.createdAt) }
        val good = goodRelay(foreign + events + otherKind)
        val (got, answered) = Nostr.fetchWithin(listOf(muteRelay(), good, "ws://127.0.0.1:1"), id, 1000, plain = true)
        assertEquals(events, got)
        assertEquals(listOf(good), answered)
        assertEquals(favorites(3), Nostr.open(id, got)["favorites"])
    }

    @Test fun publishNamesRelaysThatTookEveryEvent() {
        val id = fixtureId()
        val events = Nostr.seal(id, "favorites", favorites(5000), 1766400000)
        assertTrue(events.size > 1)
        val good = goodRelay(emptyList())
        assertEquals(listOf(good), Nostr.publishWithin(listOf(goodRelay(emptyList(), accept = false), good, muteRelay()), events, 1000, plain = true))
        assertEquals(emptyList<String>(), Nostr.publishWithin(listOf(goodRelay(emptyList())), emptyList(), 1000, plain = true))
    }

    private val rawServers = mutableListOf<ServerSocket>()
    private val offered = mutableListOf<String>()

    @After fun stopRawServers() = rawServers.forEach { runCatching { it.close() } }

    /** A relay on a raw socket: answers the upgrade (plus `extra` header lines), notes any extension offered, then runs `script`. */
    private fun rawRelay(extra: String = "", script: (DataInputStream, OutputStream) -> Unit): String {
        val server = ServerSocket(0, 1, InetAddress.getLoopbackAddress()).also { rawServers += it }
        thread(isDaemon = true) {
            runCatching {
                server.accept().use { socket ->
                    val input = DataInputStream(socket.getInputStream())
                    val out = socket.getOutputStream()
                    val head = StringBuilder()
                    while (!head.endsWith("\r\n\r\n")) head.append(input.read().toChar())
                    val lines = head.lines()
                    synchronized(offered) { offered += lines.filter { it.startsWith("Sec-WebSocket-Extensions", ignoreCase = true) } }
                    val key = lines.first { it.startsWith("Sec-WebSocket-Key:", ignoreCase = true) }.substringAfter(':').trim()
                    out.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${Nostr.acceptFor(key)}\r\n$extra\r\n".toByteArray())
                    out.flush()
                    script(input, out)
                    Thread.sleep(3000)
                }
            }
        }
        return "ws://127.0.0.1:${server.localPort}"
    }

    /** An unmasked server frame; `length` can claim more than is sent. */
    private fun frame(opcode: Int, payload: ByteArray, fin: Boolean = true, rsv1: Boolean = false, length: Long = payload.size.toLong()): ByteArray {
        val out = ByteArrayOutputStream()
        out.write((if (fin) 0x80 else 0) or (if (rsv1) 0x40 else 0) or opcode)
        when {
            length < 126 -> out.write(length.toInt())
            length <= 0xffff -> { out.write(126); out.write((length shr 8).toInt()); out.write(length.toInt()) }
            else -> { out.write(127); for (i in 7 downTo 0) out.write((length shr (8 * i)).toInt()) }
        }
        out.write(payload)
        return out.toByteArray()
    }

    private fun text(s: String) = frame(0x1, s.toByteArray())

    /** One masked client frame: opcode and unmasked payload. */
    private fun clientFrame(input: DataInputStream): Pair<Int, ByteArray> {
        val b0 = input.read()
        val b1 = input.read()
        assertTrue("client frames are masked", b1 and 0x80 != 0)
        val len = when (val l = b1 and 0x7f) { 126 -> input.readUnsignedShort().toLong(); 127 -> input.readLong(); else -> l.toLong() }
        val mask = ByteArray(4).also(input::readFully)
        val payload = ByteArray(len.toInt()).also(input::readFully)
        return (b0 and 0x0f) to ByteArray(payload.size) { (payload[it].toInt() xor mask[it % 4].toInt()).toByte() }
    }

    private val eose = """["EOSE","sonavelt"]"""

    /** Reads the REQ, then sends `frames`, then EOSE. */
    private fun scripted(vararg frames: ByteArray, extra: String = "") = rawRelay(extra) { input, out ->
        assertEquals(0x1, clientFrame(input).first)
        frames.forEach(out::write)
        out.write(text(eose))
        out.flush()
    }

    @Test fun compressedMessagesAreRefused() {
        val id = fixtureId()
        // 64 MiB of zeros deflate to about 64 KB: inflating them is what a hostile relay would want
        val deflater = Deflater(Deflater.BEST_COMPRESSION, true)
        deflater.setInput(ByteArray(64 shl 20))
        deflater.finish()
        val bomb = ByteArrayOutputStream().also { out -> val buf = ByteArray(65_536); while (!deflater.finished()) out.write(buf, 0, deflater.deflate(buf)) }.toByteArray()
        val negotiated = scripted(frame(0x1, bomb, rsv1 = true), extra = "Sec-WebSocket-Extensions: permessage-deflate\r\n")
        val unasked = scripted(frame(0x1, bomb, rsv1 = true))
        val t = System.nanoTime()
        assertEquals(0 to 0, Nostr.fetchWithin(listOf(negotiated, unasked), id, 5000, plain = true).let { it.first.size to it.second.size })
        assertTrue("${(System.nanoTime() - t) / 1_000_000} ms", System.nanoTime() - t < 2_000_000_000)
        assertEquals(emptyList<String>(), synchronized(offered) { offered.toList() })
    }

    @Test fun oversizedMessagesAreRefused() {
        val id = fixtureId()
        val claimsAGigabyte = scripted(frame(0x1, ByteArray(0), length = 1L shl 30))
        val overflows = scripted(frame(0x1, byteArrayOf(1), fin = false), frame(0x0, ByteArray(0), length = Long.MAX_VALUE))
        val half = ByteArray(600_000) { 'x'.code.toByte() }
        val fragmented = scripted(frame(0x1, half, fin = false), frame(0x0, half))
        val notice = """["NOTICE","${"x".repeat((1 shl 20) - 13)}"]"""
        assertEquals(1 shl 20, notice.length)
        val atTheLimit = scripted(text(notice))
        val t = System.nanoTime()
        val (_, answered) = Nostr.fetchWithin(listOf(claimsAGigabyte, overflows, fragmented, atTheLimit), id, 5000, plain = true)
        assertEquals(listOf(atTheLimit), answered)
        assertTrue("${(System.nanoTime() - t) / 1_000_000} ms", System.nanoTime() - t < 2_000_000_000)
    }

    @Test fun pingsAreAnswered() {
        val id = fixtureId()
        val relay = rawRelay { input, out ->
            assertEquals(0x1, clientFrame(input).first)
            out.write(frame(0x9, "hi".toByteArray()))
            out.flush()
            val (op, payload) = clientFrame(input)
            if (op == 0xA && String(payload) == "hi") out.write(text(eose))
            out.flush()
        }
        assertEquals(listOf(relay), Nostr.fetchWithin(listOf(relay), id, 2000, plain = true).second)
    }

    // Network: SONAVELT_LIVE=1 ./gradlew testDebugUnitTest --tests app.sonavelt.NostrTest.liveRelayRoundtrip --rerun
    @Test fun liveRelayRoundtrip() {
        assumeTrue("talks to the default public relays", System.getenv("SONAVELT_LIVE") == "1")
        val id = Identity.generate()
        val relays = Nostr.DEFAULT_RELAYS
        val rng = java.util.Random(12345)
        val next = { "%016x".format(rng.nextLong()) }
        // random titles don't compress, so the sealed doc is over one 30 000 character part
        val items = (0 until 900).joinToString(",") {
            """{"id":"y:${"%06d".format(it)}","at":1766300000,"title":"${next()}${next()}${next()}","artist":"${next()}","duration":201.5,"album":null,"art":null}"""
        }
        val doc = """{"v":1,"set":{"items":[$items],"gone":[]}}"""
        val events = Nostr.seal(id, "favorites", doc, System.currentTimeMillis() / 1000)
        assertTrue(events.size >= 2)
        // as a sync runs it: fetch, then publish right after, then the next device fetches
        assertEquals(relays, Nostr.fetch(relays, id).second)
        assertEquals(relays, Nostr.publish(relays, events))
        val (got, answered) = Nostr.fetch(relays, id)
        assertEquals(relays, answered)
        assertEquals(doc, Nostr.open(id, got)["favorites"])
    }

}
