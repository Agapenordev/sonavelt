// A channel's page: its banner and who it is, then its Home, videos, playlists and posts, and all it says
// about itself. Port of channel.rs.
package app.sonavelt

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private fun web(ctx: Context, url: String) { runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) } }

@Composable
fun ChannelPage(app: AppState, id: String) {
    val tube = app.tube
    val now = tube.showing[id] ?: Shown(ChannelTab.Home)
    val page = tube.pages[id]?.getOrNull()
    var searching by remember(id) { mutableStateOf(now.words.isNotEmpty()) }
    fun leaveSearch() { searching = false; if (now.words.isNotEmpty()) tube.show(id, now.copy(words = "")) }
    if (searching) BackHandler { leaveSearch() }
    Page(tube.scrolls.getOrPut(id) { LazyListState() }) { width ->
        item(key = "head") {
            if (searching) SearchRow(now.words, ::leaveSearch) { tube.show(id, now.copy(words = it)) }
            else BackRow(app, "") { if (page?.tabs?.any { it.first == ChannelTab.Videos } == true) IconBtn(Ic.MAGNIFYING_GLASS, TEXT, 44.dp, 21) { searching = true } }
            val c = page?.channel ?: app.lib.channels.firstOrNull { it.id == id }
            if (c != null) Head(app, c, page)
            tube.pages[id]?.exceptionOrNull()?.let { e ->
                Empty(e.message ?: "Couldn't reach YouTube")
                Pill("Try again", white(26), TEXT) { tube.channel(id) }
            }
            if (page != null) Parts(app, id, page, now)
        }
        when {
            page == null -> if (tube.pages[id] == null) ghostCards(width)
            now.words.isNotEmpty() -> clipGrid(app, Listing.Within(id, now.words), width)
            now.tab == ChannelTab.Videos -> clipGrid(app, Listing.Of(id, now.order), width)
            now.tab == ChannelTab.Home -> items(page.shelves) { ShelfRow(app, id, it) }
            else -> part(app, page.channel, now.tab, width)
        }
    }
}

