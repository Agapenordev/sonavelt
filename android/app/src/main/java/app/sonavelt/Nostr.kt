// Nostr events for synced documents, the same as the desktop's relay.rs: gzip, base64, parts, NIP-44 to our own key, kind 30078.
package app.sonavelt

import fr.acinq.secp256k1.Secp256k1
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.put
import okhttp3.Dispatcher
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.charset.CodingErrorAction
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.Base64
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.zip.GZIPInputStream
import java.util.zip.GZIPOutputStream
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import kotlin.concurrent.thread

private val secp: Secp256k1 get() = Secp256k1.get()

private val random = SecureRandom()

internal fun ByteArray.toHex() = joinToString("") { "%02x".format(it) }

/** Null unless `s` is lowercase hex of whole bytes. */
private fun unhex(s: String): ByteArray? {
    if (s.length % 2 != 0) return null
    val digit = { c: Char -> if (c in '0'..'9' || c in 'a'..'f') c.digitToInt(16) else -1 }
    return ByteArray(s.length / 2) { i ->
        val (hi, lo) = digit(s[2 * i]) to digit(s[2 * i + 1])
        if (hi < 0 || lo < 0) return null
        (hi * 16 + lo).toByte()
    }
}

private fun hmac(key: ByteArray, data: ByteArray): ByteArray = Mac.getInstance("HmacSHA256").run {
    init(SecretKeySpec(key, "HmacSHA256"))
    doFinal(data)
}

/** Invalid UTF-8 is an error, never replacement characters. */
private fun utf8(bytes: ByteArray): String = Charsets.UTF_8.newDecoder()
    .onMalformedInput(CodingErrorAction.REPORT).onUnmappableCharacter(CodingErrorAction.REPORT)
    .decode(ByteBuffer.wrap(bytes)).toString()

/** NIP-19 keys are bech32 (not bech32m). */
internal object Bech32 {
    private const val CHARSET = "qpzry9x8gf2tvdw0s3jn54khce6mua7l"
    private val GEN = intArrayOf(0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3)

    private fun polymod(values: IntArray): Int {
        var chk = 1
        for (v in values) {
            val top = chk ushr 25
            chk = (chk and 0x1ffffff) shl 5 xor v
            for (i in 0..4) if ((top ushr i) and 1 != 0) chk = chk xor GEN[i]
        }
        return chk
    }

    private fun hrpExpand(hrp: String) = hrp.map { it.code ushr 5 }.toIntArray() + 0 + hrp.map { it.code and 31 }.toIntArray()

    private fun convert(data: IntArray, from: Int, to: Int, pad: Boolean): IntArray? {
        var (acc, bits) = 0 to 0
        val out = mutableListOf<Int>()
        val max = (1 shl to) - 1
        for (v in data) {
            acc = (acc shl from) or v
            bits += from
            while (bits >= to) {
                bits -= to
                out += (acc ushr bits) and max
            }
        }
        if (pad) {
            if (bits > 0) out += (acc shl (to - bits)) and max
        } else if (bits >= from || (acc shl (to - bits)) and max != 0) {
            return null
        }
        return out.toIntArray()
    }

    fun encode(hrp: String, bytes: ByteArray): String {
        val data = convert(bytes.map { it.toInt() and 0xff }.toIntArray(), 8, 5, true)!!
        val mod = polymod(hrpExpand(hrp) + data + IntArray(6)) xor 1
        val sum = IntArray(6) { (mod ushr (5 * (5 - it))) and 31 }
        return hrp + "1" + (data + sum).joinToString("") { CHARSET[it].toString() }
    }

    fun decode(text: String): Pair<String, ByteArray>? {
        if (text != text.lowercase() && text != text.uppercase()) return null
        val s = text.lowercase()
        val sep = s.lastIndexOf('1')
        if (sep < 1 || sep + 7 > s.length || s.any { it.code !in 33..126 }) return null
        val hrp = s.substring(0, sep)
        val data = s.substring(sep + 1).map { CHARSET.indexOf(it).takeIf { i -> i >= 0 } ?: return null }.toIntArray()
        if (polymod(hrpExpand(hrp) + data) != 1) return null
        val bytes = convert(data.copyOf(data.size - 6), 5, 8, false) ?: return null
        return hrp to ByteArray(bytes.size) { bytes[it].toByte() }
    }
}

