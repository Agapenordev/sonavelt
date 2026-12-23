// The YouTube side's playlists: their pages, putting videos in them, playing them through, and bringing yours along
// from YouTube or another app. Port of lists.rs.
package app.sonavelt

import android.content.Intent
import android.net.Uri
import android.provider.OpenableColumns
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import kotlin.math.abs
import kotlinx.coroutines.delay

/** The videos that play one after another, from the page they're listed on. */
data class Line(val name: String, val view: View, val clips: List<Clip>) {
    /** The one `by` places from this one. */
    fun near(id: String, by: Int): Clip? = clips.indexOfFirst { it.id == id }.takeIf { it >= 0 }?.let { clips.getOrNull(it + by) }
}

/** "3 hr 20 min". */
fun long(secs: Double): String {
    val min = Math.round(secs / 60)
    return listOfNotNull("${min / 60} hr".takeIf { min >= 60 }, "${maxOf(min % 60, if (min < 60) 1 else 0)} min".takeIf { min < 60 || min % 60 > 0 }).joinToString(" ")
}

private fun grouped(n: Int) = "%,d".format(java.util.Locale.US, n)
private fun videos(n: Int) = if (n == 1) "1 video" else "${grouped(n)} videos"

// ---------- pages ----------

/** Every playlist you made or brought along. */
@Composable
fun VideoListsPage(app: AppState) = Page { width ->
    val lists = app.lib.videoLists.toList()
    item {
        BackRow(app, "Playlists") {
            IconBtn(Ic.PLUS, TEXT, 44.dp, 20) { app.namingList = "" }
        }
        if (lists.isEmpty()) EmptyState(app, Ghost.Covers(Ic.QUEUE), "Your playlists", "Put videos together to watch one after another, or bring your playlists from YouTube", listOf(Go.NewList, Go.Bring))
    }
    val (cols, w) = cardColumns(width, 160.dp, 14.dp)
    items(lists.chunked(cols), key = { it[0].id }) { row ->
        Row(Modifier.padding(bottom = 20.dp), horizontalArrangement = Arrangement.spacedBy(14.dp)) { row.forEach { VideoListCard(app, it, Modifier.width(w)) } }
    }
}

/** A playlist: its first video with the edges of the ones behind it, and how many there are. */
@Composable
fun VideoListCard(app: AppState, l: VideoList, modifier: Modifier) = Column(modifier.tap(onLong = { app.listMenu = View.VideoList(l.id) }) { app.go(View.VideoList(l.id)) }) {
    Stack(l.clips) {
        Row(Modifier.align(Alignment.BottomEnd).padding(6.dp).clip(RoundedCornerShape(5.dp)).background(black(200)).padding(horizontal = 6.dp, vertical = 3.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Icon(Ic.QUEUE, 12, TEXT)
            T(grouped(l.clips.size), 12, TEXT, SemiBold)
        }
    }
    T(l.name, 14, TEXT, SemiBold, lines = 2, modifier = Modifier.padding(top = 8.dp))
}

@Composable
private fun Stack(clips: List<Clip>, over: @Composable androidx.compose.foundation.layout.BoxScope.() -> Unit = {}) = Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
    for ((width, a) in listOf(0.86f to 26, 0.93f to 48)) Box(Modifier.fillMaxWidth(width).height(4.dp).clip(RoundedCornerShape(topStart = 6.dp, topEnd = 6.dp)).background(white(a)))
    Box(Modifier.fillMaxWidth().aspectRatio(16 / 9f).clip(RoundedCornerShape(10.dp)).background(MENU), contentAlignment = Alignment.Center) {
        val first = clips.firstOrNull()
        if (first != null) ArtImage(still(first), 10, Modifier.fillMaxSize(), ArtCache.HI) else Icon(Ic.QUEUE, 28, MUTED)
        over()
    }
}

