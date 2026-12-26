// Your own music server (Navidrome, or another that speaks the Subsonic API): its songs join the ones on this phone. The
// address and a sign-in derived from the password are in a file of their own; the password itself is never kept. Port of
// subsonic.rs.
package app.sonavelt

import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.security.MessageDigest

private const val PAGE = 500
private const val MOST = 50_000

@Serializable
data class Server(
    val url: String = "",
    val user: String = "",
    /** The API's sign-in: a hash of the password with this salt. */
    val token: String = "",
    val salt: String = "",
) {
    fun address(what: String, vararg with: Pair<String, String>) =
        query("$url/rest/$what", "u" to user, "t" to token, "s" to salt, "v" to "1.16.1", "c" to "Sonavelt", "f" to "json", *with)

    fun ask(what: String, vararg with: Pair<String, String>): JSONObject {
        // an error's own text may have the address with the sign-in in it
        val c = runCatching { open(address(what, *with), 20_000, mapOf("User-Agent" to UA)) }.getOrElse { throw IOException(UNREACHED) }
        val body = try {
            val code = runCatching { c.responseCode }.getOrElse {
                throw IOException(if (url.startsWith("https://")) "$UNREACHED. If it has no https, start its address with http://" else UNREACHED)
            }
            if (code >= 400) throw IOException("The server answered with error $code")
            runCatching { c.inputStream.use { it.readBytes() }.decodeToString() }.getOrElse { throw IOException(UNREACHED) }
        } finally { c.disconnect() }
        return answer(body)
    }

    fun songs(): List<Track> {
        val all = LinkedHashMap<String, Track>()
        var from = 0
        while (from < MOST) {
            val page = ask("search3", "query" to "", "artistCount" to "0", "albumCount" to "0", "songCount" to "$PAGE", "songOffset" to "$from")
            val list = page.optJSONObject("searchResult3")?.optJSONArray("song")
            val n = list?.length() ?: 0
            for (i in 0 until n) list?.optJSONObject(i)?.let(::song)?.let { all.putIfAbsent(it.key, it) }
            from += n
            if (n < PAGE) break
        }
        return all.values.toList()
    }

    companion object {
        private const val UNREACHED = "Couldn't reach the server"
        private const val NONE = "There's no Subsonic server at that address"

        fun of(typed: String, user: String, password: String, salt: String = newPlaylistId()) =
            Server(tidy(typed), user.trim(), MessageDigest.getInstance("MD5").digest((password + salt).toByteArray()).joinToString("") { "%02x".format(it) }, salt)

        /** The address as people type it. Without a scheme it is https: a sign-in shouldn't travel in the open unasked. */
        fun tidy(typed: String): String {
            val t = typed.trim().trimEnd('/').removeSuffix("/rest").trimEnd('/')
            return if (t.startsWith("http://") || t.startsWith("https://")) t else "https://$t"
        }

        fun answer(body: String): JSONObject {
            val r = runCatching { JSONObject(body).getJSONObject("subsonic-response") }.getOrElse { throw IOException(NONE) }
            if (r.optString("status") == "ok") return r
            val e = r.optJSONObject("error")
            throw IOException(if (e?.optInt("code") == 40) "Wrong username or password" else e?.optString("message")?.ifBlank { null } ?: "The server refused")
        }

        fun song(o: JSONObject): Track? {
            fun text(k: String) = if (o.isNull(k)) "" else o.optString(k).trim()
            if (text("id").isEmpty() || text("title").isEmpty() || o.optBoolean("isVideo")) return null
            return Track(
                text("title"), text("artist").ifEmpty { "Unknown artist" }, "s:${text("id")}", o.optDouble("duration").takeIf { it > 0 },
                text("coverArt").ifEmpty { null }, text("album").ifEmpty { null },
            )
        }
    }
}

/** What the server had last time, and how it said it stood then. */
@Serializable
private data class ServerSongs(val of: String = "", val stamp: String = "", val songs: List<Track> = emptyList())

/** The server you're connected to, for the player and the picture loaders on threads of their own. */
object Subsonic {
    @Volatile var server: Server? = null

    /** Names a song or cover without the sign-in: other apps can read a playing song's addresses. */
    fun uri(kind: String, id: String): Uri = Uri.Builder().scheme("server").authority(kind).appendPath(id).build()