/** NIP-44 v2, by hand: Android's providers only offer ChaCha20 inside ChaCha20-Poly1305, and NIP-44 needs the bare cipher. */
internal object Nip44 {
    private val SALT = "nip44-v2".toByteArray()

    /** HKDF-extract of the shared point's raw x coordinate (not hashed, unlike libsecp256k1's default ECDH). */
    fun conversationKey(secret: ByteArray, pubX: ByteArray): ByteArray {
        require(pubX.size == 32)
        val shared = secp.pubKeyTweakMul(byteArrayOf(2) + pubX, secret)
        return hmac(SALT, shared.copyOfRange(1, 33))
    }

    private fun expand(prk: ByteArray, info: ByteArray, length: Int): ByteArray {
        val out = ByteArrayOutputStream()
        var t = ByteArray(0)
        var i = 1
        while (out.size() < length) {
            t = hmac(prk, t + info + byteArrayOf(i++.toByte()))
            out.write(t)
        }
        return out.toByteArray().copyOf(length)
    }

    fun paddedLen(len: Int): Int {
        if (len <= 32) return 32
        val next = Integer.highestOneBit(len - 1) shl 1
        val chunk = if (next <= 256) 32 else next / 8
        return chunk * ((len - 1) / chunk + 1)
    }

    fun encrypt(plain: String, conv: ByteArray, nonce: ByteArray = ByteArray(32).also(random::nextBytes)): String {
        val bytes = plain.toByteArray()
        require(bytes.size in 1..65_535) { "plaintext must be 1 to 65535 bytes" }
        val keys = expand(conv, nonce, 76)
        val padded = ByteArray(2 + paddedLen(bytes.size))
        padded[0] = (bytes.size ushr 8).toByte()
        padded[1] = bytes.size.toByte()
        bytes.copyInto(padded, 2)
        val ct = chacha20(keys.copyOfRange(0, 32), keys.copyOfRange(32, 44), padded)
        val mac = hmac(keys.copyOfRange(44, 76), nonce + ct)
        return Base64.getEncoder().encodeToString(byteArrayOf(2) + nonce + ct + mac)
    }

    fun decrypt(payload: String, conv: ByteArray): String {
        require(payload.isNotEmpty() && payload[0] != '#') { "unknown encryption version" }
        require(payload.length in 132..87_472) { "invalid payload size" }
        val data = Base64.getDecoder().decode(payload)
        require(data.size in 99..65_603) { "invalid data size" }
        require(data[0] == 2.toByte()) { "unknown encryption version" }
        val nonce = data.copyOfRange(1, 33)
        val ct = data.copyOfRange(33, data.size - 32)
        val keys = expand(conv, nonce, 76)
        require(MessageDigest.isEqual(hmac(keys.copyOfRange(44, 76), nonce + ct), data.copyOfRange(data.size - 32, data.size))) { "invalid MAC" }
        val padded = chacha20(keys.copyOfRange(0, 32), keys.copyOfRange(32, 44), ct)
        val len = (padded[0].toInt() and 0xff shl 8) or (padded[1].toInt() and 0xff)
        require(len >= 1 && padded.size == 2 + paddedLen(len)) { "invalid padding" }
        return utf8(padded.copyOfRange(2, 2 + len))
    }

