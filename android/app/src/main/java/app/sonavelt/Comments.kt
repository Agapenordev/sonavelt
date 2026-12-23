// The comments under a video, to read: YouTube takes new ones only from an account. Port of comments.rs.
package app.sonavelt

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** Which comments an answer holds. */
sealed interface Part {
    /** All of them from the start, in the order at this place among `Comments.orders` */
    data class Order(val n: Int) : Part
    data object More : Part
    /** The replies to one, or the ones after those already there */
    data class Replies(val id: String) : Part
}

data class Replies(val open: Boolean = false, val loading: Boolean = false, val list: List<Comment> = emptyList(), val more: String? = null)

/** The comments of the open video, as far as they were read. */
class Talk {
    var all by mutableStateOf(Comments()); private set
    var order by mutableStateOf(0); private set
    var asked by mutableStateOf(false); private set
    var loading by mutableStateOf(false); private set
    var failed by mutableStateOf(false); private set
    val replies = mutableStateMapOf<String, Replies>()
    /** Long ones that were opened to read in full */
    val whole = mutableStateMapOf<String, Unit>()

    /** What to ask for a part; null when it's on its way or there's nothing to ask for. */
    fun ask(part: Part, first: String): String? {
        if (part is Part.Replies) {
            val start = all.list.firstOrNull { it.id == part.id }?.replies?.second ?: return null
            val r = replies[part.id] ?: Replies()
            val token = if (r.list.isEmpty()) start else r.more
            if (token == null || r.loading) return null
            replies[part.id] = r.copy(loading = true)
            return token
        }
        if (loading) return null
        val token = if (part is Part.Order) all.orders.getOrNull(part.n)?.second ?: first else all.more ?: return null
        asked = true; loading = true; failed = false
        return token
    }

    fun answer(part: Part, r: Result<Comments>) {
        val c = r.getOrNull()
        if (part is Part.Replies) {
            val of = replies[part.id] ?: Replies()
            replies[part.id] = of.copy(loading = false, list = (of.list + c?.list.orEmpty()).distinctBy { it.id }, more = c?.more)
            return
        }
        loading = false
        when {
            part is Part.Order && c == null -> failed = true
            part is Part.Order && c != null -> {
                // the count and the orders come only with the first answer
                all = Comments(c.count.ifEmpty { all.count }, c.list.distinctBy { it.id }, c.more, c.orders.ifEmpty { all.orders })
                order = part.n
                replies.clear()
            }
            // the end of the list isn't asked for again when it fails
            else -> all = Comments(all.count, (all.list + c?.list.orEmpty()).distinctBy { it.id }, c?.more, all.orders)
        }
    }

    /** Show or hide the replies to one. True when they have to be asked for first. */
    fun fold(id: String): Boolean {
        val of = replies[id] ?: Replies()
        replies[id] = of.copy(open = !of.open)
        return !of.open && of.list.isEmpty()
    }
}

// ---------- on a video's page ----------

/** The comments as rows of the page they're on. */
fun LazyListScope.comments(app: AppState) {
    val tube = app.tube
    val talk = tube.talk
    val all = talk.all
    if (tube.page?.comments == null) return item { Empty("Comments are turned off") }
    item {
        Row(Modifier.padding(bottom = 8.dp), horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            all.orders.forEachIndexed { i, (name, _) ->
                T(name, 14, if (i == talk.order) TEXT else MUTED, SemiBold, modifier = Modifier.tap { if (i != talk.order) tube.comments(Part.Order(i)) }.padding(vertical = 8.dp))
            }
        }
        when {
            talk.failed -> {
                Empty("Couldn't load the comments")
                Pill("Try again", white(26), TEXT) { tube.comments(Part.Order(talk.order)) }
            }
            all.list.isEmpty() -> if (talk.loading) LoadingRows(4) else Empty("No comments yet")
        }
    }
    // while another order is on its way
    val dim = if (talk.loading && all.more == null) 0.5f else 1f
    for (c in all.list) {
        item(key = c.id) { CommentRow(app, talk, c, 36, Modifier.alpha(dim)) }
        val (label, _) = c.replies ?: continue
        val of = talk.replies[c.id] ?: Replies()
        val part = Part.Replies(c.id)
        item(key = "${c.id} replies") { Link(label, if (of.open) Ic.CARET_UP else Ic.CARET_DOWN) { if (talk.fold(c.id)) tube.comments(part) } }
        if (!of.open) continue
        items(of.list, key = { "${c.id} ${it.id}" }) { CommentRow(app, talk, it, 24, Modifier.padding(start = 48.dp)) }
        if (of.loading) item(key = "${c.id} loading") { Box(Modifier.padding(start = 48.dp, bottom = 12.dp)) { Spinner() } }
        else if (of.more != null) item(key = "${c.id} more") { Link("Show more replies", null) { tube.comments(part) } }
    }
    if (all.more != null) item(key = "more comments ${all.list.size}") {
        LaunchedEffect(Unit) { tube.comments(Part.More) }
        Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) { Spinner() }
    }
}

@Composable
private fun Link(label: String, glyph: String?, onClick: () -> Unit) = Row(Modifier.padding(start = 48.dp).tap(onClick = onClick).padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
    glyph?.let { Icon(it, 16, LINK_BLUE) }
    T(label, 14, LINK_BLUE, SemiBold)
}

/** One comment: who, when, what, and how many liked it. */
@Composable
private fun CommentRow(app: AppState, talk: Talk, c: Comment, side: Int, modifier: Modifier) = Row(modifier.fillMaxWidth().padding(top = 10.dp, bottom = 6.dp)) {
    val channel = { if (isChannel(c.channelId)) app.go(View.Channel(c.channelId)) }
    Face(Channel(c.channelId, c.author, c.avatar), side, Modifier.tap(onClick = channel))
    Column(Modifier.weight(1f).padding(start = 12.dp)) {
        if (c.pinned) Row(Modifier.padding(bottom = 2.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) { Icon(Ic.PUSH_PIN, 13, MUTED); T("Pinned", 12, MUTED) }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            // the video's own channel stands out
            val mark = if (c.creator) Modifier.clip(RoundedCornerShape(8.dp)).background(white(34)).padding(horizontal = 6.dp, vertical = 1.dp) else Modifier
            T(c.author, 13, TEXT, SemiBold, modifier = Modifier.weight(1f, fill = false).tap(onClick = channel).then(mark))
            T(c.age, 12, MUTED)
        }
        val whole = c.id in talk.whole
        var cut by remember { mutableStateOf(false) }
        BasicText(
            linked(app, c.text, c.links), Modifier.padding(top = 3.dp), TextStyle(fontFamily = Sans, fontSize = 14.sp, lineHeight = 20.sp, color = white(220), textAlign = TextAlign.Left, textDirection = TextDirection.Content),
            onTextLayout = { if (!whole) cut = it.hasVisualOverflow }, overflow = TextOverflow.Ellipsis, maxLines = if (whole) Int.MAX_VALUE else 5,
        )
        val likes = c.likes.takeIf { it != "0" }.orEmpty()
        if (likes.isNotEmpty() || c.heart || cut) Row(Modifier.padding(top = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            if (likes.isNotEmpty()) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) { Icon(Ic.THUMBS_UP, 14, TEXT2); T(likes, 13, TEXT2) }
            if (c.heart) FillIcon(Ic.HEART, 13, HEART_RED)
            if (cut) T(if (whole) "Show less" else "Read more", 13, TEXT2, SemiBold, modifier = Modifier.tap { if (whole) talk.whole.remove(c.id) else talk.whole[c.id] = Unit })
        }
    }
}
