// What you play, told to ListenBrainz when you connect it: a public, open listening history, off until you paste its
// token. The token and what couldn't be sent yet are in a file of their own, never in the library. Port of listens.rs.
package app.sonavelt

import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException

private const val API = "https://api.listenbrainz.org/1"
/** Kept while there's no connection; the oldest go first. */
private const val WAITING = 2000
/** How many go in one request. */
private const val BATCH = 50

@Serializable
data class Listen(
    /** When the song began, unix seconds */
    val at: Long = 0,
    val title: String = "",
    val artist: String = "",
    val album: String? = null,
    val length: Double? = null,
) {
    fun payload(now: Boolean): JSONObject {
        val info = JSONObject().put("media_player", "Sonavelt").put("submission_client", "Sonavelt").put("submission_client_version", VERSION)
        length?.takeIf { it > 0 }?.let { info.put("duration_ms", (it * 1000).toLong()) }
        val song = JSONObject().put("artist_name", artist).put("track_name", title).put("additional_info", info)
        album?.let { song.put("release_name", it) }
        // a song playing now has no time of its own
        return JSONObject().put("track_metadata", song).apply { if (!now) put("listened_at", at) }
    }

    companion object {
        /** Null for a station, and for a song nobody is named for. */
        fun of(t: Track, at: Long): Listen? {
            if (t.isRadio) return null
            val (artist, title) = if (t.isYouTube) cleanTitle(t) else t.artist to t.title
            return if (artist.isBlank() || title.isBlank()) null else Listen(at, title, artist, t.album?.ifEmpty { null }, t.duration)
        }
    }
}

/** Heard enough to count, by ListenBrainz's own rule: half of it, or four minutes. */
fun counts(heard: Double, length: Double?) = heard >= (length?.takeIf { it > 0 }?.let { minOf(it / 2, 240.0) } ?: 240.0)

@Serializable
private data class Account(val token: String = "", val user: String = "", val waiting: List<Listen> = emptyList())

class Listens(private val app: AppState) {
    private val file = File(app.ctx.filesDir, "listenbrainz.json")
    private var account by mutableStateOf(runCatching { json.decodeFromString<Account>(file.readText()) }.getOrNull()?.takeIf { it.token.isNotEmpty() })
    val user get() = account?.user
    var note by mutableStateOf<String?>(null)
    private var began = 0L
    private var told = false
    private var counted = false
    private var retry = 0L
    private val disk = Dispatchers.IO.limitedParallelism(1)

    private fun save() {
        val text = account?.let { json.encodeToString(it) }
        app.main.launch(disk) { runCatching { if (text != null) writeAtomic(file, text) else file.delete() } }
    }

    /** A song started. */
    fun begin() { began = unixNow(); told = false; counted = false }

    /** Once a second: told as playing once it's under way, and as listened to once it counts. `heard` stands still in a private session. */
    fun tick(t: Track?, heard: Double) {
        val a = account ?: return
        if (t != null && !told && heard >= 3) {
            told = true
            Listen.of(t, began)?.let { app.main.launch(Dispatchers.IO) { post(a.token, "playing_now", listOf(it.payload(true))) } }
        }
        if (t != null && !counted && counts(heard, t.duration)) {
            counted = true
            Listen.of(t, began)?.let { account = a.copy(waiting = (a.waiting + it).takeLast(WAITING)); retry = 0; save() }
        }
        send()
    }

    /** Sends what's waiting, a few minutes apart while it doesn't get through. */
    private fun send() {
        val a = account?.takeIf { it.waiting.isNotEmpty() } ?: return
        if ("listens" in app.busy || SystemClock.elapsedRealtime() < retry) return
        retry = SystemClock.elapsedRealtime() + 300_000
        val batch = a.waiting.take(BATCH)
        app.task("listens") {
            val done = app.io { send(a.token, batch) }.getOrDefault(0)
            // the account may have been changed meanwhile
            val now = account?.takeIf { it.token == a.token } ?: return@task
            if (done < 0) note = "ListenBrainz doesn't accept the token anymore"
            if (done > 0) { account = now.copy(waiting = now.waiting.drop(done)); retry = 0; note = null; save() }
        }
    }

    fun connect(token: String) {
        if ("listens-token" in app.busy) return
        note = null
        app.task("listens-token") { app.io { check(token) }.onSuccess { account = Account(token, it); save() }.onFailure { note = why(it) } }
    }

    fun disconnect() { account = null; note = null; save() }

    companion object {
        private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

        /** The status, 0 without an answer. */
        private fun post(token: String, kind: String, payload: List<JSONObject>): Int = runCatching {
            val c = open("$API/submit-listens", 15_000, mapOf("Authorization" to "Token $token", "Content-Type" to "application/json"))
            try {
                c.doOutput = true
                c.outputStream.use { it.write(JSONObject().put("listen_type", kind).put("payload", JSONArray(payload)).toString().toByteArray()) }
                c.responseCode
            } finally { c.disconnect() }
        }.getOrDefault(0)

        /** So many of the oldest are there; -1 when the token isn't accepted anymore. */
        private fun send(token: String, batch: List<Listen>): Int = when (post(token, if (batch.size == 1) "single" else "import", batch.map { it.payload(false) })) {
            200 -> batch.size
            401 -> -1
            // one it won't take would hold up the ones after it: sent one by one, that one is left out
            400 -> if (batch.size == 1) 1 else send(token, batch.take(1))
            else -> 0
        }

        /** Whose token this is. */
        private fun check(token: String): String {
            val c = runCatching { open("$API/validate-token", 15_000, mapOf("Authorization" to "Token $token")) }.getOrElse { throw IOException("Couldn't reach ListenBrainz") }
            val body = try {
                val code = runCatching { c.responseCode }.getOrElse { throw IOException("Couldn't reach ListenBrainz") }
                if (code == 200) JSONObject(c.inputStream.use { it.readBytes() }.decodeToString()) else if (code == 400 || code == 401) JSONObject() else throw IOException("Couldn't reach ListenBrainz")
            } finally { c.disconnect() }
            if (!body.optBoolean("valid")) throw IOException("ListenBrainz doesn't know that token")
            return body.getString("user_name")
        }
    }
}

@Composable
fun ListensRow(app: AppState) {
    val l = app.listens
    val ctx = LocalContext.current
    var typing by remember { mutableStateOf<String?>(null) }
    val user = l.user
    val typed = typing
    val desc = l.note ?: user?.let { "Connected as $it" } ?: "Tells it what you play. Your page there is public"
    if (user != null) SettingRow("ListenBrainz", desc) { Pill("Disconnect", white(26), TEXT) { typing = null; l.disconnect() } }
    else if (typed == null) SettingRow("ListenBrainz", desc) { Pill("Connect", white(26), TEXT) { typing = "" } }
    else SettingRow("ListenBrainz", desc, below = true) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Input(typed, "Your user token", { typing = it; l.note = null }, Modifier.fillMaxWidth(), 15, null, ImeAction.Go, secret = true, action = {
                if (typed.isBlank()) FieldAction("Paste", white(30), TEXT) {
                    val clip = ctx.getSystemService(ClipboardManager::class.java).primaryClip
                    val text = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(ctx)?.toString().orEmpty().trim()
                    if (text.isEmpty()) l.note = "Nothing copied yet" else { typing = text; l.connect(text) }
                } else FieldAction("Connect", app.accent, INK) { l.connect(typed.trim()) }
            }) { if (typed.isNotBlank()) l.connect(typed.trim()) }
            Pill("Open ListenBrainz for the token", white(26), TEXT) {
                runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://listenbrainz.org/settings/"))) }
            }
        }
    }
}
