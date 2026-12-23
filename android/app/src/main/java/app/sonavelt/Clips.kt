// The YouTube side's lists of videos: the cards they're made of, Home, search, your channels and what you
// kept. Port of clips.rs.
package app.sonavelt

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.lazy.itemsIndexed
import kotlinx.coroutines.launch

/** A video's picture: whole, where a song's cover loses its bars. */
fun still(c: Clip) = Track(c.title, c.channel, "v:${c.id}")

/** Parts of a line. An Arabic or Hebrew name is set apart, or it takes the number after it to its other side. */
fun dotted(vararg parts: String) = parts.filter { it.isNotEmpty() }.joinToString(" · ") { p ->
    if (p.any { Character.getDirectionality(it) in RIGHT_TO_LEFT }) "\u2068$p\u2069" else p
}
private val RIGHT_TO_LEFT = listOf(Character.DIRECTIONALITY_RIGHT_TO_LEFT, Character.DIRECTIONALITY_RIGHT_TO_LEFT_ARABIC)

// ---------- pages ----------

@Composable
fun VideosPage(app: AppState) {
    val tube = app.tube
    val list = tube.topic?.let(Listing::Topic) ?: Listing.Feed
    val chips = rememberLazyListState(maxOf(TOPICS.indexOf(tube.topic), 0))
    key(list, tube.lists[list]?.scroll) {
        Page(tube.lists[list]?.scroll ?: rememberLazyListState()) { width ->
            item {
                TopRow(app)
                LazyRow(Modifier.bleed(20.dp).padding(bottom = 20.dp), chips, PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)) {
                    items(listOf(null) + TOPICS) { t -> Chip(t ?: "All", t == tube.topic) { tube.topic = t; t?.let(Listing::Topic)?.takeIf { it !in tube.lists }?.let { tube.find(it) } } }
                }
            }
            clipGrid(app, list, width)
        }
    }
}

@Composable
fun VideoSearchPage(app: AppState) {
    val tube = app.tube
    val focus = LocalFocusManager.current
    val field = remember { FocusRequester() }
    val list = Listing.Search(tube.query.trim(), tube.filter)
    fun go(q: String) { focus.clearFocus(); tube.search(q) }
    // opened to type something, unless it's to go through what was found
    LaunchedEffect(Unit) { if (list !in tube.lists) field.requestFocus() }
    val top = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    Column(Modifier.fillMaxSize().padding(top = top + 12.dp)) {
        val found = list in tube.lists || tube.asking(list)
        Row(Modifier.padding(start = 8.dp, end = if (found) 8.dp else 20.dp), verticalAlignment = Alignment.CenterVertically) {
            IconBtn(Ic.CARET_LEFT, TEXT, 44.dp, 20) { app.back() }
            Input(tube.query, "Search videos or paste a link", { tube.query = it }, Modifier.weight(1f).padding(start = 4.dp).focusRequester(field)) { go(tube.query) }
            if (found) Box {
                IconBtn(Ic.SLIDERS_HORIZONTAL, TEXT, 44.dp, 21) { focus.clearFocus(); app.filtering = true }
                if (tube.filter != Filter()) Box(Modifier.align(Alignment.TopEnd).padding(8.dp).size(7.dp).clip(CircleShape).background(LINK_BLUE))
            }
        }
        val scroll = tube.lists[list]?.scroll
        key(scroll) {
            BoxWithConstraints(Modifier.fillMaxSize()) {
                val width = maxWidth - 40.dp
                LazyColumn(Modifier.fillMaxSize(), scroll ?: rememberLazyListState(), PaddingValues(20.dp)) {
                    val channels = tube.lists[list]?.channels.orEmpty()
                    if (channels.isNotEmpty()) item {
                        LazyRow(Modifier.bleed(20.dp).padding(bottom = 28.dp), contentPadding = PaddingValues(horizontal = 12.dp), horizontalArrangement = Arrangement.Center) {
                            items(channels, key = { it.id }) { ChannelCard(app, it) }
                        }
                    }
                    if (found) clipGrid(app, list, width)
                    else recentSearches(app.lib.videoSearches.toList(), app::forgetVideoSearches) { go(it) }
                }
            }
        }
    }
}