    /** RFC 8439 ChaCha20 with the block counter starting at 0, as NIP-44 uses it. */
    fun chacha20(key: ByteArray, nonce: ByteArray, data: ByteArray): ByteArray {
        val word = { b: ByteArray, at: Int -> (0..3).fold(0) { w, i -> w or ((b[at + i].toInt() and 0xff) shl (8 * i)) } }
        val state = IntArray(16)
        state[0] = 0x61707865; state[1] = 0x3320646e; state[2] = 0x79622d32; state[3] = 0x6b206574
        for (i in 0 until 8) state[4 + i] = word(key, 4 * i)
        for (i in 0 until 3) state[13 + i] = word(nonce, 4 * i)
        val out = ByteArray(data.size)
        val x = IntArray(16)
        for (block in 0 until (data.size + 63) / 64) {
            state[12] = block
            state.copyInto(x)
            repeat(10) {
                quarter(x, 0, 4, 8, 12); quarter(x, 1, 5, 9, 13); quarter(x, 2, 6, 10, 14); quarter(x, 3, 7, 11, 15)
                quarter(x, 0, 5, 10, 15); quarter(x, 1, 6, 11, 12); quarter(x, 2, 7, 8, 13); quarter(x, 3, 4, 9, 14)
            }
            for (i in 0 until 16) {
                val w = x[i] + state[i]
                for (b in 0..3) {
                    val p = block * 64 + 4 * i + b
                    if (p < data.size) out[p] = (data[p].toInt() xor (w ushr (8 * b))).toByte()
                }
            }
        }
        return out
    }

    private fun quarter(x: IntArray, a: Int, b: Int, c: Int, d: Int) {
        x[a] += x[b]; x[d] = (x[d] xor x[a]).rotateLeft(16)
        x[c] += x[d]; x[b] = (x[b] xor x[c]).rotateLeft(12)
        x[a] += x[b]; x[d] = (x[d] xor x[a]).rotateLeft(8)
        x[c] += x[d]; x[b] = (x[b] xor x[c]).rotateLeft(7)
    }
}

object Nostr {
    private const val KIND = 30078
    private const val PART = 30_000
    private const val DOC_LIMIT = 64L shl 20
    private const val RELAY_TIMEOUT_MS = 10_000L
    private const val MAX_EVENTS = 5_000
    private const val MAX_BYTES = 64L shl 20

    val DEFAULT_RELAYS = listOf("wss://relay.damus.io", "wss://nos.lol", "wss://relay.primal.net")

    class Identity private constructor(internal val secret: ByteArray) {
        /** The x-only public key, as Nostr uses it. */
        internal val pubkey: ByteArray = secp.pubkeyCreate(secret).copyOfRange(1, 33)
        internal val pubkeyHex = pubkey.toHex()
        internal val selfKey: ByteArray by lazy { Nip44.conversationKey(secret, pubkey) }

        fun nsec(): String = Bech32.encode("nsec", secret)

        override fun toString() = "Identity(pubkey=$pubkeyHex)"

        companion object {
            fun generate(): Identity {
                while (true) fromBytes(ByteArray(32).also(random::nextBytes))?.let { return it }
            }

            /** Null when `nsec` isn't a valid NIP-19 secret key. */
            fun fromNsec(nsec: String): Identity? = Bech32.decode(nsec.trim())?.takeIf { it.first == "nsec" }?.second?.let(::fromBytes)

            internal fun fromHex(hex: String): Identity? = unhex(hex)?.let(::fromBytes)

            private fun fromBytes(b: ByteArray) = b.takeIf { it.size == 32 && runCatching { secp.secKeyVerify(it) }.getOrDefault(false) }?.let(::Identity)
        }
    }

    @Serializable
    data class Event(
        val id: String,
        val pubkey: String,
        @SerialName("created_at") val createdAt: Long,
        val kind: Int,
        val tags: List<List<String>>,
        val content: String,
        val sig: String,
    )

    private val json = Json { ignoreUnknownKeys = true }

    internal fun sha256Hex(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).toHex()

    /** NIP-01's id preimage; kotlinx escapes strings the way NIP-01 asks. */
    internal fun serialize(pubkey: String, createdAt: Long, kind: Int, tags: List<List<String>>, content: String) = buildJsonArray {
        add(JsonPrimitive(0))
        add(JsonPrimitive(pubkey))
        add(JsonPrimitive(createdAt))
        add(JsonPrimitive(kind))
        add(JsonArray(tags.map { t -> JsonArray(t.map(::JsonPrimitive)) }))
        add(JsonPrimitive(content))
    }.toString()

    internal fun eventId(pubkey: String, createdAt: Long, kind: Int, tags: List<List<String>>, content: String) =
        sha256Hex(serialize(pubkey, createdAt, kind, tags, content).toByteArray())

