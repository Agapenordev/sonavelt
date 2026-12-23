// Subtitles of a video: reading YouTube's file of them, and which belong to a moment. Port of subtitles.rs.
package app.sonavelt

data class Cue(val from: Double, val to: Double, val text: String)

/** One language a video has subtitles in. `name`: "English", "English (auto-generated)". */
data class Caption(val lang: String, val name: String = "", val auto: Boolean = false, val url: String = "") {
    /** What's remembered of it: the language, and whether it's the one YouTube heard. */
    val key get() = if (auto) "$lang:auto" else lang
}

/** The one to show for what you chose on another video: the same kind if there is one, in the nearest dialect. */
fun pickCaption(all: List<Caption>, key: String): Caption? {
    val lang = key.removeSuffix(":auto")
    val auto = lang != key
    return all.filter { key.isNotEmpty() && it.lang.substringBefore('-') == lang.substringBefore('-') }.minWithOrNull(compareBy({ it.auto != auto }, { it.lang != lang }))
}

fun loadSubtitles(c: Caption): List<Cue> = parseSubtitles(fetchBytes(c.url)?.decodeToString() ?: throw java.io.IOException("Couldn't load the subtitles"))

fun parseSubtitles(xml: String): List<Cue> = xml.split("<text ").drop(1).mapNotNull { part ->
    val tag = part.substringBefore('>')
    fun attr(name: String) = tag.substringAfter("$name=\"", "").substringBefore('"').toDoubleOrNull()
    val from = attr("start") ?: return@mapNotNull null
    // escaped twice: once as text, once as XML
    val text = entities(entities(part.substringAfter('>', "").substringBefore("</text>"))).lines().map { it.trim() }.filter { it.isNotEmpty() }.joinToString("\n")
    if (text.isEmpty()) null else Cue(from, from + (attr("dur") ?: 3.0), text)
}

/** What to show at `at`: the last one said, under the one before while that still lasts. Those YouTube heard overlap. */
fun cuesAt(cues: List<Cue>, at: Double): List<Cue> {
    val end = cues.binarySearch { if (it.from <= at) -1 else 1 }.let { -it - 1 }
    if (end == 0 || cues[end - 1].to <= at) return emptyList()
    return cues.subList(if (end > 1 && cues[end - 2].to > at) end - 2 else end - 1, end)
}