/** What a search can be narrowed to. It's asked for once, when the sheet closes. */
@Composable
fun FilterSheet(app: AppState) {
    var f by remember { mutableStateOf(app.tube.filter) }
    fun done() { app.filtering = false; if (f != app.tube.filter) app.tube.narrow(f) }
    BackHandler { done() }
    Sheet(::done) {
        Row(Modifier.fillMaxWidth().height(40.dp), verticalAlignment = Alignment.CenterVertically) {
            T("Filters", 22, TEXT, SemiBold, modifier = Modifier.weight(1f))
            if (f != Filter()) T("Clear", 14, TEXT2, modifier = Modifier.tap { f = Filter() }.padding(8.dp))
        }
        FilterRow("Upload date", DATES, { it == f.date }) { f = f.copy(date = it) }
        FilterRow("Length", LENGTHS, { it == f.length }) { f = f.copy(length = it) }
        FilterRow("Features", FEATURES.map { it.first }, { f.features shr it and 1 == 1 }) { f = f.copy(features = f.features xor (1 shl it)) }
        FilterRow("Show", listOf("Most viewed", "Not watched yet"), { if (it == 0) f.popular else f.unwatched }) { f = if (it == 0) f.copy(popular = !f.popular) else f.copy(unwatched = !f.unwatched) }
        Pill("Done", TEXT, INK, null, Modifier.padding(vertical = 20.dp).fillMaxWidth(), ::done)
    }
}

@Composable
private fun FilterRow(name: String, all: List<String>, on: (Int) -> Boolean, pick: (Int) -> Unit) {
    T(name, 14, TEXT2, modifier = Modifier.padding(top = 16.dp, bottom = 8.dp))
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { all.forEachIndexed { i, label -> Chip(label, on(i)) { pick(i) } } }
}

/** A channel a search found: its round picture over its name. */
@Composable
private fun ChannelCard(app: AppState, c: Channel) = Column(Modifier.width(128.dp).tap { app.go(View.Channel(c.id)) }.padding(horizontal = 4.dp), horizontalAlignment = Alignment.CenterHorizontally) {
    Face(c, 88)
    // as tall in every script, or what's under it doesn't line up
    Box(Modifier.padding(top = 8.dp).height(22.dp), contentAlignment = Alignment.Center) { T(c.name, 14, TEXT, SemiBold) }
    T(c.subscribers.ifEmpty { c.handle }, 12, TEXT2)
}