    internal fun sign(id: Identity, kind: Int, tags: List<List<String>>, content: String, createdAt: Long): Event {
        val eid = eventId(id.pubkeyHex, createdAt, kind, tags, content)
        val sig = secp.signSchnorr(unhex(eid)!!, id.secret, ByteArray(32).also(random::nextBytes))
        return Event(eid, id.pubkeyHex, createdAt, kind, tags, content, sig.toHex())
    }

    /** The id is the hash of the rest, and the author signed it. */
    internal fun verify(e: Event): Boolean = runCatching {
        val (id, sig, pk) = Triple(unhex(e.id), unhex(e.sig), unhex(e.pubkey))
        id != null && sig?.size == 64 && pk?.size == 32 &&
            e.id == eventId(e.pubkey, e.createdAt, e.kind, e.tags, e.content) && secp.verifySchnorr(sig, id, pk)
    }.getOrDefault(false)

    /** Names on the relay are hashed, so nothing readable about the library is in a tag. */
    fun dTag(id: Identity, name: String): String = hmac(id.secret, "sonavelt:$name".toByteArray()).copyOf(16).toHex()

    private fun partName(name: String, i: Int) = if (i == 0) name else "$name#$i"

    fun seal(id: Identity, name: String, json: String, now: Long): List<Event> = runCatching {
        val gz = ByteArrayOutputStream().also { out -> GZIPOutputStream(out).use { it.write(json.toByteArray()) } }.toByteArray()
        val b64 = Base64.getEncoder().encodeToString(gz)
        val stamp = sha256Hex(b64.toByteArray()).take(16)
        val slices = b64.chunked(PART)
        slices.mapIndexed { i, slice ->
            val content = Nip44.encrypt("S1|$stamp|$i|${slices.size}|$slice", id.selfKey)
            sign(id, KIND, listOf(listOf("d", dTag(id, partName(name, i)))), content, now)
        }
    }.getOrDefault(emptyList())

    private class Part(val stamp: String, val i: Int, val n: Int, val slice: String)

    private fun parsePart(plain: String): Part? {
        val f = plain.split('|', limit = 5)
        if (f.size != 5 || f[0] != "S1") return null
        return Part(f[1], f[2].toIntOrNull() ?: return null, f[3].toIntOrNull() ?: return null, f[4])
    }

    private fun openDoc(id: Identity, newest: Map<String, Event>, name: String): String? {
        fun read(i: Int) = newest[dTag(id, partName(name, i))]?.let { runCatching { Nip44.decrypt(it.content, id.selfKey) }.getOrNull() }
        val first = parsePart(read(0) ?: return null)?.takeIf { it.i == 0 && it.n >= 1 } ?: return null
        val b64 = StringBuilder(first.slice)
        for (i in 1 until first.n) {
            val p = parsePart(read(i) ?: return null) ?: return null
            if (p.stamp != first.stamp || p.i != i || p.n != first.n) return null
            b64.append(p.slice)
        }
        if (sha256Hex(b64.toString().toByteArray()).take(16) != first.stamp) return null
        val gz = runCatching { Base64.getDecoder().decode(b64.toString()) }.getOrNull() ?: return null
        return gunzip(gz, DOC_LIMIT)
    }

