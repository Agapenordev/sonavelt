// The YouTube side's history: what you watched, day by day, with a search and a way to pause or clear it.
// Port of history.rs.
package app.sonavelt

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import java.time.Instant
import java.time.LocalDate
import java.time.ZoneId
import java.time.format.TextStyle
import java.time.temporal.ChronoUnit
import java.util.Locale

enum class Kind(val label: String, val has: (Clip) -> Boolean) {
    All("All", { true }),
    Videos("Videos", { !it.isShort }),
    Shorts("Shorts", { it.isShort }),
    Unfinished("Not finished", { !it.isShort && it.stopped >= 10 && it.stopped < it.length * 0.9 }),
}

/** A day of the history: its videos, and its Shorts on a line of their own. */
data class Day(val name: String, val videos: List<Clip>, val shorts: List<Clip>)

/** When each was watched. One that doesn't say was watched no earlier than the one after it; 0 when none after it does. */
private fun times(clips: List<Clip>): List<Long> {
    var last = 0L
    return clips.asReversed().map { c -> if (c.seen > 0) last = c.seen; last }.asReversed()
}

/** Newest first, those of one time as they were. */
fun byTime(clips: List<Clip>) = clips.zip(times(clips)).sortedByDescending { it.second }.map { it.first }

/** The day of a time, seen from `today`: "Today", "Monday", "Dec 3", or with its year when that's another. */
fun dayName(at: Long, today: LocalDate, zone: ZoneId): String {
    val day = Instant.ofEpochSecond(at).atZone(zone).toLocalDate()
    val ago = ChronoUnit.DAYS.between(day, today)
    return when {
        ago <= 0 -> "Today"
        ago == 1L -> "Yesterday"
        ago < 7 -> day.dayOfWeek.getDisplayName(TextStyle.FULL, Locale.US)
        else -> "${day.month.getDisplayName(TextStyle.SHORT, Locale.US)} ${day.dayOfMonth}" + if (day.year == today.year) "" else ", ${day.year}"
    }
}

fun days(clips: List<Clip>, kind: Kind, find: String, today: LocalDate, zone: ZoneId): List<Day> {
    val words = find.split(' ').filter { it.isNotEmpty() }
    val out = mutableListOf<Pair<String, MutableList<Clip>>>()
    for ((c, at) in clips.zip(times(clips))) {
        if (!kind.has(c) || !words.all { it.lowercase() in c.title.lowercase() || it.lowercase() in c.channel.lowercase() }) continue
        val name = if (at == 0L) "Earlier" else dayName(at, today, zone)
        if (out.lastOrNull()?.first != name) out += name to mutableListOf()
        out.last().second += c
    }
    return out.map { (name, all) -> all.partition { !it.isShort }.let { (videos, shorts) -> Day(name, videos, shorts) } }
}

@Composable
fun HistoryPage(app: AppState) {
    var kind by rememberSaveable { mutableStateOf(Kind.All) }
    var find by rememberSaveable { mutableStateOf("") }
    val all = app.lib.watched.toList()
    val today = LocalDate.now()
    val days = remember(all, kind, find, today) { days(all, kind, find, today, ZoneId.systemDefault()) }
    Page {
        item(key = "head") {
            BackRow(app, "History") {
                if (app.lib.settings.pauseHistory) T("Paused", 14, TEXT2)
                IconBtn(Ic.DOTS_THREE_VERTICAL, TEXT, 44.dp, 20) { app.listMenu = View.Watched }
            }
            if (all.isEmpty()) return@item EmptyState(app, Ghost.Covers(Ic.CLOCK_COUNTER_CLOCKWISE), "No videos watched yet", "What you watch is listed here", listOf(Go.Bring))
            Input(find, "Search history", { find = it }, Modifier.fillMaxWidth())
            LazyRow(Modifier.bleed(20.dp).padding(top = 12.dp), contentPadding = PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                items(Kind.entries) { k -> Chip(k.label, k == kind) { kind = k } }
            }
            if (days.isEmpty()) Empty("No videos found")
        }
        days.forEachIndexed { i, day ->
            // a day can come twice when a video in between doesn't say when it was watched
            item(key = "day$i") { T(day.name, 18, TEXT, SemiBold, modifier = Modifier.padding(top = 24.dp, bottom = 8.dp)) }
            items(day.videos, key = { it.id }) { ClipRow(app, it) }
            if (day.shorts.isNotEmpty()) item(key = "shorts$i") {
                T("Shorts", 15, TEXT2, SemiBold, modifier = Modifier.padding(top = 12.dp, bottom = 10.dp))
                LazyRow(Modifier.bleed(20.dp), contentPadding = PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    items(day.shorts, key = { it.id }) { ShortCard(app, it) }
                }
            }
        }
        item { Spacer(Modifier.height(16.dp)) }
    }
}

/** A Short: the middle of its still, which is all of it, over its title. */
@Composable
private fun ShortCard(app: AppState, c: Clip) = Column(Modifier.width(124.dp).tap(onLong = { app.clipMenu = c }) { app.tube.open(c) }) {
    ArtImage(still(c), 10, Modifier.fillMaxWidth().aspectRatio(9 / 16f), ArtCache.HI)
    Row(Modifier.padding(top = 8.dp)) {
        T(c.title, 13, TEXT, SemiBold, lines = 2, modifier = Modifier.weight(1f))
        MenuBtn(app, c)
    }
}

/** Clearing the history and pausing it. */
@Composable
fun HistorySheet(app: AppState) {
    var clearing by remember { mutableStateOf(false) }
    fun act(f: () -> Unit) { app.listMenu = null; f() }
    val paused = app.lib.settings.pauseHistory
    Sheet({ app.listMenu = null }) {
        T(if (clearing) "Clear history?" else "History", 18, TEXT, SemiBold, modifier = Modifier.padding(bottom = 8.dp))
        if (clearing) {
            T(if (app.sync == null) "This can't be undone" else "On all your devices. This can't be undone", 14, TEXT2)
            Row(Modifier.padding(vertical = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill("Cancel", white(26), TEXT, null, Modifier.weight(1f)) { act {} }
                Pill("Clear", TEXT, INK, null, Modifier.weight(1f)) { act { app.forgetClip(app.lib.watched, null) } }
            }
            return@Sheet
        }
        MenuItem(if (paused) Ic.PLAY else Ic.PAUSE, if (paused) "Resume history" else "Pause history") {
            act { app.updateSettings { it.copy(pauseHistory = !paused) }; app.toast(if (paused) "History is on again" else "History is paused") }
        }
        if (app.lib.watched.isNotEmpty()) MenuItem(Ic.TRASH, "Clear history") { clearing = true }
    }
}