    fun stream(id: String): String = server?.address("stream", "id" to id, "format" to "raw") ?: throw IOException("Your music server isn't connected")
    fun cover(id: String, size: Int): String? = server?.address("getCoverArt", "id" to id, "size" to "$size")
}

class MusicServer(private val app: AppState) {
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
    private val file = File(app.ctx.filesDir, "subsonic.json")
    private val keptFile = File(app.ctx.cacheDir, "server-songs.json")
    var now by mutableStateOf(runCatching { json.decodeFromString<Server>(file.readText()) }.getOrNull()?.takeIf { it.url.isNotEmpty() })
        private set
    var note by mutableStateOf<String?>(null)

    init { Subsonic.server = now }

    private fun whose(s: Server) = "${s.user} ${s.url}"
    private fun kept() = runCatching { json.decodeFromString<ServerSongs>(keptFile.readText()) }.getOrDefault(ServerSongs())

    /** Its songs as they were last time. */
    fun songs(): List<Track> = Subsonic.server?.let { s -> kept().takeIf { it.of == whose(s) }?.songs }.orEmpty()

    /** Reads its songs again, when it says there's something new. True when they changed. */
    private fun read(s: Server): Boolean {
        // not every server tells when it last looked: without that its songs are read each time
        val stamp = runCatching { s.ask("getScanStatus").optJSONObject("scanStatus") }.getOrNull()?.takeIf { it.has("lastScan") }?.let { "${it.opt("count")} ${it.opt("lastScan")}" }.orEmpty()
        val old = kept()
        val same = old.of == whose(s)
        if (same && stamp.isNotEmpty() && old.stamp == stamp) return false
        val songs = s.songs()
        // disconnected or changed meanwhile
        if (Subsonic.server != s) return false
        runCatching { writeAtomic(keptFile, json.encodeToString(ServerSongs(whose(s), stamp, songs))) }
        return !same || songs != old.songs
    }

    fun refresh() {
        val s = now ?: return
        if (!app.lib.settings.music || "server" in app.busy) return
        app.task("server") { app.io { read(s) }.onSuccess { note = null; if (it) app.readFiles() }.onFailure { note = it.message } }
    }

    fun connect(url: String, user: String, password: String) {
        if ("server-join" in app.busy) return
        note = null
        app.task("server-join") {
            app.io { Server.of(url, user, password).also { it.ask("ping"); writeAtomic(file, json.encodeToString(it)) } }
                .onSuccess { now = it; Subsonic.server = it; refresh() }.onFailure { note = it.message }
        }
    }

    fun disconnect() {
        // a sign-in left behind would connect it again at the next start
        if (file.exists() && !file.delete()) { note = "Couldn't disconnect"; return }
        now = null; Subsonic.server = null; note = null
        keptFile.delete()
        app.scan()
    }

    /** Counts a play on the server, as its own apps do. */
    fun played(t: Track) {
        val s = now?.takeIf { t.isServer } ?: return
        app.main.launch(Dispatchers.IO) { runCatching { s.ask("scrobble", "id" to t.ref) } }
    }
}

@Composable
fun ServerRow(app: AppState) {
    val m = app.server
    var open by remember { mutableStateOf(false) }
    var url by remember { mutableStateOf("") }
    var user by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    val now = m.now
    val desc = m.note ?: when {
        now != null && "server" in app.busy -> "Reading its songs"
        now != null -> "${now.user} on ${now.url.substringAfter("://")}"
        else -> "Navidrome, or another that works with Subsonic apps"
    }
    if (now != null) SettingRow("Music server", desc) { Pill("Disconnect", white(26), TEXT) { open = false; password = ""; m.disconnect() } }
    else if (!open) SettingRow("Music server", desc) { Pill("Connect", white(26), TEXT) { open = true } }
    else SettingRow("Music server", desc, below = true) {
        val go = { if (url.isNotBlank() && user.isNotBlank()) m.connect(url, user, password) }
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Input(url, "music.example.com", { url = it }, Modifier.fillMaxWidth(), 15, null, ImeAction.Next)
            Input(user, "Username", { user = it }, Modifier.fillMaxWidth(), 15, null, ImeAction.Next)
            Input(password, "Password", { password = it }, Modifier.fillMaxWidth(), 15, null, ImeAction.Go, secret = true, hidden = true, action = { FieldAction("Connect", app.accent, INK) { go() } }) { go() }
        }
    }
}