/** Words to look for among a channel's videos. */
@Composable
private fun SearchRow(words: String, leave: () -> Unit, find: (String) -> Unit) {
    val focus = LocalFocusManager.current
    val field = remember { FocusRequester() }
    var typed by remember { mutableStateOf(words) }
    LaunchedEffect(Unit) { if (words.isEmpty()) field.requestFocus() }
    Row(Modifier.fillMaxWidth().bleed(12.dp).padding(bottom = 12.dp, end = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        IconBtn(Ic.CARET_LEFT, TEXT, 44.dp, 20, leave)
        Input(typed, "Search this channel", { typed = it }, Modifier.weight(1f).padding(start = 4.dp).focusRequester(field)) { focus.clearFocus(); find(typed.trim()) }
    }
}

/** Who a channel is, and how what it says about itself begins. */
@Composable
private fun Head(app: AppState, c: Channel, page: ChannelPage?) = Column {
    val ctx = LocalContext.current
    if (page?.banner != null) ArtImage(picture(page.banner, "${c.id}-banner"), 12, Modifier.fillMaxWidth().padding(bottom = 16.dp).aspectRatio(6.2f), ArtCache.HI)
    Row(verticalAlignment = Alignment.CenterVertically) {
        Face(c, 80)
        Column(Modifier.weight(1f).padding(start = 16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                T(c.name, 24, TEXT, SemiBold, lines = 2, modifier = Modifier.weight(1f, fill = false))
                if (page?.verified == true) Box(Modifier.padding(start = 6.dp)) { FillIcon(Ic.CHECK_CIRCLE, 16, TEXT2) }
            }
            if (c.handle.isNotEmpty()) T(c.handle, 14, TEXT, modifier = Modifier.padding(top = 2.dp))
            T(dotted(c.subscribers, page?.count.orEmpty()), 13, TEXT2, modifier = Modifier.padding(top = 2.dp))
        }
    }
    if (page != null && (page.about.isNotEmpty() || page.more != null)) Row(Modifier.fillMaxWidth().tap { app.tube.about(c.id) }.padding(top = 12.dp, bottom = 4.dp)) {
        if (page.about.isNotEmpty()) T(plainText(page.about).replace(Regex("\\s+"), " "), 14, TEXT2, modifier = Modifier.weight(1f, fill = false).padding(end = 8.dp))
        T("more", 14, TEXT, SemiBold)
    }
    page?.link?.let { (reads, to) ->
        Row(Modifier.padding(top = 4.dp), Arrangement.spacedBy(8.dp), Alignment.CenterVertically) {
            T(reads, 14, LINK_BLUE, modifier = Modifier.weight(1f, fill = false).tap { web(ctx, to) }.padding(vertical = 4.dp))
            if (page.links.isNotEmpty()) T(page.links, 14, TEXT, SemiBold, modifier = Modifier.tap { app.tube.about(c.id) }.padding(vertical = 4.dp))
        }
    }
    Box(Modifier.padding(top = 12.dp)) { SubscribeBtn(app, c) }
}

/** A channel's parts in a row, over the order of its videos. */
@Composable
private fun Parts(app: AppState, id: String, page: ChannelPage, now: Shown) = Column(Modifier.padding(top = 12.dp, bottom = 20.dp)) {
    val tabs = listOfNotNull(ChannelTab.Home.takeIf { page.shelves.isNotEmpty() }) + page.tabs.map { it.first }
    Box(Modifier.fillMaxWidth()) {
        Box(Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(1.dp).background(HAIR))
        LazyRow(horizontalArrangement = Arrangement.spacedBy(24.dp)) {
            items(tabs) { tab ->
                val on = tab == now.tab && now.words.isEmpty()
                val line = Modifier.drawBehind { if (on) 2.dp.toPx().let { drawRect(TEXT, Offset(0f, size.height - it), Size(size.width, it)) } }
                Box(Modifier.height(44.dp).then(line).tap { app.tube.show(id, Shown(tab, now.order)) }, contentAlignment = Alignment.Center) { T(tab.name, 15, if (on) TEXT else TEXT2, SemiBold) }
            }
        }
    }
    val orders = app.tube.lists[Listing.Of(id, 0)]?.orders.orEmpty()
    if (now.tab == ChannelTab.Videos && now.words.isEmpty() && orders.size > 1) {
        Row(Modifier.padding(top = 8.dp).tap { app.orderingChannel = id }.padding(vertical = 8.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
            T(orders.getOrNull(now.order)?.first.orEmpty(), 14, TEXT, SemiBold)
            Icon(Ic.CARET_DOWN, 14, TEXT)
        }
    }
}

/** A line of a channel's Home. */
@Composable
private fun ShelfRow(app: AppState, id: String, s: ChannelShelf) = Column(Modifier.padding(bottom = 24.dp)) {
    T(s.title, 19, TEXT, SemiBold, modifier = Modifier.padding(bottom = 12.dp))
    LazyRow(Modifier.bleed(20.dp), contentPadding = PaddingValues(horizontal = 20.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        items(s.clips) { ClipCard(app, it, Modifier.width(260.dp), id) }
        items(s.sets) { SetCard(app, it, Modifier.width(260.dp)) }
        items(s.posts) { SmallPost(it) }
    }
}

/** Its playlists or posts, which go on as you scroll. */
private fun LazyListScope.part(app: AppState, c: Channel, tab: ChannelTab, width: Dp) {
    val tube = app.tube
    val got = tube.parts[c.id to tab]
    val s = got?.getOrNull()
    if (s == null) {
        if (got == null) ghostCards(width)
        else item {
            Empty(got.exceptionOrNull()?.message ?: "Couldn't reach YouTube")
            Pill("Try again", white(26), TEXT) { tube.more(c.id, tab) }
        }
        return
    }
    if (tab == ChannelTab.Playlists) {
        val (cols, w) = cardColumns(width, 160.dp, 14.dp)
        items(s.sets.chunked(cols), key = { it[0].id }) { row ->
            Row(Modifier.padding(bottom = 20.dp), horizontalArrangement = Arrangement.spacedBy(14.dp)) { row.forEach { SetCard(app, it, Modifier.width(w)) } }
        }
    } else items(s.posts, key = { it.id }) { PostCard(app, c, it) }
    if (s.sets.isEmpty() && s.posts.isEmpty()) item { Empty(if (tab == ChannelTab.Posts) "No posts here yet" else "No playlists here yet") }
    else if (s.more != null) item(key = "more${s.sets.size + s.posts.size}") {
        LaunchedEffect(Unit) { tube.more(c.id, tab) }
        Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) { Spinner() }
    }
}

/** A playlist: its first video's still, how many there are, and its name. */
@Composable
private fun SetCard(app: AppState, s: ClipSet, modifier: Modifier) = Column(modifier.tap { app.go(View.LinkedList(s.id)) }) {
    Box(Modifier.fillMaxWidth().aspectRatio(16 / 9f).clip(RoundedCornerShape(10.dp)).background(white(18))) {
        if (s.cover != null) ArtImage(picture(s.cover, s.id), 10, Modifier.matchParentSize(), ArtCache.CARD)
        Row(Modifier.align(Alignment.BottomEnd).padding(6.dp).clip(RoundedCornerShape(5.dp)).background(black(200)).padding(horizontal = 6.dp, vertical = 3.dp), Arrangement.spacedBy(4.dp), Alignment.CenterVertically) {
            Icon(Ic.QUEUE, 12, TEXT)
            T(s.count, 12, TEXT, SemiBold)
        }
    }
    T(s.name, 14, TEXT, SemiBold, lines = 2, modifier = Modifier.padding(top = 8.dp))
}

private fun address(p: Post) = "https://www.youtube.com/post/${p.id}"

/** A post on a channel's Home: when it was, how it starts, and its first picture. */
@Composable
private fun SmallPost(p: Post) {
    val ctx = LocalContext.current
    Row(Modifier.width(300.dp).height(132.dp).clip(RoundedCornerShape(12.dp)).background(white(14)).tap { web(ctx, address(p)) }.padding(14.dp)) {
        Column(Modifier.weight(1f)) {
            T(p.age, 12, MUTED)
            T(p.text, 14, TEXT, lines = 4, modifier = Modifier.weight(1f).padding(top = 4.dp))
            if (p.likes.isNotEmpty()) Likes(p.likes)
        }
        val shot = p.pictures.firstOrNull()?.let { picture(it.first, p.id) } ?: p.clip?.let(::still) ?: return@Row
        ArtImage(shot, 8, Modifier.padding(start = 12.dp).size(88.dp), ArtCache.CARD)
    }
}

@Composable
private fun Likes(n: String) = Row(Modifier.padding(top = 4.dp), Arrangement.spacedBy(6.dp), Alignment.CenterVertically) {
    Icon(Ic.THUMBS_UP, 14, TEXT2)
    T(n, 13, TEXT2)
}

/** A post in full. */
@Composable
private fun PostCard(app: AppState, c: Channel, p: Post) = Column(Modifier.padding(bottom = 16.dp).fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(white(12)).padding(16.dp), Arrangement.spacedBy(12.dp)) {
    val ctx = LocalContext.current
    Row(verticalAlignment = Alignment.CenterVertically) {
        Face(c, 36)
        Column(Modifier.weight(1f).padding(start = 12.dp)) {
            T(c.name, 14, TEXT, SemiBold)
            T(p.age, 12, MUTED)
        }
        IconBtn(Ic.ARROW_SQUARE_OUT, null, 40.dp, 18) { web(ctx, address(p)) }
    }
    if (p.text.isNotEmpty()) Words(app, p.text, p.links, TEXT)
    for (choice in p.choices) Box(Modifier.fillMaxWidth().border(1.dp, HAIR, RoundedCornerShape(10.dp)).padding(12.dp)) { T(choice, 14, TEXT, lines = 3) }
    p.pictures.singleOrNull()?.let { (url, wide) -> ArtImage(picture(url, p.id), 12, Modifier.fillMaxWidth().aspectRatio(wide.coerceIn(0.7f, 3f)), ArtCache.HI) }
    if (p.pictures.size > 1) LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) { items(p.pictures) { ArtImage(picture(it.first, p.id), 12, Modifier.size(240.dp), ArtCache.CARD) } }
    if (p.clip != null) ClipRow(app, p.clip, 130.dp)
    if (p.likes.isNotEmpty()) Likes(p.likes)
}

@Composable
private fun Words(app: AppState, text: String, links: List<Pair<IntRange, Link>>, color: Color) =
    BasicText(linked(app, text, links), style = TextStyle(fontFamily = Sans, fontSize = 14.sp, lineHeight = 20.sp, color = color, textAlign = TextAlign.Left, textDirection = TextDirection.Content))

// ---------- sheets ----------

/** The order a channel's videos come in. */
@Composable
fun OrderSheet(app: AppState, id: String) = Sheet({ app.orderingChannel = null }) {
    val now = app.tube.showing[id] ?: return@Sheet
    app.tube.lists[Listing.Of(id, 0)]?.orders.orEmpty().forEachIndexed { i, (name, _) ->
        Row(Modifier.fillMaxWidth().height(48.dp).tap { app.orderingChannel = null; app.tube.show(id, now.copy(order = i)) }, verticalAlignment = Alignment.CenterVertically) {
            T(name, 16, TEXT, if (i == now.order) SemiBold else Sans, modifier = Modifier.weight(1f))
            if (i == now.order) Icon(Ic.CHECK, 18, TEXT)
        }
    }
}

/** All a channel says about itself. */
@Composable
fun AboutSheet(app: AppState, id: String) = Sheet({ app.aboutChannel = null }) {
    val page = app.tube.pages[id]?.getOrNull() ?: return@Sheet
    val about = app.tube.abouts[id]
    val ctx = LocalContext.current
    T(page.channel.name, 22, TEXT, SemiBold, lines = 2)
    Column(Modifier.fillMaxWidth().heightIn(max = (LocalConfiguration.current.screenHeightDp * 0.7f).dp).verticalScroll(rememberScrollState())) {
        val text = about?.text ?: page.about
        if (text.isNotEmpty()) { Title("Description"); Words(app, plainText(text), emptyList(), TEXT2) }
        if (about == null) { if ("about" in app.busy) Box(Modifier.padding(top = 16.dp)) { Spinner() }; return@Column }
        if (about.links.isNotEmpty()) Title("Links")
        for ((name, reads, to) in about.links) Row(Modifier.fillMaxWidth().tap { web(ctx, to) }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(mark(to), 20, TEXT2)
            Column(Modifier.weight(1f).padding(start = 16.dp)) {
                T(name, 15, TEXT, SemiBold)
                T(reads, 13, LINK_BLUE)
            }
        }
        Title("More info")
        for ((glyph, what) in listOf(
            Ic.GLOBE_SIMPLE to about.address, Ic.MAP_PIN to about.country, Ic.INFO to about.joined,
            Ic.USERS to page.channel.subscribers, Ic.MONITOR_PLAY to page.count, Ic.CHART_LINE_UP to about.views,
        )) if (what.isNotEmpty()) Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(glyph, 20, TEXT2)
            T(what, 15, TEXT, modifier = Modifier.padding(start = 16.dp))
        }
        Spacer(Modifier.height(8.dp))
    }
}