/** What the channels you subscribed to put out, newest first, under their faces. */
@Composable
fun SubscriptionsPage(app: AppState) = Page { width ->
    val channels = app.lib.channels.toList()
    val tube = app.tube
    item { TopRow(app) }
    if (channels.isEmpty()) {
        item { EmptyState(app, Ghost.Faces, "Your channels' new videos", "Subscribe to channels, or import yours", listOf(Go.Bring)) }
        return@Page
    }
    item {
        // those with something new first
        val order = channels.sortedBy { !tube.unseen(it.id) }
        LazyRow(Modifier.bleed(20.dp).padding(bottom = 20.dp), contentPadding = PaddingValues(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            items(order, key = { it.id }) { c ->
                Column(Modifier.width(72.dp).tap { app.go(View.Channel(c.id)) }, horizontalAlignment = Alignment.CenterHorizontally) {
                    Box {
                        Face(c, 56)
                        if (tube.unseen(c.id)) Box(Modifier.align(Alignment.BottomEnd).size(16.dp).clip(CircleShape).background(INK).padding(3.dp).clip(CircleShape).background(LINK_BLUE))
                    }
                    T(c.name, 12, TEXT2, modifier = Modifier.padding(top = 6.dp))
                }
            }
        }
        Row(Modifier.fillMaxWidth().padding(bottom = 16.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            T("New videos", 22, TEXT, SemiBold)
            if (tube.newsWaiting && tube.fresh.isNotEmpty()) Spinner(16.dp)
            Spacer(Modifier.weight(1f))
            T("All channels", 14, TEXT2, modifier = Modifier.tap { app.go(View.Channels) }.padding(vertical = 8.dp))
        }
        if (tube.fresh.isEmpty() && !tube.newsWaiting) Empty("No videos found")
    }
    if (tube.fresh.isEmpty() && tube.newsWaiting) ghostCards(width) else clipCards(app, tube.fresh, width)
}

/** Your channels as a list. */
@Composable
fun ChannelsPage(app: AppState) = Page {
    val channels = app.lib.channels.toList()
    item {
        BackRow(app, "Your channels") {}
        if (channels.isEmpty()) EmptyState(app, Ghost.Faces, "No channels yet", "Subscribe to channels, or import yours", listOf(Go.Bring))
    }
    items(channels, key = { it.id }) { ChannelRow(app, it) }
}

/** What's yours on this side: the videos you watched, saved and liked, your playlists and channels. */
@Composable
fun YouPage(app: AppState) = Page {
    val lib = app.lib
    val watched = lib.watched.take(12)
    item {
        TopRow(app)
        RailHead("History") { if (watched.isNotEmpty()) T("See all", 14, TEXT2, modifier = Modifier.tap { app.go(View.Watched) }.padding(8.dp)) }
        if (watched.isEmpty()) T("What you watch is listed here", 14, MUTED, lines = 2, modifier = Modifier.padding(bottom = 16.dp))
        else LazyRow(Modifier.bleed(20.dp).padding(bottom = 20.dp), contentPadding = PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            items(watched, key = { it.id }) { c ->
                Column(Modifier.width(168.dp).tap(onLong = { app.clipMenu = c }) { app.tube.open(c) }) {
                    Still(app, c, 8, Modifier.fillMaxWidth())
                    T(c.title, 14, TEXT, SemiBold, lines = 2, modifier = Modifier.padding(top = 8.dp))
                    T(c.channel, 13, TEXT2, modifier = Modifier.padding(top = 2.dp))
                }
            }
        }
        val lists = lib.videoLists.toList()
        RailHead("Playlists") {
            if (lists.isNotEmpty()) T("See all", 14, TEXT2, modifier = Modifier.tap { app.go(View.VideoLists) }.padding(8.dp))
            IconBtn(Ic.PLUS, TEXT, 40.dp, 18) { app.namingList = "" }
        }
        if (lists.isEmpty()) T("No playlists yet", 14, MUTED, lines = 2, modifier = Modifier.padding(bottom = 16.dp))
        else LazyRow(Modifier.bleed(20.dp).padding(bottom = 20.dp), contentPadding = PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            items(lists.take(12), key = { it.id }) { VideoListCard(app, it, Modifier.width(168.dp)) }
        }
        for ((glyph, label, n, view) in listOf(
            Kept(Ic.CLOCK, "Watch later", lib.watchLater.size, View.Later),
            Kept(Ic.THUMBS_UP, "Liked videos", lib.liked.size, View.Liked),
            Kept(Ic.MONITOR_PLAY, "Your channels", lib.channels.size, View.Channels),
        )) Row(Modifier.fillMaxWidth().height(56.dp).tap { app.go(view) }, verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.size(40.dp).clip(RoundedCornerShape(10.dp)).background(white(18)), contentAlignment = Alignment.Center) { Icon(glyph, 19, TEXT) }
            T(label, 16, TEXT, modifier = Modifier.weight(1f).padding(horizontal = 14.dp))
            if (n > 0) T("$n", 14, MUTED)
            Icon(Ic.CARET_RIGHT, 16, MUTED, Modifier.padding(start = 10.dp))
        }
    }
}

@Composable
private fun RailHead(title: String, action: @Composable () -> Unit) = Row(Modifier.fillMaxWidth().heightIn(min = 40.dp).padding(bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
    T(title, 22, TEXT, SemiBold, modifier = Modifier.weight(1f))
    action()
}

private data class Kept(val glyph: String, val label: String, val n: Int, val view: View)

/** A channel: its banner, who it is, and its videos in the order you pick. */
@Composable
fun ChannelPage(app: AppState, id: String) {
    val tube = app.tube
    val list = Listing.Of(id, tube.orders[id] ?: 0)
    val page = tube.pages[id]
    key(tube.lists[list]?.scroll) {
        Page(tube.lists[list]?.scroll ?: rememberLazyListState()) { width ->
            item {
                val c = page?.channel ?: app.lib.channels.firstOrNull { it.id == id }
                BackRow(app, "") {}
                if (page?.banner != null) ArtImage(picture(page.banner, "$id-banner"), 12, Modifier.fillMaxWidth().aspectRatio(6.2f), ArtCache.HI)
                if (c != null) {
                    Row(Modifier.padding(top = 16.dp), verticalAlignment = Alignment.CenterVertically) {
                        Face(c, 72)
                        Column(Modifier.weight(1f).padding(start = 16.dp)) {
                            T(c.name, 24, TEXT, SemiBold, lines = 2)
                            T(c.handle, 13, TEXT2)
                            T(dotted(c.subscribers, page?.count.orEmpty()), 13, TEXT2)
                        }
                    }
                    var whole by remember { mutableStateOf(false) }
                    page?.about?.takeIf { it.isNotEmpty() }?.let { about ->
                        T(if (whole) plainText(about) else plainText(about).replace(Regex("\\s+"), " "), 14, MUTED, lines = if (whole) 40 else 2, modifier = Modifier.padding(top = 12.dp).tap { whole = !whole })
                    }
                    Box(Modifier.padding(top = 14.dp)) { SubscribeBtn(app, c) }
                }
                if (page != null && page.orders.isNotEmpty()) LazyRow(Modifier.bleed(20.dp).padding(top = 20.dp), contentPadding = PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    items(page.orders.size) { i -> Chip(page.orders[i].first, i == list.order) { tube.orders[id] = i; tube.channel(id) } }
                }
                Spacer(Modifier.height(20.dp))
                if (page != null && tube.lists[list]?.clips?.isEmpty() == true) Empty("No videos here yet")
            }
            if (page == null || tube.lists[list]?.clips?.isEmpty() != true) clipGrid(app, list, width)
        }
    }
}

/** The way back, the page's name, and what there is to do on it. */
@Composable
fun BackRow(app: AppState, title: String, action: @Composable () -> Unit) = Row(Modifier.fillMaxWidth().bleed(12.dp).padding(bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
    IconBtn(Ic.CARET_LEFT, TEXT, 44.dp, 20) { app.back() }
    T(title, 22, TEXT, SemiBold, modifier = Modifier.weight(1f).padding(start = 4.dp))
    action()
}

// ---------- what they're made of ----------

/** A list's videos, which goes on as you scroll. */
private fun LazyListScope.clipGrid(app: AppState, list: Listing, width: Dp) {
    val held = app.tube.lists[list]
    when {
        held == null -> ghostCards(width)
        held.problem != null -> item {
            Empty(held.problem)
            Pill("Try again", white(26), TEXT) { app.tube.find(list) }
        }
        else -> {
            clipCards(app, held.clips, width)
            // on screen a little before the end is reached
            if (held.more != null) item(key = "more${held.clips.size}") {
                LaunchedEffect(Unit) { app.tube.find(list, further = true) }
                Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) { Spinner() }
            }
        }
    }
}

private val GAP = 16.dp

private fun LazyListScope.clipCards(app: AppState, clips: List<Clip>, width: Dp) {
    val (cols, w) = cardColumns(width, 280.dp, GAP)
    val rows = clips.chunked(cols)
    itemsIndexed(rows, key = { _, r -> r[0].id }) { i, row ->
        // the next ones' pictures, there before you scroll to them
        LaunchedEffect(row) { for (r in rows.drop(i + 1).take(3)) r.forEach { c -> launch { ArtCache.get(still(c), ArtCache.HI); c.avatar?.let { ArtCache.get(picture(it, c.channelId)) } } } }
        Row(Modifier.padding(bottom = 24.dp), horizontalArrangement = Arrangement.spacedBy(GAP)) { row.forEach { ClipCard(app, it, Modifier.width(w)) } }
    }
}

/** What stands in for videos on their way. */
private fun LazyListScope.ghostCards(width: Dp) {
    val (cols, w) = cardColumns(width, 280.dp, GAP)
    items(3) {
        Row(Modifier.padding(bottom = 24.dp).breathe(), horizontalArrangement = Arrangement.spacedBy(GAP)) {
            repeat(cols) {
                Column(Modifier.width(w)) {
                    Box(Modifier.fillMaxWidth().aspectRatio(16 / 9f).clip(RoundedCornerShape(12.dp)).background(white(18)))
                    Line(Modifier.padding(start = 48.dp, top = 14.dp).fillMaxWidth(0.8f).height(11.dp))
                    Line(Modifier.padding(start = 48.dp, top = 8.dp).fillMaxWidth(0.5f).height(9.dp))
                }
            }
        }
    }
}

/** A video's still with its length in the corner, and how far you got. */
@Composable
fun Still(app: AppState, c: Clip, radius: Int, modifier: Modifier, size: Int = ArtCache.CARD) = Box(modifier.aspectRatio(16 / 9f)) {
    ArtImage(still(c), radius, Modifier.fillMaxSize(), size)
    val seen = app.lib.watched.firstOrNull { it.id == c.id && it.length > 0 }?.let { (it.stopped / it.length).toFloat().coerceIn(0f, 1f) } ?: 0f
    if (c.length > 0) Box(Modifier.align(Alignment.BottomEnd).padding(end = 6.dp, bottom = if (seen > 0.005f) 14.dp else 6.dp).clip(RoundedCornerShape(5.dp)).background(black(200)).padding(horizontal = 6.dp, vertical = 2.dp)) { T(fmtTime(c.length), 12, TEXT, SemiBold) }
    if (seen > 0.005f) Canvas(Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(6.dp).height(3.dp).clip(CircleShape).background(black(120))) {
        drawRect(white(110))
        drawRect(VIDEO_RED, size = Size(this.size.width * seen, this.size.height))
    }
}

/** A channel's round picture, or its first letter until there is one. */
@Composable
fun Face(c: Channel, size: Int, modifier: Modifier = Modifier) {
    if (c.avatar != null) ArtImage(picture(c.avatar, c.id), 0, modifier.size(size.dp), circle = true)
    else Box(modifier.size(size.dp).clip(CircleShape).background(white(26)), contentAlignment = Alignment.Center) { T(c.name.trimStart('@').take(1).uppercase(), size * 9 / 20, TEXT2, SemiBold) }
}

@Composable
private fun ClipCard(app: AppState, c: Clip, modifier: Modifier) = Column(modifier.tap(onLong = { app.clipMenu = c }) { app.tube.open(c) }) {
    Still(app, c, 12, Modifier.fillMaxWidth(), ArtCache.HI)
    Row(Modifier.padding(top = 10.dp)) {
        if (c.avatar != null) Face(Channel(c.channelId, c.channel, c.avatar), 36, Modifier.tap { if (c.channelId.isNotEmpty()) app.go(View.Channel(c.channelId)) })
        Column(Modifier.weight(1f).padding(start = if (c.avatar != null) 12.dp else 0.dp)) {
            T(c.title, 15, TEXT, SemiBold, lines = 2)
            T(dotted(c.channel, c.views, c.aged(unixNow())), 13, TEXT2, lines = 2, modifier = Modifier.padding(top = 2.dp))
        }
        MenuBtn(app, c)
    }
}

@Composable
fun MenuBtn(app: AppState, c: Clip) = Box(Modifier.size(36.dp, 40.dp).tap { app.clipMenu = c }, contentAlignment = Alignment.TopEnd) { Icon(Ic.DOTS_THREE_VERTICAL, 20, TEXT2) }

/** A video as a row. */
@Composable
fun ClipRow(app: AppState, c: Clip, still: Dp = 150.dp, open: () -> Unit = { app.tube.open(c) }) = Row(Modifier.fillMaxWidth().tap(onLong = { app.clipMenu = c }, onClick = open).padding(vertical = 6.dp)) {
    Still(app, c, 8, Modifier.width(still))
    Column(Modifier.weight(1f).padding(start = 12.dp)) {
        // one that's gone has no name to be found
        T(c.title.ifEmpty { if (c.id in app.tube.namesAsked) "Unavailable video" else "Video" }, 14, if (c.title.isEmpty()) TEXT2 else TEXT, SemiBold, lines = 2)
        if (c.channel.isNotEmpty()) T(c.channel, 13, TEXT2, modifier = Modifier.padding(top = 2.dp))
        T(dotted(c.views, c.aged(unixNow())), 13, MUTED)
    }
    MenuBtn(app, c)
}

/** A channel to open or subscribe to. */
@Composable
private fun ChannelRow(app: AppState, c: Channel) = Row(Modifier.fillMaxWidth().tap { app.go(View.Channel(c.id)) }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
    Face(c, 48)
    Column(Modifier.weight(1f).padding(horizontal = 14.dp)) {
        T(c.name, 16, TEXT, SemiBold)
        if (c.subscribers.isNotEmpty()) T(c.subscribers, 13, TEXT2) else if (c.handle.isNotEmpty()) T(c.handle, 13, TEXT2)
    }
    SubscribeBtn(app, c)
}

/** Subscribe, or that you are. */
@Composable
fun SubscribeBtn(app: AppState, c: Channel) {
    if (!isChannel(c.id)) return
    val on = app.subscribed(c.id)
    Box(Modifier.height(36.dp).clip(RoundedCornerShape(18.dp)).background(if (on) white(26) else TEXT).tap { app.subscribe(c) }.padding(horizontal = 16.dp), contentAlignment = Alignment.Center) {
        T(if (on) "Subscribed" else "Subscribe", 14, if (on) TEXT else INK, SemiBold)
    }
}

/** What can be done with a video besides watching it. */
@Composable
fun ClipSheet(app: AppState, c: Clip) {
    val ctx = LocalContext.current
    fun act(f: () -> Unit) { app.clipMenu = null; f() }
    Sheet({ app.clipMenu = null }) {
        Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.padding(bottom = 8.dp)) {
            Still(app, c, 8, Modifier.width(96.dp))
            Column(Modifier.padding(start = 12.dp)) {
                T(c.title, 15, TEXT, SemiBold, lines = 2)
                T(c.channel, 13, TEXT2)
            }
        }
        MenuItem(Ic.CLOCK, if (app.lib.watchLater.any { it.id == c.id }) "Remove from Watch later" else "Save to Watch later") { act { app.later(c) } }
        MenuItem(Ic.QUEUE, "Save to playlist") { act { app.savingClip = c } }
        val own = (app.view as? View.VideoList)?.let { v -> app.lib.videoLists.firstOrNull { it.id == v.id } }?.takeIf { l -> l.clips.any { it.id == c.id } }
        if (own != null) {
            if (own.clips.first().id != c.id) MenuItem(Ic.ARROW_LINE_UP, "Move to the top") { act { app.moveClip(own.id, c.id, own.clips.first().id) } }
            if (own.clips.last().id != c.id) MenuItem(Ic.ARROW_LINE_DOWN, "Move to the end") { act { app.moveClip(own.id, c.id, own.clips.last().id) } }
            MenuItem(Ic.X, "Remove from this playlist") { act { app.putIn(own.id, c) } }
        }
        val (from, list) = when (app.view) { View.Watched, View.You -> "history" to app.lib.watched; View.Liked -> "Liked videos" to app.lib.liked; else -> "" to mutableListOf() }
        if (list.any { it.id == c.id }) MenuItem(Ic.TRASH, "Remove from $from") { act { app.forgetClip(list, c.id) } }
        if (isChannel(c.channelId)) MenuItem(Ic.USER, "Go to channel") { act { app.go(View.Channel(c.channelId)) } }
        MenuItem(Ic.EXPORT, "Share") { act { shareClip(ctx, c) } }
        Box(Modifier.fillMaxWidth().padding(vertical = 6.dp).height(1.dp).background(HAIR))
        MenuItem(Ic.EYE_SLASH, "Not interested") { act { app.hideVideo(c, wholeChannel = false) } }
        if (c.channelId.isNotEmpty()) MenuItem(Ic.PROHIBIT, "Don't recommend this channel") { act { app.hideVideo(c, wholeChannel = true) } }
    }
}
