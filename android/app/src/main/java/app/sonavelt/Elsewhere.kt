// Going on with what another of your devices was playing: its queue and its place in the song, in a document of their own
// beside the library's. The device heard last holds it. Port of elsewhere.rs.
package app.sonavelt

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

const val PLAYING = "playing"
/** How much of a queue goes along: a few songs back, and a good while ahead. */
private const val BEFORE = 20
private const val QUEUE = 120
/** After a day it is only history, which Home has already. */
private const val FRESH = 86_400L

/** Some devices are called "-". */
fun isName(name: String) = name.any { it.isLetterOrDigit() }

@Serializable
data class Playing(
    val v: Int = 0,
    /** The device, by a random name of its own, and what it's called */
    val device: String = "",
    val name: String = "",
    /** When it was last heard there, unix seconds */
    val at: Long = 0,
    /** Not paused when this was written */
    val going: Boolean = false,
    val position: Double = 0.0,
    val index: Int = 0,
    val queue: List<TrackEntry> = emptyList(),
) {
    fun json() = json.encodeToString(this)

    fun tracks(): List<Track> = queue.mapNotNull { track(it, it.id) }

    /** Where it is by now: a song still playing went on since. One that would be over was left there. */
    fun place(now: Long): Double {
        val on = position + if (going) (now - at).coerceAtLeast(0).toDouble() else 0.0
        val length = queue.getOrNull(index)?.duration ?: return position
        return if (on < length - 5) on else position
    }

    /** Whether to offer it here: from another device, and later than anything played on this one. */
    fun offered(device: String, heard: Long, now: Long) = this.device != device && at > heard && now - at < FRESH

    companion object {
        private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

        /** Null for a file: the other device doesn't have it. */
        fun of(queue: List<Track>, qpos: Int, position: Double): Playing? {
            if (queue.getOrNull(qpos)?.isLocal != false) return null
            val from = (qpos - BEFORE).coerceAtLeast(0)
            val shared = queue.drop(from).filter { !it.isLocal }.take(QUEUE).map { entryOf(it, it.key) }
            return Playing(1, position = position, index = queue.subList(from, qpos).count { !it.isLocal }, queue = shared)
        }

        fun read(text: String): Playing? = runCatching { json.decodeFromString<Playing>(text) }.getOrNull()
            ?.takeIf { it.v == 1 && it.index in it.queue.indices && it.position.isFinite() && it.tracks().size == it.queue.size }
    }
}

/** Home's first line while another device was heard after this one: its song, to go on with here. */
@Composable
fun ElsewhereRow(app: AppState) {
    val p = app.offered() ?: return
    val t = p.tracks()[p.index]
    Row(
        Modifier.padding(top = 16.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(white(10)).tap { app.takeOver(p) }.padding(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        ArtImage(t, 8, Modifier.size(48.dp))
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            T(t.title, 15, TEXT, SemiBold)
            T("Continue from ${if (isName(p.name)) p.name else "your other device"}" + if (t.isRadio) "" else " at ${fmtTime(p.place(unixNow()))}", 13, TEXT2)
        }
        Spacer(Modifier.width(8.dp))
        RoundPlay(TEXT, 40.dp) { app.takeOver(p) }
        IconBtn(Ic.X) { app.passOver(p) }
    }
}