@Composable
private fun Title(s: String) = T(s, 17, TEXT, SemiBold, modifier = Modifier.padding(top = 20.dp, bottom = 8.dp))

/** The sign of the place a link leads to. */
fun mark(to: String): String = when (to.substringAfter("//").substringBefore('/').removePrefix("www.")) {
    "instagram.com" -> Ic.INSTAGRAM_LOGO
    "tiktok.com" -> Ic.TIKTOK_LOGO
    "x.com", "twitter.com" -> Ic.X_LOGO
    "facebook.com" -> Ic.FACEBOOK_LOGO
    "discord.gg", "discord.com" -> Ic.DISCORD_LOGO
    "patreon.com" -> Ic.PATREON_LOGO
    "paypal.me", "paypal.com" -> Ic.PAYPAL_LOGO
    "reddit.com" -> Ic.REDDIT_LOGO
    "twitch.tv" -> Ic.TWITCH_LOGO
    "open.spotify.com" -> Ic.SPOTIFY_LOGO
    "soundcloud.com" -> Ic.SOUNDCLOUD_LOGO
    "github.com" -> Ic.GITHUB_LOGO
    "youtube.com" -> Ic.YOUTUBE_LOGO
    "t.me" -> Ic.TELEGRAM_LOGO
    "linkedin.com" -> Ic.LINKEDIN_LOGO
    "threads.net" -> Ic.THREADS_LOGO
    else -> Ic.GLOBE_SIMPLE
}