/** What's playing through: its name and place, and the rest of it a tap away. */
@Composable
fun LineRow(app: AppState, line: Line) {
    val tube = app.tube
    val now = line.clips.indexOfFirst { it.id == tube.clip?.id }
    Row(Modifier.fillMaxWidth().padding(bottom = 16.dp).clip(RoundedCornerShape(12.dp)).background(white(14)).tap { app.lineOpen = true }.padding(start = 14.dp, top = 10.dp, bottom = 10.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Icon(Ic.QUEUE, 19, TEXT)
        Column(Modifier.weight(1f).padding(horizontal = 12.dp)) {
            val next = line.clips.getOrNull(now + 1)
            T(if (next == null) "Last one in the playlist" else "Next: ${next.title.ifEmpty { "Video" }}", 14, TEXT, SemiBold)
            T(dotted(line.name, "${now + 1} of ${line.clips.size}"), 13, TEXT2)
        }
        IconBtn(Ic.X, size = 40.dp, iconSize = 15) { tube.line = null }
    }
}

/** The playlist that's playing, to go on somewhere else in it. */
@Composable
fun LineSheet(app: AppState) {
    val tube = app.tube
    val line = tube.line ?: return
    val now = line.clips.indexOfFirst { it.id == tube.clip?.id }
    Sheet({ app.lineOpen = false }) {
        T(line.name, 20, TEXT, SemiBold)
        T("${now + 1} of ${line.clips.size}", 13, TEXT2, modifier = Modifier.padding(bottom = 8.dp))
        LazyColumn(Modifier.heightIn(max = 460.dp), rememberLazyListState(maxOf(now - 1, 0))) {
            itemsIndexed(line.clips, key = { _, c -> c.id }) { i, c ->
                Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(white(if (i == now) 20 else 0)).tap { app.lineOpen = false; tube.goOn(c) }.padding(6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Still(app, c, 6, Modifier.width(104.dp))
                    Column(Modifier.weight(1f).padding(start = 12.dp)) {
                        T(c.title.ifEmpty { "Video" }, 14, TEXT, SemiBold, lines = 2)
                        T(c.channel, 13, TEXT2)
                    }
                }
            }
        }
    }
}

/** The videos of a playlist, kept or opened by its link: what was watched, saved, liked, or put together. */
@Composable
fun KeptPage(app: AppState, view: View) {
    val lib = app.lib
    val tube = app.tube
    val linked = (view as? View.LinkedList)?.let { tube.linked[it.id] }
    val (name, clips) = app.kept(view) ?: ("" to emptyList())
    val own = view is View.VideoList
    val state = rememberLazyListState()
    val drag = remember { Dragged(state) }
    LaunchedEffect(drag.id != null) { if (drag.id != null) while (true) { drag.scroll(); delay(16) } }
    Page(state) {
        item(key = "head") {
            BackRow(app, if (view == View.Watched) name else "") {
                if (view == View.Watched && clips.isNotEmpty()) T("Clear", 14, TEXT2, modifier = Modifier.tap { app.forgetClip(lib.watched, null) }.padding(8.dp))
                if (own) IconBtn(Ic.DOTS_THREE_VERTICAL, TEXT, 44.dp, 20) { app.listMenu = view }
            }
            when {
                linked?.isFailure == true -> {
                    Empty(linked.exceptionOrNull()?.message ?: "Couldn't reach YouTube")
                    Pill("Try again", white(26), TEXT) { tube.openLinked((view as View.LinkedList).id) }
                }
                view is View.LinkedList && linked == null -> Loading(5)
                clips.isEmpty() -> when (view) {
                    View.Later -> EmptyState(app, Ghost.Covers(Ic.CLOCK), "Nothing saved yet", "Save a video from its menu, to watch it when you have time", listOf(Go.Bring))
                    View.Liked -> EmptyState(app, Ghost.Covers(Ic.THUMBS_UP), "No liked videos yet", "Like a video under its picture and it's kept here", listOf(Go.Bring))
                    View.Watched -> EmptyState(app, Ghost.Covers(Ic.CLOCK_COUNTER_CLOCKWISE), "No videos watched yet", "What you watch is listed here, with where you stopped", listOf(Go.Bring))
                    else -> { T(name, 24, TEXT, SemiBold, lines = 2); Empty("No videos in it yet. Choose Save to playlist in a video's menu") }
                }
                view != View.Watched -> ListHead(app, view, name, clips)
            }
        }
        itemsIndexed(clips, key = { _, c -> c.id }) { i, c ->
            // the ones it's dragged past make room for it
            val shift = when {
                drag.id == null -> 0f
                drag.id == c.id -> drag.by
                else -> {
                    val (from, to) = clips.indexOfFirst { it.id == drag.id } to clips.indexOfFirst { it.id == drag.over }
                    if (to < 0) 0f else if (i in from..to) -drag.height.toFloat() else if (i in to..from) drag.height.toFloat() else 0f
                }
            }
            Row(Modifier.zIndex(if (drag.id == c.id) 1f else 0f).graphicsLayer { translationY = shift }.then(if (drag.id == c.id) Modifier.background(MENU, RoundedCornerShape(10.dp)) else Modifier), verticalAlignment = Alignment.CenterVertically) {
                if (own) {
                    val put = rememberUpdatedState { over: String -> app.moveClip(view.id, c.id, over) }
                    Box(
                        Modifier.offset(x = (-8).dp).size(32.dp, 60.dp).semantics { contentDescription = "Drag to reorder" }.pointerInput(c.id) {
                            detectDragGestures(
                                onDragStart = { drag.id = c.id; drag.by = 0f },
                                onDragEnd = { drag.over?.let(put.value); drag.id = null },
                                onDragCancel = { drag.id = null },
                            ) { change, o -> change.consume(); drag.by += o.y }
                        },
                        contentAlignment = Alignment.Center,
                    ) { Icon(Ic.DOTS_SIX_VERTICAL, 18, MUTED) }
                }
                // from its page a playlist plays on with the next one; the history doesn't
                val open = { if (view == View.Watched) tube.open(c) else tube.playThrough(view, c) }
                val list = when (view) { View.Watched -> lib.watched; View.Later -> lib.watchLater; View.Liked -> lib.liked; else -> null }
                ClipRow(app, c, if (own) 120.dp else 150.dp, list?.let { { app.forgetClip(it, c.id) } }, open)
            }
        }
    }
}

/** The row being dragged on a page, and how far it is from its place. */
private class Dragged(private val list: LazyListState) {
    var id by mutableStateOf<String?>(null)
    var by by mutableFloatStateOf(0f)

    private fun rows() = list.layoutInfo.visibleItemsInfo.filter { it.key != "head" }

    /** The one it lies over. */
    val over by derivedStateOf {
        rows().firstOrNull { it.key == id }?.let { me -> rows().minByOrNull { abs(it.offset + it.size / 2 - me.offset - me.size / 2 - by) } }?.key as? String
    }
    val height get() = rows().firstOrNull { it.key == id }?.size ?: 0

    /** Held near an edge, the page goes on that way under it. */
    suspend fun scroll() {
        val me = rows().firstOrNull { it.key == id } ?: return
        val (top, bottom) = me.offset + by to me.offset + me.size + by
        val info = list.layoutInfo
        val speed = when { top < info.viewportStartOffset + 60 -> -14f; bottom > info.viewportEndOffset - 60 -> 14f; else -> return }
        by += list.scrollBy(speed)
    }
}

@Composable
private fun ListHead(app: AppState, view: View, name: String, clips: List<Clip>) = Column(Modifier.padding(bottom = 16.dp)) {
    val waiting = clips.count { it.title.isEmpty() && it.id !in app.tube.namesAsked }
    val total = clips.sumOf { it.length }
    Stack(clips)
    T(name, 24, TEXT, SemiBold, lines = 2, modifier = Modifier.padding(top = 16.dp))
    T(dotted(videos(clips.size), if (total > 0) long(total) else "", if (waiting > 0) "Getting ${grouped(waiting)} more names" else ""), 13, TEXT2, lines = 2, modifier = Modifier.padding(top = 2.dp))
    Row(Modifier.padding(top = 14.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Pill("Play all", TEXT, INK, Ic.PLAY, Modifier.weight(1f)) { app.tube.playThrough(view, null) }
        Pill("Shuffle", white(26), TEXT, Ic.SHUFFLE, Modifier.weight(1f)) { app.tube.playThrough(view, null, mix = true) }
    }
    if (view is View.LinkedList) Pill("Save playlist", white(26), TEXT, Ic.PLUS, Modifier.padding(top = 8.dp).fillMaxWidth()) { app.keepLinked(name, clips) }
}

// ---------- sheets ----------

/** The options of a playlist of videos. */
@Composable
fun VideoListSheet(app: AppState, view: View.VideoList) {
    val l = app.lib.videoLists.firstOrNull { it.id == view.id } ?: return
    var deleting by remember { mutableStateOf(false) }
    fun act(f: () -> Unit) { app.listMenu = null; f() }
    Sheet({ app.listMenu = null }) {
        T(l.name, 18, TEXT, SemiBold)
        T(videos(l.clips.size), 13, TEXT2, modifier = Modifier.padding(bottom = 8.dp))
        if (deleting) {
            T(if (app.sync == null) "Delete this playlist?" else "Delete this playlist on all your devices?", 15, TEXT, lines = 2, modifier = Modifier.padding(vertical = 8.dp))
            Row(Modifier.padding(vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Pill("Delete", white(26), TEXT) { act { app.deleteVideoList(l) } }
                Pill("Keep it", TEXT, INK) { act {} }
            }
            return@Sheet
        }
        if (l.clips.isNotEmpty()) {
            MenuItem(Ic.PLAY, "Play all") { act { app.tube.playThrough(view, null) } }
            MenuItem(Ic.SHUFFLE, "Shuffle") { act { app.tube.playThrough(view, null, mix = true) } }
        }
        MenuItem(Ic.PENCIL_SIMPLE, "Rename") { act { app.namingList = l.id } }
        MenuItem(Ic.TRASH, "Delete") { deleting = true }
    }
}

/** A name for a playlist: a new one, or the one with this id. */
@Composable
fun NameListSheet(app: AppState, id: String) {
    val now = app.lib.videoLists.firstOrNull { it.id == id }?.name.orEmpty()
    var name by remember { mutableStateOf(now) }
    fun done() { if (name.isNotBlank() && app.nameVideoList(id, name.trim())) app.namingList = null }
    Sheet({ app.namingList = null }) {
        val field = remember { FocusRequester() }
        LaunchedEffect(Unit) { field.requestFocus() }
        T(if (id.isEmpty()) "New playlist" else "Rename playlist", 22, TEXT, SemiBold)
        Row(Modifier.padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Input(name, "Name it", { name = it }, Modifier.weight(1f).focusRequester(field), 16, null, ImeAction.Done) { done() }
            Pill(if (id.isEmpty()) "Create" else "Rename", if (name.isBlank()) white(26) else TEXT, if (name.isBlank()) TEXT2 else INK) { done() }
        }
    }
}

/** Which playlists a video is in, Watch later first. */
@Composable
fun SaveSheet(app: AppState, c: Clip) {
    var name by remember { mutableStateOf("") }
    fun create() { if (name.isNotBlank()) { app.putInNew(name.trim(), c); name = "" } }
    Sheet({ app.savingClip = null }) {
        T("Save to", 22, TEXT, SemiBold)
        T(c.title, 13, TEXT2, modifier = Modifier.padding(bottom = 8.dp))
        LazyColumn(Modifier.heightIn(max = 340.dp)) {
            item { TickRow(app.lib.watchLater.any { it.id == c.id }, Ic.CLOCK, "Watch later", "") { app.later(c, quiet = true) } }
            items(app.lib.videoLists.toList(), key = { it.id }) { l -> TickRow(l.clips.any { it.id == c.id }, Ic.QUEUE, l.name, grouped(l.clips.size)) { app.putIn(l.id, c) } }
        }
        Row(Modifier.padding(vertical = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Input(name, "New playlist", { name = it }, Modifier.weight(1f), 15, Ic.PLUS, ImeAction.Done) { create() }
            Pill(if (name.isBlank()) "Done" else "Create", if (name.isBlank()) white(26) else TEXT, if (name.isBlank()) TEXT else INK) { if (name.isBlank()) app.savingClip = null else create() }
        }
    }
}

/** A row that can be ticked. */
@Composable
private fun TickRow(on: Boolean, glyph: String, label: String, note: String, flip: () -> Unit) = Row(Modifier.fillMaxWidth().height(48.dp).tap(onClick = flip).semantics { contentDescription = if (on) "$label, on" else "$label, off" }, verticalAlignment = Alignment.CenterVertically) {
    val box = RoundedCornerShape(6.dp)
    Box(Modifier.padding(start = 4.dp).size(20.dp).clip(box).background(if (on) TEXT else white(0)).border(1.5.dp, if (on) TEXT else white(90), box), contentAlignment = Alignment.Center) { if (on) Icon(Ic.CHECK, 14, INK) }
    Icon(glyph, 18, TEXT2, Modifier.padding(start = 16.dp))
    T(label, 16, TEXT, modifier = Modifier.weight(1f).padding(horizontal = 12.dp))
    T(note, 13, MUTED)
}

/** Bringing what you have on YouTube: from a file, or a playlist by its link. */
@Composable
fun BringSheet(app: AppState) {
    val ctx = LocalContext.current
    var link by remember { mutableStateOf("") }
    // the sheet stays up while the file picker is open, or its answer would have nowhere to go
    val file = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) app.readKept(uri, ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c -> if (c.moveToFirst()) c.getString(0) else null }.orEmpty())
    }
    val found = app.brought
    Sheet({ app.closeBring() }) {
        if (found != null) return@Sheet Found(app, found)
        T("Import from YouTube", 22, TEXT, SemiBold)
        T("${app.bringOnly ?: "Everything"}, from a file", 15, TEXT, SemiBold, modifier = Modifier.padding(top = 14.dp))
        T("Google makes a file with your subscriptions, playlists, Watch later, likes and history. Choose the zip as it is, no need to unpack it", 13, TEXT2, lines = 4, modifier = Modifier.padding(top = 2.dp))
        val reading = "bring-file" in app.busy
        Pill(if (reading) "Reading…" else "Choose file", if (reading) white(26) else TEXT, if (reading) TEXT2 else INK, Ic.FILE_TEXT, Modifier.padding(top = 12.dp).fillMaxWidth()) { if (!reading) file.launch(arrayOf("*/*")) }
        Pill("Get it from Google", white(26), TEXT, Ic.LINK, Modifier.padding(top = 8.dp).fillMaxWidth()) {
            runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://takeout.google.com/settings/takeout/custom/youtube"))) }
        }
        app.bringProblem?.let { T(it, 13, HEART_RED, lines = 2, modifier = Modifier.padding(top = 8.dp)) }
        T("Files from FreeTube, NewPipe, LibreTube and Invidious work too", 13, MUTED, lines = 2, modifier = Modifier.padding(top = 10.dp))
        if (app.bringOnly != null && app.bringOnly != "Playlists") return@Sheet Spacer(Modifier.height(12.dp))
        Box(Modifier.fillMaxWidth().padding(vertical = 16.dp).height(1.dp).background(HAIR))
        T("One playlist, by its link", 15, TEXT, SemiBold)
        T("It has to be public or unlisted", 13, TEXT2, modifier = Modifier.padding(top = 2.dp))
        val id = playlistId(link)
        fun open() { if (id != null) { app.closeBring(); app.go(View.LinkedList(id)) } }
        Row(Modifier.padding(top = 10.dp, bottom = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Input(link, "youtube.com/playlist?list=…", { link = it }, Modifier.weight(1f), 15, Ic.LINK, ImeAction.Go) { open() }
            Pill("Open", if (id == null) white(26) else TEXT, if (id == null) TEXT2 else INK) { open() }
        }
    }
}

/** What you can bring, and how much of each there is. */
fun parts(channels: Int, lists: Int, later: Int, liked: Int, watched: Int) = listOf(
    Triple(Ic.MONITOR_PLAY, "Subscriptions", channels), Triple(Ic.QUEUE, "Playlists", lists), Triple(Ic.CLOCK, "Watch later", later),
    Triple(Ic.THUMBS_UP, "Liked videos", liked), Triple(Ic.CLOCK_COUNTER_CLOCKWISE, "History", watched),
)

/** What's in the file, to choose from. */
@Composable
private fun Found(app: AppState, b: Brought) {
    val parts = parts(b.channels.size, b.lists.size, b.later.size, b.liked.size, b.watched.size).filter { it.third > 0 }
    val only = app.bringOnly
    var skip by remember { mutableStateOf(if (only == null) emptySet() else parts.mapTo(HashSet()) { it.second } - only) }
    T("Found in your file", 22, TEXT, SemiBold, modifier = Modifier.padding(bottom = 8.dp))
    for ((glyph, label, n) in parts) TickRow(label !in skip, glyph, label, grouped(n)) { skip = if (label in skip) skip - label else skip + label }
    if (only != null && parts.none { it.second == only }) T("Nothing for $only in this file", 13, HEART_RED, lines = 2, modifier = Modifier.padding(top = 8.dp))
    T("What you already have stays. Names and pictures fill in over the next minutes", 13, MUTED, lines = 2, modifier = Modifier.padding(vertical = 10.dp))
    if (b.lists.isEmpty()) T("No playlists in this file. Google leaves out those of another channel or account: get a file there too", 13, MUTED, lines = 3, modifier = Modifier.padding(bottom = 10.dp))
    val any = parts.any { it.second !in skip }
    Row(Modifier.padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Pill("Cancel", white(26), TEXT, null, Modifier.weight(1f)) { app.closeBring() }
        Pill("Import", if (any) TEXT else white(26), if (any) INK else TEXT2, null, Modifier.weight(1f)) {
            fun <T> List<T>.unless(label: String) = if (label in skip) emptyList() else this
            if (any) app.bring(Brought(b.channels.unless("Subscriptions"), b.lists.unless("Playlists"), b.later.unless("Watch later"), b.liked.unless("Liked videos"), b.watched.unless("History")))
        }
    }
}