    /** Null when the output is over `limit`, never a truncated document. */
    internal fun gunzip(gz: ByteArray, limit: Long): String? = runCatching {
        val out = ByteArrayOutputStream()
        GZIPInputStream(gz.inputStream()).use { input ->
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = input.read(buf)
                if (n < 0) break
                if (out.size() + n.toLong() > limit) return null
                out.write(buf, 0, n)
            }
        }
        utf8(out.toByteArray())
    }.getOrNull()

    /** The documents in `events`: per d tag the newest signed event of ours, and only docs with every part present. */
    fun open(id: Identity, events: List<Event>): Map<String, String> {
        val newest = HashMap<String, Event>()
        for (e in events) {
            if (e.kind != KIND || e.pubkey != id.pubkeyHex || !verify(e)) continue
            val d = e.tags.firstOrNull { it.size >= 2 && it[0] == "d" }?.get(1) ?: continue
            val slot = newest[d]
            if (slot == null || e.createdAt > slot.createdAt || e.createdAt == slot.createdAt && e.id < slot.id) newest[d] = e
        }
        val docs = sortedMapOf<String, String>()
        for (name in listOf("favorites", "feedback", "playlists")) openDoc(id, newest, name)?.let { docs[name] = it }
        val index = Docs()
        if (docs["playlists"]?.let { index.putDoc("playlists", it) == null } == true) {
            for (pid in index.index.items.map { it.id } + index.index.gone.map { it.id }) {
                val name = "playlist:$pid"
                openDoc(id, newest, name)?.let { docs[name] = it }
            }
        }
        return docs
    }

    sealed class RelayMsg {
        data class Ev(val event: Event) : RelayMsg()
        data object Eose : RelayMsg()
        /** `message` is the relay's reason ("rate-limited: ..."), for reading in a debugger and tests. */
        data class Ok(val id: String, val accepted: Boolean, val message: String) : RelayMsg()
        data object Notice : RelayMsg()
        data object Other : RelayMsg()
    }

    internal fun reqMsg(sub: String, id: Identity) = buildJsonArray {
        add(JsonPrimitive("REQ"))
        add(JsonPrimitive(sub))
        add(buildJsonObject {
            put("kinds", buildJsonArray { add(JsonPrimitive(KIND)) })
            put("authors", buildJsonArray { add(JsonPrimitive(id.pubkeyHex)) })
        })
    }.toString()

    internal fun eventMsg(e: Event) = buildJsonArray {
        add(JsonPrimitive("EVENT"))
        add(json.encodeToJsonElement(Event.serializer(), e))
    }.toString()

    internal fun closeMsg(sub: String) = buildJsonArray {
        add(JsonPrimitive("CLOSE"))
        add(JsonPrimitive(sub))
    }.toString()

    internal fun parseRelayMsg(text: String): RelayMsg = runCatching {
        val v = json.parseToJsonElement(text).jsonArray
        val str = { i: Int -> (v.getOrNull(i) as? JsonPrimitive)?.takeIf { it.isString }?.content }
        when (str(0)) {
            "EVENT" -> RelayMsg.Ev(json.decodeFromJsonElement(Event.serializer(), v[2]))
            "EOSE" -> RelayMsg.Eose
            "OK" -> {
                val accepted = (v.getOrNull(2) as? JsonPrimitive)?.takeIf { !it.isString }?.booleanOrNull
                RelayMsg.Ok(str(1) ?: return RelayMsg.Other, accepted ?: return RelayMsg.Other, str(3).orEmpty())
            }
            "NOTICE" -> RelayMsg.Notice
            else -> RelayMsg.Other
        }
    }.getOrDefault(RelayMsg.Other)

    /** Relay URLs come from settings: only `wss://host[:port][/path]` is dialled (plain `ws://` only in tests). */
    internal fun relayUrl(url: String, plain: Boolean): String? {
        val rest = when {
            url.startsWith("wss://") -> url.removePrefix("wss://")
            plain && url.startsWith("ws://") -> url.removePrefix("ws://")
            else -> return null
        }
        val authority = rest.split('/', '?', '#').first()
        val colon = authority.lastIndexOf(':')
        val host = if (colon < 0) authority else authority.substring(0, colon)
        if (colon >= 0 && authority.substring(colon + 1).let { p -> !p.all { it in '0'..'9' } || (p.toIntOrNull() ?: -1) !in 0..65_535 }) return null
        if (host.isEmpty() || host.any { it in "@[] " }) return null
        return url
    }

    private val http by lazy {
        // the default allows 5 open sockets per host; relays sharing one shouldn't queue behind each other's deadline
        OkHttpClient.Builder().dispatcher(Dispatcher().apply { maxRequestsPerHost = 16 }).build()
    }

    private fun clientWithin(timeoutMs: Long) = http.newBuilder()
        .connectTimeout(timeoutMs, TimeUnit.MILLISECONDS).readTimeout(timeoutMs, TimeUnit.MILLISECONDS)
        .writeTimeout(timeoutMs, TimeUnit.MILLISECONDS).callTimeout(timeoutMs, TimeUnit.MILLISECONDS).build()

    /**
     * One websocket to `url`, closed by `timeoutMs` at the latest. `onText` runs under a lock and returns true when the
     * exchange is over; `finish` reads the result under the same lock, so a late frame can't change it, and says whether
     * the relay answered, in which case `bye` is sent before a clean close.
     */
    private fun <T> exchange(
        client: OkHttpClient, url: String, plain: Boolean, timeoutMs: Long, first: () -> List<String>,
        onText: (String) -> Boolean, finish: () -> Pair<T, Boolean>, failed: T, bye: List<String> = emptyList(),
    ): T {
        val request = relayUrl(url, plain)?.let { runCatching { Request.Builder().url(it).build() }.getOrNull() } ?: return failed
        val lock = Any()
        var over = false
        val done = CountDownLatch(1)
        val ws = client.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                if (!first().all(webSocket::send)) done.countDown()
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                synchronized(lock) {
                    if (!over && onText(text)) {
                        over = true
                        done.countDown()
                    }
                }
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) = done.countDown()

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = done.countDown()
        })
        done.await(timeoutMs, TimeUnit.MILLISECONDS)
        val (result, clean) = synchronized(lock) {
            over = true
            finish()
        }
        if (clean) {
            bye.forEach(ws::send)
            ws.close(1000, null)
        } else {
            ws.cancel()
        }
        return result
    }

    private fun fetchOne(client: OkHttpClient, url: String, id: Identity, timeoutMs: Long, plain: Boolean): Pair<List<Event>, Boolean> {
        val sub = "sonavelt"
        val events = mutableListOf<Event>()
        var (bytes, eose) = 0L to false
        val got = exchange(client, url, plain, timeoutMs, { listOf(reqMsg(sub, id)) }, { text ->
            bytes += text.length
            when (val m = parseRelayMsg(text)) {
                is RelayMsg.Ev -> events += m.event
                RelayMsg.Eose -> eose = true
                else -> {}
            }
            eose || events.size >= MAX_EVENTS || bytes >= MAX_BYTES
        }, { (events.toList() to eose) to eose }, emptyList<Event>() to false, listOf(closeMsg(sub)))
        return got
    }

    /** Every relay in parallel; the events of all of them, and the relays that reached the end of their list. */
    fun fetch(relays: List<String>, id: Identity): Pair<List<Event>, List<String>> = fetchWithin(relays, id, RELAY_TIMEOUT_MS)

    internal fun fetchWithin(relays: List<String>, id: Identity, timeoutMs: Long, plain: Boolean = false): Pair<List<Event>, List<String>> = runCatching {
        val client = clientWithin(timeoutMs)
        val results = parallel(relays, emptyList<Event>() to false) { fetchOne(client, it, id, timeoutMs, plain) }
        results.flatMap { it.first } to relays.filterIndexed { i, _ -> results[i].second }
    }.getOrDefault(emptyList<Event>() to emptyList())

    private fun publishOne(client: OkHttpClient, url: String, events: List<Event>, timeoutMs: Long, plain: Boolean): Boolean {
        val pending = events.map { it.id }.toMutableSet()
        var all = true
        return exchange(client, url, plain, timeoutMs, { events.map(::eventMsg) }, { text ->
            val m = parseRelayMsg(text)
            if (m is RelayMsg.Ok && pending.remove(m.id)) all = all && m.accepted
            pending.isEmpty()
        }, { (pending.isEmpty() && all).let { it to it } }, false)
    }

    /** How many relays took every event. */
    fun publish(relays: List<String>, events: List<Event>): Int = publishWithin(relays, events, RELAY_TIMEOUT_MS)

    internal fun publishWithin(relays: List<String>, events: List<Event>, timeoutMs: Long, plain: Boolean = false): Int = runCatching {
        if (events.isEmpty()) return 0
        val client = clientWithin(timeoutMs)
        parallel(relays, false) { publishOne(client, it, events, timeoutMs, plain) }.count { it }
    }.getOrDefault(0)

    private fun <T> parallel(items: List<String>, failed: T, work: (String) -> T): List<T> {
        val out = MutableList(items.size) { failed }
        items.mapIndexed { i, item -> thread(isDaemon = true) { out[i] = runCatching { work(item) }.getOrDefault(failed) } }.forEach { it.join() }
        return out
    }
}
