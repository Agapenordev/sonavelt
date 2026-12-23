// Sync documents: the library as sets with timestamps, the diff against the last synced snapshot, and the merge.
// Port of sync.rs; both platforms must give the same merge, byte for byte, or devices republish over each other.
package app.sonavelt

import kotlinx.serialization.EncodeDefault
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.encodeToString
import kotlinx.serialization.decodeFromString
import kotlinx.serialization.json.encodeToJsonElement
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.io.File
import java.io.IOException
import java.nio.ByteBuffer
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.TreeMap

/** Rust's `str` order: by code point, which UTF-16 `compareTo` isn't past U+FFFF. */
fun cmpCodePoints(a: String, b: String): Int {
    var i = 0
    while (i < a.length && i < b.length) {
        val x = a.codePointAt(i)
        val y = b.codePointAt(i)
        if (x != y) return x.compareTo(y)
        i += Character.charCount(x)
    }
    return (a.length - i).compareTo(b.length - i)
}

private val CodePoints = Comparator<String> { a, b -> cmpCodePoints(a, b) }

private fun cmpOpt(a: String?, b: String?) = when {
    a == null || b == null -> (a != null).compareTo(b != null)
    else -> cmpCodePoints(a, b)
}

private fun cmpLists(a: List<String>, b: List<String>): Int {
    for (i in 0 until minOf(a.size, b.size)) cmpCodePoints(a[i], b[i]).let { if (it != 0) return it }
    return a.size.compareTo(b.size)
}

private fun firstNonZero(vararg c: Int) = c.firstOrNull { it != 0 } ?: 0

private fun <V> byId() = TreeMap<String, V>(CodePoints)

@Serializable
data class Gone(val id: String, val at: Long)

/** The `Set` of the format: what is there, and what was removed when. */
@Serializable
data class SyncSet<E>(val items: List<E> = emptyList(), val gone: List<Gone> = emptyList())

interface Entry<E : Entry<E>> {
    val id: String
    val at: Long
    fun withAt(at: Long): E
    /** Between two adds of one id in the same second, whether this one supplies the fields: the same answer on every device. */
    fun winsTie(o: E): Boolean
}

@Serializable
data class TrackEntry(
    override val id: String = "",
    override val at: Long = 0,
    val title: String = "",
    val artist: String = "",
    val duration: Double? = null,
    val album: String? = null,
    val art: String? = null,
) : Entry<TrackEntry> {
    override fun withAt(at: Long) = copy(at = at)
    override fun winsTie(o: TrackEntry): Boolean {
        val d = duration
        val od = o.duration
        // adding 0.0 turns -0.0 into 0.0, which compareTo would otherwise order apart
        val seconds = if (d != null && od != null) (d + 0.0).compareTo(od + 0.0) else (d != null).compareTo(od != null)
        return firstNonZero(cmpCodePoints(title, o.title), cmpCodePoints(artist, o.artist), cmpOpt(album, o.album), cmpOpt(art, o.art), seconds) > 0
    }
}

@Serializable
data class PlainEntry(override val id: String, override val at: Long) : Entry<PlainEntry> {
    override fun withAt(at: Long) = copy(at = at)
    override fun winsTie(o: PlainEntry) = false
}

@Serializable
data class ListEntry(
    override val id: String = "",
    override val at: Long = 0,
    val name: String = "",
    val pinned: Boolean = false,
    val cover: String? = null,
) : Entry<ListEntry> {
    override fun withAt(at: Long) = copy(at = at)
    override fun winsTie(o: ListEntry) = firstNonZero(cmpCodePoints(name, o.name), pinned.compareTo(o.pinned), cmpOpt(cover, o.cover)) > 0
}

@Serializable
data class ChannelEntry(override val id: String = "", override val at: Long = 0, val name: String = "", val avatar: String? = null) : Entry<ChannelEntry> {
    override fun withAt(at: Long) = copy(at = at)
    override fun winsTie(o: ChannelEntry) = firstNonZero(cmpCodePoints(name, o.name), cmpOpt(avatar, o.avatar)) > 0
}

/** A video. Its views and age are left out: they are of the day it was seen. */
@Serializable
data class ClipEntry(
    override val id: String = "",
    override val at: Long = 0,
    val title: String = "",
    val channel: String = "",
    @SerialName("channel_id") val channelId: String = "",
    val avatar: String? = null,
    /** Whole seconds, like `stopped` */
    val length: Long = 0,
    /** Where you stopped watching; only the history has it */
    val stopped: Long = 0,
    /** When you watched it, and whether it's a Short; only the history has them */
    @EncodeDefault(EncodeDefault.Mode.NEVER) val seen: Long = 0,
    @EncodeDefault(EncodeDefault.Mode.NEVER) val short: Boolean = false,
) : Entry<ClipEntry> {
    override fun withAt(at: Long) = copy(at = at)
    override fun winsTie(o: ClipEntry) = firstNonZero(
        stopped.compareTo(o.stopped), length.compareTo(o.length), cmpCodePoints(title, o.title), cmpCodePoints(channel, o.channel), cmpCodePoints(channelId, o.channelId), cmpOpt(avatar, o.avatar),
        seen.compareTo(o.seen), short.compareTo(o.short),
    ) > 0
}

/** What you chose on YouTube's side, but for the channels */
@Serializable
data class VideosDoc(
    val later: SyncSet<ClipEntry> = SyncSet(),
    val liked: SyncSet<ClipEntry> = SyncSet(),
    val disliked: SyncSet<PlainEntry> = SyncSet(),
    val hidden: SyncSet<PlainEntry> = SyncSet(),
    @SerialName("hidden_channels") val hiddenChannels: SyncSet<PlainEntry> = SyncSet(),
)

@Serializable
data class FeedbackDoc(
    val unliked: SyncSet<TrackEntry> = SyncSet(),
    val hidden: SyncSet<PlainEntry> = SyncSet(),
    val artists: SyncSet<PlainEntry> = SyncSet(),
    val genres: SyncSet<PlainEntry> = SyncSet(),
)

@Serializable
data class ListDoc<E>(
    @SerialName("order_at") val orderAt: Long = 0,
    val order: List<String> = emptyList(),
    val set: SyncSet<E> = SyncSet(),
)

private typealias Index = SyncSet<ListEntry>
private typealias Lists<E> = Map<String, ListDoc<E>>

enum class DocError {
    /** Written by a newer Sonavelt (`v` above 1): left alone */
    Unsupported,
    Malformed,
}

@Serializable
private class InSet<S>(val set: S)

/** The format version this build writes; a doc with a higher one is left alone. */
private const val FORMAT = 1
/** Tombstones only need to outlive the longest a device stays offline. */
private const val KEEP_GONE = 90 * 86400L
/** Past this, every doc goes out again, to heal relays that dropped some. */
private const val FULL_EVERY = 7 * 86400L

private val wireJson = Json { ignoreUnknownKeys = true; encodeDefaults = true }

private inline fun <reified T> wire(doc: T): String = buildJsonObject {
    put("v", JsonPrimitive(FORMAT))
    for ((k, v) in wireJson.encodeToJsonElement(doc) as JsonObject) put(k, v)
}.toString()

private fun satAdd(a: Long, b: Long) = if (a > Long.MAX_VALUE - b) Long.MAX_VALUE else a + b

/** Timestamps are unsigned on the desktop: a negative one is a malformed doc there too. */
private fun <E : Entry<E>> SyncSet<E>.valid() = items.all { it.at >= 0 } && gone.all { it.at >= 0 }

/** One value and when it was set; `at` is 0 until it first syncs. */
@Serializable
data class Stamped(val value: String = "", val at: Long = 0)

@Serializable
data class ProfileDoc(val name: Stamped = Stamped(), val picture: Stamped = Stamped())

@Serializable
data class Docs(
    var favorites: SyncSet<TrackEntry> = SyncSet(),
    var feedback: FeedbackDoc = FeedbackDoc(),
    var index: SyncSet<ListEntry> = SyncSet(),
    /** `playlist:<id>` documents by playlist id */
    var lists: Map<String, ListDoc<TrackEntry>> = emptyMap(),
    var profile: ProfileDoc = ProfileDoc(),
    /** Recently played; `at` is when a song last started */
    var recent: SyncSet<TrackEntry> = SyncSet(),
    var channels: SyncSet<ChannelEntry> = SyncSet(),
    var videos: VideosDoc = VideosDoc(),
    /** Videos you watched; `at` is when one was last started or went on */
    var watched: SyncSet<ClipEntry> = SyncSet(),
    /** Playlists of videos, and `video-playlist:<id>` documents */
    @SerialName("video_index") var videoIndex: SyncSet<ListEntry> = SyncSet(),
    @SerialName("video_lists") var videoLists: Map<String, ListDoc<ClipEntry>> = emptyMap(),
) {
    /** One document as it goes on the wire, without tombstones older than 90 days at `now`; null for an unknown name. */
    fun docJson(name: String, now: Long): String? = when (name) {
        "favorites" -> wire(InSet(pruned(favorites, now)))
        "feedback" -> feedback.let { f -> wire(FeedbackDoc(pruned(f.unliked, now), pruned(f.hidden, now), pruned(f.artists, now), pruned(f.genres, now))) }
        "playlists" -> wire(InSet(pruned(index, now)))
        "profile" -> wire(profile)
        "recent" -> wire(InSet(sorted(recent)))
        "channels" -> wire(InSet(pruned(channels, now)))
        "videos" -> videos.let { v -> wire(VideosDoc(pruned(v.later, now), pruned(v.liked, now), pruned(v.disliked, now), pruned(v.hidden, now), pruned(v.hiddenChannels, now))) }
        "watched" -> wire(InSet(sorted(watched)))
        "video-playlists" -> wire(InSet(pruned(videoIndex, now)))
        else -> when (name.substringBefore(':')) {
            "playlist" -> lists[name.substringAfter(':')]?.let { wire(ListDoc(it.orderAt, it.order, pruned(it.set, now))) }
            "video-playlist" -> videoLists[name.substringAfter(':')]?.let { wire(ListDoc(it.orderAt, it.order, pruned(it.set, now))) }
            else -> null
        }
    }

    /** Puts one document read from the relays in place of what this has for it; null when it could. */
    fun putDoc(name: String, json: String): DocError? {
        val doc = runCatching { Json.parseToJsonElement(json) }.getOrNull() as? JsonObject ?: return DocError.Malformed
        val v = (doc["v"] as? JsonPrimitive)?.takeIf { !it.isString }?.content?.toULongOrNull() ?: return DocError.Malformed
        if (v > FORMAT.toULong()) return DocError.Unsupported
        return runCatching {
            when (name) {
                "favorites" -> favorites = wireJson.decodeFromJsonElement<InSet<SyncSet<TrackEntry>>>(doc).set.also { require(it.valid()) }
                "feedback" -> feedback = wireJson.decodeFromJsonElement<FeedbackDoc>(doc).also { f ->
                    require(f.unliked.valid() && f.hidden.valid() && f.artists.valid() && f.genres.valid())
                }
                "playlists" -> index = wireJson.decodeFromJsonElement<InSet<SyncSet<ListEntry>>>(doc).set.also { require(it.valid()) }
                "profile" -> profile = wireJson.decodeFromJsonElement<ProfileDoc>(doc).also { require(it.name.at >= 0 && it.picture.at >= 0) }
                "recent" -> recent = wireJson.decodeFromJsonElement<InSet<SyncSet<TrackEntry>>>(doc).set.also { require(it.valid()) }
                "channels" -> channels = wireJson.decodeFromJsonElement<InSet<SyncSet<ChannelEntry>>>(doc).set.also { require(it.valid()) }
                "videos" -> videos = wireJson.decodeFromJsonElement<VideosDoc>(doc).also { v ->
                    require(v.later.valid() && v.liked.valid() && v.disliked.valid() && v.hidden.valid() && v.hiddenChannels.valid())
                }
                "watched" -> watched = wireJson.decodeFromJsonElement<InSet<SyncSet<ClipEntry>>>(doc).set.also { s -> require(s.valid() && s.items.all { it.length >= 0 && it.stopped >= 0 }) }
                "video-playlists" -> videoIndex = wireJson.decodeFromJsonElement<InSet<SyncSet<ListEntry>>>(doc).set.also { require(it.valid()) }
                else -> {
                    val id = name.substringAfter(':', "")
                    require(id.isNotEmpty())
                    when (name.substringBefore(':')) {
                        "playlist" -> lists = lists.with(id, wireJson.decodeFromJsonElement<ListDoc<TrackEntry>>(doc))
                        "video-playlist" -> videoLists = videoLists.with(id, wireJson.decodeFromJsonElement<ListDoc<ClipEntry>>(doc).also { l -> require(l.set.items.all { it.length >= 0 && it.stopped >= 0 }) })
                        else -> error("unknown")
                    }
                }
            }
            Unit
        }.fold({ null }, { DocError.Malformed })
    }
}

private fun <E : Entry<E>> Lists<E>.with(id: String, l: ListDoc<E>): Lists<E> {
    require(l.orderAt >= 0 && l.set.valid())
    return byId<ListDoc<E>>().also { it.putAll(this); it[id] = l }
}

private fun <E : Entry<E>> sorted(s: SyncSet<E>) = SyncSet(s.items.sortedWith(compareBy(CodePoints) { it.id }), s.gone.sortedWith(compareBy(CodePoints) { it.id }))

private fun <E : Entry<E>> pruned(s: SyncSet<E>, now: Long) = sorted(s).let { it.copy(gone = it.gone.filter { g -> satAdd(g.at, KEEP_GONE) >= now }) }

/** A time after `t` for something this device saw at `t`, so its own change wins even when its clock is behind. */
private fun after(now: Long, t: Long) = maxOf(now, satAdd(t, 1))

/** Files on this phone, and anything else that isn't a video or a station (pictures): never sent, kept in place. */
private fun isLocal(key: String) = !key.startsWith("y:") && !key.startsWith("r:")

private fun entryOf(t: Track, id: String) = TrackEntry(id, 0, t.title, t.artist, t.duration, t.album, t.art)

private fun track(e: TrackEntry, key: String): Track? =
    if (isLocal(key)) null else Track(e.title, e.artist, key, e.duration, e.art, e.album)

/** A playlist entry's track key: its id without the ` #n` of a repeat. */
private fun base(id: String): String {
    val i = id.lastIndexOf(" #")
    if (i < 0) return id
    val n = id.substring(i + 2).toUIntOrNull()
    return if (n != null && n >= 2u) id.substring(0, i) else id
}

private fun trackSet(tracks: List<Track>): SyncSet<TrackEntry> {
    val seen = HashSet<String>()
    return SyncSet(tracks.filter { !isLocal(it.key) && seen.add(it.key) }.map { entryOf(it, it.key) })
}

private fun plainSet(ids: List<String>): SyncSet<PlainEntry> {
    val seen = HashSet<String>()
    return SyncSet(ids.filter { seen.add(it) }.map { PlainEntry(it, 0) })
}

private fun clipSet(clips: List<Clip>, places: Boolean) = SyncSet(
    clips.distinctBy { it.id }.map { ClipEntry(it.id, 0, it.title, it.channel, it.channelId, it.avatar, Math.round(it.length), if (places) Math.round(it.stopped) else 0, if (places) it.seen else 0, places && it.short) },
)

private fun clip(e: ClipEntry) = Clip(e.id, e.title, e.channel, e.channelId, e.avatar, length = e.length.toDouble(), stopped = e.stopped.toDouble(), seen = e.seen, short = e.short)

/** 16 random lowercase hex characters. */
fun newPlaylistId(): String = ByteArray(8).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }

/** The library as documents, with no times decided yet. Gives every playlist an id, taking back from `snapshot`
 *  ids the library lost. */
fun view(lib: Library, snapshot: Docs): Docs {
    val used = HashSet<String>()
    val ids = TreeMap<String, String>()
    for (name in lib.playlists.keys) {
        val old = lib.playlistIds[name]?.takeIf { it !in used }
        val id = old
            ?: snapshot.index.items.firstOrNull { it.name == name && it.id !in used && it.id !in lib.playlistIds.values }?.id
            ?: newPlaylistId()
        used += id
        ids[name] = id
    }
    lib.playlistIds = ids

    val fb = lib.feedback
    val feedback = FeedbackDoc(trackSet(fb.unliked), plainSet(fb.hidden.filter { !isLocal(it) }), plainSet(fb.hiddenArtists), plainSet(fb.hiddenGenres))
    val index = mutableListOf<ListEntry>()
    val lists = byId<ListDoc<TrackEntry>>()
    for ((name, tracks) in lib.playlists) {
        val pid = ids.getValue(name)
        index += ListEntry(pid, 0, name, name in lib.pinned, lib.covers[name])
        val repeats = HashMap<String, Int>()
        val order = mutableListOf<String>()
        val items = mutableListOf<TrackEntry>()
        for (t in tracks.filter { !isLocal(it.key) }) {
            val n = repeats.merge(t.key, 1, Int::plus)!!
            val id = if (n == 1) t.key else "${t.key} #$n"
            order += id
            items += entryOf(t, id)
        }
        lists[pid] = ListDoc(0, order, SyncSet(items))
    }
    val videoLists = byId<ListDoc<ClipEntry>>()
    for (l in lib.videoLists) videoLists[l.id] = clipSet(l.clips, false).let { set -> ListDoc(0, set.items.map { it.id }, set) }
    return Docs(trackSet(lib.favorites), feedback, SyncSet(index), lists, ProfileDoc(Stamped(lib.profile.name), Stamped(lib.profile.picture)), trackSet(lib.recent),
        SyncSet(lib.channels.distinctBy { it.id }.map { ChannelEntry(it.id, 0, it.name, it.avatar) }),
        VideosDoc(clipSet(lib.watchLater, false), clipSet(lib.liked, false), plainSet(lib.disliked), plainSet(fb.hiddenVideos), plainSet(fb.hiddenChannels)),
        clipSet(lib.watched, true),
        SyncSet(lib.videoLists.map { ListEntry(it.id, 0, it.name) }), videoLists)
}

private fun <E : Entry<E>> diffSet(view: SyncSet<E>, snap: SyncSet<E>, now: Long, changed: (E, E) -> Boolean = { _, _ -> false }, eff: (E) -> Long = { it.at }): SyncSet<E> {
    val old = snap.items.associateBy { it.id }
    val wasGone = snap.gone.associate { it.id to it.at }
    val seen = HashSet<String>()
    val items = view.items.filter { seen.add(it.id) }.map { e ->
        val s = old[e.id]
        e.withAt(
            when {
                s == null -> maxOf(now, wasGone[e.id] ?: 0)
                changed(e, s) -> after(now, s.at)
                else -> s.at
            },
        )
    }
    val gone = snap.items.filter { it.id !in seen }.map { Gone(it.id, after(now, eff(it))) } +
        snap.gone.filter { it.id !in seen && it.id !in old && satAdd(it.at, KEEP_GONE) >= now }
    return sorted(SyncSet(items, gone))
}

private fun <E : Entry<E>> newestAdd(l: ListDoc<E>) = l.set.items.maxOfOrNull { it.at } ?: 0

/** When a playlist was last added to: songs added after it was deleted bring it back. */
private fun <E : Entry<E>> effective(e: ListEntry, lists: Lists<E>) = maxOf(e.at, lists[e.id]?.let { newestAdd(it) } ?: 0)

private fun stamp(view: Stamped, snap: Stamped, now: Long) = if (view.value == snap.value) snap else Stamped(view.value, after(now, snap.at))

private fun latest(a: Stamped, b: Stamped) = if (firstNonZero(a.at.compareTo(b.at), cmpCodePoints(a.value, b.value)) >= 0) a else b

private val NEWEST_FIRST = Comparator<Pair<Long, String>> { a, b -> firstNonZero(b.first.compareTo(a.first), cmpCodePoints(a.second, b.second)) }

/** The newest plays and the newest removals, as many as the history keeps. */
private fun <E : Entry<E>> capped(s: SyncSet<E>, most: Int) =
    sorted(SyncSet(s.items.sortedWith(compareBy(NEWEST_FIRST) { it.at to it.id }).take(most), s.gone.sortedWith(compareBy(NEWEST_FIRST) { it.at to it.id }).take(most)))

/** The history with times. It is a list, newest first, without times of its own: a song above one played later than
 *  it was itself was played again, and so was one that `wentOn`. A removal takes back only the plays seen here, so a
 *  later one elsewhere stays. */
private fun <E : Entry<E>> diffRecent(view: SyncSet<E>, snap: SyncSet<E>, now: Long, most: Int, wentOn: (E, E) -> Boolean = { _, _ -> false }): SyncSet<E> {
    val old = snap.items.associateBy { it.id }
    val wasGone = snap.gone.associate { it.id to it.at }
    // from before history synced: when is unknown, so by rank, under every play since and between another device's
    val first = old.isEmpty() && wasGone.isEmpty()
    var last = 0L
    val items = view.items.withIndex().reversed().map { (i, e) ->
        val was = old[e.id]
        val at = when {
            first -> maxOf(most - i, 1).toLong()
            was != null && was.at >= last && !wentOn(e, was) -> was.at
            else -> maxOf(maxOf(now - i, 0), satAdd(maxOf(last, was?.at ?: 0), 1), wasGone[e.id] ?: 0)
        }
        last = maxOf(last, at)
        e.withAt(at)
    }
    val here = view.items.map { it.id }.toSet()
    val gone = snap.items.map { Gone(it.id, satAdd(it.at, 1)) } + snap.gone.filter { it.id !in old }
    return capped(SyncSet(items, gone.filter { it.id !in here }), most)
}

/** Playlists and what's in them, with times. */
private fun <E : Entry<E>> diffLists(view: Pair<Index, Lists<E>>, snapshot: Pair<Index, Lists<E>>, now: Long): Pair<Index, Lists<E>> {
    val index = diffSet(view.first, snapshot.first, now, { v, s -> v.name != s.name || v.pinned != s.pinned || v.cover != s.cover }) { effective(it, snapshot.second) }
    val lists = byId<ListDoc<E>>()
    for ((pid, v) in view.second) {
        // an empty playlist whose doc never arrived must not publish an empty doc over the real one
        if (v.order.isEmpty() && v.set.items.isEmpty() && pid !in snapshot.second) continue
        val old = snapshot.second[pid] ?: ListDoc()
        val orderAt = if (v.order == old.order) old.orderAt else after(now, old.orderAt)
        lists[pid] = ListDoc(orderAt, v.order, diffSet(v.set, old.set, now))
    }
    // a deleted or folded playlist keeps its songs as they were while the index remembers it
    val known = index.items.map { it.id }.toSet() + index.gone.map { it.id }
    for ((pid, old) in snapshot.second) if (pid !in view.second && pid in known) lists[pid] = old.copy(set = pruned(old.set, now))
    return index to lists
}

/** The view with times: unchanged ids keep the snapshot's, new ones get `now`, missing ones are tombstoned at `now`. */
fun diff(view: Docs, snapshot: Docs, now: Long): Docs {
    val (index, lists) = diffLists(view.index to view.lists, snapshot.index to snapshot.lists, now)
    val (videoIndex, videoLists) = diffLists(view.videoIndex to view.videoLists, snapshot.videoIndex to snapshot.videoLists, now)
    val v = view.feedback
    val s = snapshot.feedback
    return Docs(
        diffSet(view.favorites, snapshot.favorites, now),
        FeedbackDoc(diffSet(v.unliked, s.unliked, now), diffSet(v.hidden, s.hidden, now), diffSet(v.artists, s.artists, now), diffSet(v.genres, s.genres, now)),
        index,
        lists,
        ProfileDoc(stamp(view.profile.name, snapshot.profile.name, now), stamp(view.profile.picture, snapshot.profile.picture, now)),
        diffRecent(view.recent, snapshot.recent, now, RECENT),
        diffSet(view.channels, snapshot.channels, now),
        view.videos.let { a ->
            val b = snapshot.videos
            VideosDoc(diffSet(a.later, b.later, now), diffSet(a.liked, b.liked, now), diffSet(a.disliked, b.disliked, now), diffSet(a.hidden, b.hidden, now), diffSet(a.hiddenChannels, b.hiddenChannels, now))
        },
        diffRecent(view.watched, snapshot.watched, now, WATCHED) { a, b -> a.stopped != b.stopped || a.seen != b.seen },
        videoIndex,
        videoLists,
    )
}

private fun <E : Entry<E>> newer(e: E, than: E) = e.at > than.at || e.at == than.at && e.winsTie(than)

/** Per id the latest add and the latest removal; the id is present when its add (as `eff` counts it) is not older. */
private fun <E : Entry<E>> mergeSet(a: SyncSet<E>, b: SyncSet<E>, eff: (E) -> Long = { it.at }): SyncSet<E> {
    val adds = byId<E>()
    for (e in a.items + b.items) {
        val best = adds.getOrPut(e.id) { e }
        if (newer(e, best)) adds[e.id] = e
    }
    val gone = byId<Long>()
    for (g in a.gone + b.gone) gone[g.id] = maxOf(gone[g.id] ?: 0, g.at)
    val items = adds.values.filter { e -> gone[e.id].let { it == null || eff(e) >= it } }
    val removed = gone.filter { (id, at) -> adds[id].let { it == null || eff(it) < at } }.map { (id, at) -> Gone(id, at) }
    return SyncSet(items, removed)
}

/** The order of the side that changed it last, then what only the other side has, in its order. */
private fun <E : Entry<E>> mergeList(a: ListDoc<E>, b: ListDoc<E>): ListDoc<E> {
    val set = mergeSet(a.set, b.set)
    val aFirst = a.orderAt > b.orderAt || a.orderAt == b.orderAt && cmpLists(a.order, b.order) >= 0
    val (first, second) = if (aFirst) a to b else b to a
    val present = set.items.map { it.id }.toSet()
    val placed = HashSet<String>()
    val order = (first.order + second.order).filter { it in present && placed.add(it) }.toMutableList()
    // entries no order mentions (a doc from a faulty writer) go last
    set.items.filter { it.id !in placed }.forEach { order += it.id }
    return ListDoc(maxOf(a.orderAt, b.orderAt), order, set)
}

/** Live playlists with one name become the one with the smallest id: the others hand over their songs and end. */
private fun <E : Entry<E>> fold(index: Index, lists: MutableMap<String, ListDoc<E>>): Index {
    val winners = HashMap<String, String>()
    val losers = mutableListOf<Pair<ListEntry, String>>()
    for (e in index.items) {
        val w = winners[e.name]
        if (w != null) losers += e to w else winners[e.name] = e.id
    }
    val gone = index.gone.toMutableList()
    for ((loser, winner) in losers) {
        // past its newest song too, so those songs don't bring it back on the next merge
        val at = effective(loser, lists) + 1
        lists[loser.id]?.let { from -> lists[winner] = mergeList(lists[winner] ?: ListDoc(), from) }
        gone += Gone(loser.id, at)
    }
    val ended = losers.map { it.first.id }.toSet()
    return SyncSet(index.items.filter { it.id !in ended }, gone.sortedWith(compareBy(CodePoints) { it.id }))
}

private fun <E : Entry<E>> mergeLists(a: Pair<Index, Lists<E>>, b: Pair<Index, Lists<E>>): Pair<Index, Lists<E>> {
    val lists = byId<ListDoc<E>>()
    for (pid in a.second.keys + b.second.keys) lists[pid] = mergeList(a.second[pid] ?: ListDoc(), b.second[pid] ?: ListDoc())
    return fold(mergeSet(a.first, b.first) { effective(it, lists) }, lists) to lists
}

/** Both sides' changes together; the same result whichever side is `a`. */
fun merge(a: Docs, b: Docs): Docs {
    val (index, lists) = mergeLists(a.index to a.lists, b.index to b.lists)
    val (videoIndex, videoLists) = mergeLists(a.videoIndex to a.videoLists, b.videoIndex to b.videoLists)
    val fa = a.feedback
    val fb = b.feedback
    return Docs(
        mergeSet(a.favorites, b.favorites),
        FeedbackDoc(mergeSet(fa.unliked, fb.unliked), mergeSet(fa.hidden, fb.hidden), mergeSet(fa.artists, fb.artists), mergeSet(fa.genres, fb.genres)),
        index,
        lists,
        ProfileDoc(latest(a.profile.name, b.profile.name), latest(a.profile.picture, b.profile.picture)),
        capped(mergeSet(a.recent, b.recent), RECENT),
        mergeSet(a.channels, b.channels),
        a.videos.let { x ->
            val y = b.videos
            VideosDoc(mergeSet(x.later, y.later), mergeSet(x.liked, y.liked), mergeSet(x.disliked, y.disliked), mergeSet(x.hidden, y.hidden), mergeSet(x.hiddenChannels, y.hiddenChannels))
        },
        capped(mergeSet(a.watched, b.watched), WATCHED),
        videoIndex,
        videoLists,
    )
}

/** `old` rewritten to the merged entries: kept ones stay in place, new ones join (newest first at the front, or
 *  oldest first at the end), and what isn't synced (`local`) goes back to its index. */
private fun <T, E : Entry<E>> rebuild(old: List<T>, key: (T) -> String, merged: List<E>, make: (E) -> T?, front: Boolean, local: (String) -> Boolean): List<T> {
    val present = merged.map { it.id }.toSet()
    val seen = HashSet<String>()
    val kept = old.filter { key(it).let { k -> k in present && seen.add(k) } }
    val new = merged.filter { it.id !in seen }.sortedWith { x, y -> firstNonZero(x.at.compareTo(y.at), cmpCodePoints(x.id, y.id)) }
    val out = (if (front) new.reversed().mapNotNull(make) + kept else kept + new.mapNotNull(make)).toMutableList()
    for ((i, t) in old.withIndex()) if (local(key(t))) out.add(minOf(i, out.size), t)
    return out
}

private fun <T> MutableList<T>.setAll(xs: List<T>) {
    clear()
    addAll(xs)
}

/** Writes the merged documents into the library, keeping its local files where they were. */
fun apply(merged: Docs, lib: Library) {
    val whole = { e: TrackEntry -> track(e, e.id) }
    val plain = { e: PlainEntry -> e.id }
    val name = { s: String -> s }
    // Artist and genre names are synced even when they start with "l:".
    val never = { _: String -> false }
    lib.favorites.setAll(rebuild(lib.favorites, Track::key, merged.favorites.items, whole, true, ::isLocal))
    val fb = lib.feedback
    val m = merged.feedback
    fb.unliked.setAll(rebuild(fb.unliked, Track::key, m.unliked.items, whole, false, ::isLocal))
    fb.hidden.setAll(rebuild(fb.hidden, name, m.hidden.items, plain, false, ::isLocal))
    fb.hiddenArtists.setAll(rebuild(fb.hiddenArtists, name, m.artists.items, plain, false, never))
    fb.hiddenGenres.setAll(rebuild(fb.hiddenGenres, name, m.genres.items, plain, false, never))

    val recent = merged.recent.items.sortedWith(compareBy(NEWEST_FIRST) { it.at to it.id }).mapNotNull(whole).toMutableList()
    for ((i, t) in lib.recent.withIndex()) if (isLocal(t.key)) recent.add(minOf(i, recent.size), t)
    // the saved place belongs to the last song played here
    if (recent.firstOrNull()?.key != lib.recent.firstOrNull()?.key) lib.resume = 0.0
    lib.recent.setAll(recent)

    lib.profile = Profile(merged.profile.name.value, merged.profile.picture.value)
    applyVideos(merged, lib)

    val live = merged.index.items.map { it.id }.toSet()
    val names = lib.playlistIds.entries.associate { (n, id) -> id to n }
    val playlists = TreeMap<String, MutableList<Track>>()
    val pinned = mutableSetOf<String>()
    val covers = mutableMapOf<String, String>()
    val ids = TreeMap<String, String>()
    for (e in merged.index.items) {
        // a playlist from another device with the name of one of ours that ended (folded) takes its local files
        val ended = e.name.takeIf { lib.playlistIds[e.name].let { it == null || it !in live } }
        val old = (names[e.id] ?: ended)?.let { lib.playlists[it] }.orEmpty()
        val tracks = merged.lists[e.id]?.let { l ->
            val byId = l.set.items.associateBy { it.id }
            l.order.mapNotNull { id -> byId[id]?.let { track(it, base(id)) } }
        }.orEmpty().toMutableList()
        for ((i, t) in old.withIndex()) if (isLocal(t.key)) tracks.add(minOf(i, tracks.size), t)
        playlists[e.name] = tracks
        if (e.pinned) pinned += e.name
        e.cover?.let { covers[e.name] = it }
        ids[e.name] = e.id
    }
    lib.playlists = playlists
    lib.pinned = pinned
    lib.covers.clear()
    lib.covers.putAll(covers)
    lib.playlistIds = ids
}

private fun applyVideos(merged: Docs, lib: Library) {
    val plain = { e: PlainEntry -> e.id }
    val itself = { s: String -> s }
    val never = { _: String -> false }
    val m = merged.videos
    val fb = lib.feedback
    lib.channels.setAll(rebuild(lib.channels, Channel::id, merged.channels.items, { Channel(it.id, it.name, it.avatar) }, true, never))
    lib.watchLater.setAll(rebuild(lib.watchLater, Clip::id, m.later.items, ::clip, true, never))
    lib.liked.setAll(rebuild(lib.liked, Clip::id, m.liked.items, ::clip, true, never))
    lib.disliked.setAll(rebuild(lib.disliked, itself, m.disliked.items, plain, true, never))
    fb.hiddenVideos.setAll(rebuild(fb.hiddenVideos, itself, m.hidden.items, plain, true, never))
    fb.hiddenChannels.setAll(rebuild(fb.hiddenChannels, itself, m.hiddenChannels.items, plain, true, never))

    val names = merged.videoIndex.items.associate { it.id to it.name }
    lib.videoLists.setAll(rebuild(lib.videoLists, VideoList::id, merged.videoIndex.items, { VideoList(it.id) }, true, never).map { l ->
        val here = l.clips.associateBy { it.id }
        val doc = merged.videoLists[l.id] ?: ListDoc()
        val by = doc.set.items.associateBy { it.id }
        // what this device knows of a video says more, once it knows its name
        VideoList(l.id, names[l.id].orEmpty(), doc.order.mapNotNull { id -> here[id]?.takeIf { it.title.isNotEmpty() } ?: by[id]?.let(::clip) })
    })

    val own = lib.watched.associateBy { it.id }
    lib.watched.setAll(merged.watched.items.sortedWith(compareBy(NEWEST_FIRST) { it.at to it.id }).map { e ->
        // what this device knows of it says more; the place only when it's another
        own[e.id]?.let { c ->
            c.copy(
                stopped = if (Math.round(c.stopped) == e.stopped) c.stopped else e.stopped.toDouble(), length = if (c.length > 0) c.length else e.length.toDouble(),
                seen = if (e.seen > 0) e.seen else c.seen, short = c.short || e.short,
            )
        } ?: clip(e)
    })
}

/** Per list (liked songs, liked videos, channels, then each playlist): how many `local` newly removes, and how many the snapshot had. */
private fun losses(snapshot: Docs, local: Docs): List<Pair<Int, Int>> {
    fun <E : Entry<E>> newlyGone(had: SyncSet<E>, now: SyncSet<E>): Int {
        val ids = had.items.map { it.id }.toSet()
        return now.gone.count { it.id in ids }
    }
    val out = mutableListOf(
        newlyGone(snapshot.favorites, local.favorites) to snapshot.favorites.items.size,
        newlyGone(snapshot.videos.liked, local.videos.liked) to snapshot.videos.liked.items.size,
        newlyGone(snapshot.channels, local.channels) to snapshot.channels.items.size,
    )
    fun <E : Entry<E>> ofLists(had: Pair<Index, Lists<E>>, now: Pair<Index, Lists<E>>) {
        val live = had.first.items.map { it.id }.toSet()
        val deleted = now.first.gone.map { it.id }.filter { it in live }.toSet()
        for ((pid, l) in had.second) out += (if (pid in deleted) l.set.items.size else now.second[pid]?.let { newlyGone(l.set, it.set) } ?: 0) to l.set.items.size
    }
    ofLists(snapshot.index to snapshot.lists, local.index to local.lists)
    ofLists(snapshot.videoIndex to snapshot.videoLists, local.videoIndex to local.videoLists)
    return out
}

/** What this sync would remove from every device: from what you liked, your channels and playlists, and all of a deleted playlist. */
fun removals(snapshot: Docs, local: Docs) = losses(snapshot, local).sumOf { it.first }

/** Whether to ask before publishing: more than 20 removals, or more than half of a list of at least 10. */
fun needsConfirm(snapshot: Docs, local: Docs): Boolean {
    val losses = losses(snapshot, local)
    return losses.sumOf { it.first } > 20 || losses.any { (lost, had) -> had >= 10 && lost * 2 > had }
}

/** Changes when anything sync carries changes, so a sync can follow an edit. The same across launches. */
fun fingerprint(lib: Library): Long {
    val bytes = ByteArrayOutputStream()
    val out = DataOutputStream(bytes)
    fun str(s: String?) {
        out.writeBoolean(s != null)
        if (s != null) s.toByteArray().let { out.writeInt(it.size); out.write(it) }
    }
    fun strs(xs: Collection<String>) {
        out.writeInt(xs.size)
        xs.forEach(::str)
    }
    fun tracks(list: List<Track>) {
        out.writeInt(list.size)
        for (t in list) {
            str(t.key); str(t.title); str(t.artist)
            out.writeBoolean(t.duration != null)
            out.writeLong(t.duration?.toRawBits() ?: 0)
            str(t.album); str(t.art)
        }
    }
    tracks(lib.favorites)
    tracks(lib.recent)
    out.writeInt(lib.playlists.size)
    for ((name, list) in lib.playlists) {
        str(name)
        tracks(list)
    }
    strs(lib.pinned.sortedWith(CodePoints))
    // sorted: apply rebuilds covers in another order without changing them
    lib.covers.entries.sortedWith(compareBy(CodePoints) { it.key }).let { c -> out.writeInt(c.size); c.forEach { str(it.key); str(it.value) } }
    val fb = lib.feedback
    tracks(fb.unliked)
    strs(fb.hidden); strs(fb.hiddenArtists); strs(fb.hiddenGenres)
    str(lib.profile.name); str(lib.profile.picture)
    // where a video stopped is left out: it changes all along, and goes with a pause or the next sync
    for (clips in listOf(lib.watched, lib.watchLater, lib.liked)) strs(clips.map { it.id })
    for (l in lib.videoLists) { str(l.id); str(l.name); strs(l.clips.flatMap { listOf(it.id, it.title) }) }
    strs(lib.channels.flatMap { listOf(it.id, it.name, it.avatar.orEmpty()) })
    strs(lib.disliked); strs(fb.hiddenVideos); strs(fb.hiddenChannels)
    out.flush()
    return ByteBuffer.wrap(MessageDigest.getInstance("SHA-256").digest(bytes.toByteArray())).long
}

/** What Home's picks are made from, to tell whether a sync brought enough for new ones. */
class SyncTaste(lib: Library) {
    private val chosen = lib.feedback.let { fb ->
        val lists = listOf(lib.favorites, fb.unliked) + lib.playlists.values
        listOf(lists.map { l -> l.map { it.key } }, fb.hidden.toList(), fb.hiddenArtists.toList(), fb.hiddenGenres.toList())
    }
    private val played = lib.recent.map { it.key }.toSet()

    /** A like, a playlist or a block counts at once. Plays need a handful, or every song on another device would
     *  change the page under you, unless you `asked` for the sync. */
    fun wantsNewPicks(now: SyncTaste, asked: Boolean) = chosen != now.chosen || (now.played - played).size >= if (asked) 1 else 5
}

/** What one sync decided. */
sealed class Cycle {
    /** Merged into the library and the snapshot; these docs go to the relays. */
    data class Done(val publish: List<String>) : Cycle()
    /** This many songs would go from every device: ask first. Nothing has changed. */
    data class Confirm(val n: Int) : Cycle()
}

/** What this device keeps to sync: the key, the relays and the last agreed state. Never part of the library or its backups. */
@Serializable
data class SyncState(
    var nsec: String = "",
    var relays: List<String> = emptyList(),
    var snapshot: Docs = Docs(),
    @SerialName("last_sync") var lastSync: Long = 0,
    @SerialName("last_full") var lastFull: Long = 0,
    var unsupported: Boolean = false,
) {
    // the key must never reach a log
    override fun toString() = "SyncState(nsec=<redacted>, relays=$relays, snapshot=$snapshot, lastSync=$lastSync, lastFull=$lastFull, unsupported=$unsupported)"

    /** The text of `sync.json`, made on the thread that owns the state and written on another. */
    fun encode(): String = stateJson.encodeToString(this)

    /** The link another device pastes to join: `sonavelt-sync:<nsec>?relay=<url>&relay=<url>`. */
    fun pairUri(): String = buildString {
        append("sonavelt-sync:").append(nsec)
        relays.forEachIndexed { i, r -> append(if (i == 0) '?' else '&').append("relay=").append(pctEncode(r)) }
    }

    companion object {
        private val stateJson = Json { ignoreUnknownKeys = true; encodeDefaults = true }

        /** Null when there is no state file (sync is off) or it can't be read: that one is moved aside, since it holds this device's only copy of the key. */
        fun load(file: File): SyncState? = runCatching { stateJson.decodeFromString<SyncState>(file.readText()) }.onFailure { if (file.exists()) setAside(file) }.getOrNull()?.also { st ->
            st.snapshot.lists = byId<ListDoc<TrackEntry>>().apply { putAll(st.snapshot.lists) }
            st.snapshot.videoLists = byId<ListDoc<ClipEntry>>().apply { putAll(st.snapshot.videoLists) }
        }

        private fun setAside(file: File) {
            val free = generateSequence(1) { it + 1 }.map { File(file.parentFile, if (it == 1) "sync.unreadable.json" else "sync.unreadable-$it.json") }.first { !it.exists() }
            file.renameTo(free)
        }

        fun save(file: File, text: String): Result<Unit> = runCatching { writeAtomic(file, text) }

        /** A missing file is fine: sync is off either way. */
        fun forget(file: File): Result<Unit> = runCatching { if (!file.delete() && file.exists()) throw IOException("Couldn't remove ${file.name}") }
    }
}

private fun pctEncode(s: String) = buildString {
    for (c in s) if (c in ":/?&=#% ") append("%%%02X".format(c.code)) else append(c)
}

internal fun pctDecode(s: String): String {
    val b = s.toByteArray()
    val out = ByteArrayOutputStream(b.size)
    val hex = { x: Byte -> x.toInt().toChar().digitToIntOrNull(16)?.takeIf { x in 0..127 } }
    var i = 0
    while (i < b.size) {
        val hi = if (b[i] == '%'.code.toByte() && i + 2 < b.size) hex(b[i + 1]) else null
        val lo = if (hi != null) hex(b[i + 2]) else null
        if (hi != null && lo != null) {
            out.write(hi * 16 + lo)
            i += 3
        } else {
            out.write(b[i].toInt())
            i += 1
        }
    }
    return out.toByteArray().toString(Charsets.UTF_8)
}

const val NOT_A_SYNC_LINK = "That isn't a Sonavelt sync link"

/** A pairing link or a bare `nsec1...` into the key and the relays to use (the defaults when none are given); null when it is neither. */
fun parsePair(text: String): Pair<String, List<String>>? {
    val s = text.trim()
    val rest = s.removePrefix("sonavelt-sync:")
    val key = rest.substringBefore('?')
    val query = if ('?' in rest) rest.substringAfter('?') else ""
    val nsec = key.trim()
    Nostr.Identity.fromNsec(nsec) ?: return null
    val relays = mutableListOf<String>()
    for (part in query.split('&')) if (part.startsWith("relay=")) addRelay(relays, pctDecode(part.removePrefix("relay=")).trim())
    return nsec to relays.ifEmpty { Nostr.DEFAULT_RELAYS }
}

/** Relay addresses typed one per line: the `wss://` ones, each once, at most 8. */
fun relayLines(text: String): List<String> {
    val relays = mutableListOf<String>()
    for (line in text.split('\n')) addRelay(relays, line.trim())
    return relays
}

private fun addRelay(relays: MutableList<String>, url: String) {
    // as the desktop counts: bytes, and any whitespace or control character
    val clean = url.toByteArray().size <= 256 && url.none { it.isWhitespace() || it.isISOControl() }
    if (relays.size < 8 && clean && url.startsWith("wss://") && url.length > "wss://".length && url !in relays) relays += url
}

/** Whether a sync at `now` sends every doc, not only the ones the relays lack. */
fun fullDue(st: SyncState, now: Long) = now - st.lastFull > FULL_EVERY

/** Songs this device added since its last sync that another removed at or after the time they were stamped (this clock is
 *  behind): stamped just after that removal, so the re-add wins as it would with a clock that agrees. */
private fun <E : Entry<E>> bump(local: SyncSet<E>, snap: SyncSet<E>?, theirs: SyncSet<E>?): SyncSet<E> {
    if (theirs == null || theirs.gone.isEmpty()) return local
    val old = snap?.items.orEmpty().mapTo(HashSet()) { it.id }
    val gone = theirs.gone.associate { it.id to it.at }
    return local.copy(items = local.items.map { e -> gone[e.id]?.takeIf { e.id !in old && it >= e.at }?.let { e.withAt(satAdd(it, 1)) } ?: e })
}

private fun <E : Entry<E>> bumpLists(local: Lists<E>, snap: Lists<E>, theirs: Lists<E>): Lists<E> =
    byId<ListDoc<E>>().apply { for ((id, l) in local) put(id, l.copy(set = bump(l.set, snap[id]?.set, theirs[id]?.set))) }

// the histories keep their own rule: their first-sync times are ranks, not clock readings
private fun bumpReadds(l: Docs, s: Docs, t: Docs) {
    l.favorites = bump(l.favorites, s.favorites, t.favorites)
    l.index = bump(l.index, s.index, t.index)
    l.feedback = FeedbackDoc(
        bump(l.feedback.unliked, s.feedback.unliked, t.feedback.unliked), bump(l.feedback.hidden, s.feedback.hidden, t.feedback.hidden),
        bump(l.feedback.artists, s.feedback.artists, t.feedback.artists), bump(l.feedback.genres, s.feedback.genres, t.feedback.genres),
    )
    l.lists = bumpLists(l.lists, s.lists, t.lists)
    l.channels = bump(l.channels, s.channels, t.channels)
    l.videos = VideosDoc(
        bump(l.videos.later, s.videos.later, t.videos.later), bump(l.videos.liked, s.videos.liked, t.videos.liked),
        bump(l.videos.disliked, s.videos.disliked, t.videos.disliked), bump(l.videos.hidden, s.videos.hidden, t.videos.hidden),
        bump(l.videos.hiddenChannels, s.videos.hiddenChannels, t.videos.hiddenChannels),
    )
    l.videoIndex = bump(l.videoIndex, s.videoIndex, t.videoIndex)
    l.videoLists = bumpLists(l.videoLists, s.videoLists, t.videoLists)
}

/** The library's changes since the last sync, merged with `remote` (json by doc name) against the current library, so
 *  an edit made during the fetch survives. On `Done` the library and snapshot hold the merge, and `publish` names the
 *  docs the relays don't have as merged. A remote doc this build can't read is left out of both, so a newer
 *  Sonavelt's doc is never written over. */
fun cycle(lib: Library, st: SyncState, remote: Map<String, String>, now: Long, confirmed: Boolean): Cycle {
    if (lib.loadFailed) return Cycle.Done(emptyList())
    val theirs = Docs()
    val held = HashSet<String>()
    var unsupported = false
    for ((name, json) in remote) {
        val err = theirs.putDoc(name, json) ?: continue
        unsupported = unsupported || err == DocError.Unsupported
        held += name
    }
    // An unreadable index hides its list docs. Publishing ours could overwrite a newer version.
    val listsHeld = "playlists" in held
    if (listsHeld) theirs.lists = emptyMap()
    val videoListsHeld = "video-playlists" in held
    if (videoListsHeld) theirs.videoLists = emptyMap()
    val ids = lib.playlistIds
    val local = diff(view(lib, st.snapshot), st.snapshot, now)
    bumpReadds(local, st.snapshot, theirs)
    // a device that joins takes the profile that is already there; its own only fills what that one lacks
    fun joining(was: Stamped, mine: Stamped, there: Stamped) = if (was.at == 0L && there.value.isNotEmpty()) Stamped() else mine
    val was = st.snapshot.profile
    local.profile = local.profile.let { ProfileDoc(joining(was.name, it.name, theirs.profile.name), joining(was.picture, it.picture, theirs.profile.picture)) }
    if (!confirmed && needsConfirm(st.snapshot, local)) {
        lib.playlistIds = ids
        return Cycle.Confirm(removals(st.snapshot, local))
    }
    val merged = merge(local, theirs)
    apply(merged, lib)
    // not agreed with anyone yet: still this device's change once the profile can be read
    if ("profile" in held) merged.profile = was
    val full = fullDue(st, now)
    val names = listOf("favorites", "feedback", "playlists") + listOf("profile").filter { merged.profile != ProfileDoc() } +
        listOf("recent").filter { merged.recent != SyncSet<TrackEntry>() } +
        // like the history: nothing goes out for a side of the app you don't use
        listOf("channels").filter { merged.channels != SyncSet<ChannelEntry>() } + listOf("videos").filter { merged.videos != VideosDoc() } +
        listOf("watched").filter { merged.watched != SyncSet<ClipEntry>() } + listOf("video-playlists").filter { merged.videoIndex != Index() } +
        merged.lists.keys.map { "playlist:$it" } + merged.videoLists.keys.map { "video-playlist:$it" }
    // compared as this build writes both, so field order or an unknown field on the relay doesn't count as a change
    fun stale(name: String) = full || merged.docJson(name, now) != (if (name in remote) theirs.docJson(name, now) else null)
    fun hidden(name: String) = listsHeld && name.startsWith("playlist:") || videoListsHeld && name.startsWith("video-playlist:")
    val publish = names.filter { it !in held && !hidden(it) && stale(it) }
    st.snapshot = merged
    st.unsupported = unsupported
    return Cycle.Done(publish)
}

/** Takes back from the last sync what an older Sonavelt left out when it saved the library: without this the gap would
 *  read as your profile and videos removed and your playlists unpinned, here and then on every device. */
fun restoreDropped(lib: Library, snapshot: Docs) {
    if ("profile" in lib.dropped) lib.profile = Profile(snapshot.profile.name.value, snapshot.profile.picture.value)
    if ("pinned" in lib.dropped) lib.pinned = snapshot.index.items.filter { it.pinned && it.name in lib.playlists }.map { it.name }.toMutableSet()
    // nothing there yet when this is the first start since YouTube mode came
    if ("channels" in lib.dropped && Docs(channels = snapshot.channels, videos = snapshot.videos, watched = snapshot.watched, videoIndex = snapshot.videoIndex) != Docs()) applyVideos(snapshot, lib)
}

private fun <E : Entry<E>> unremove(local: SyncSet<E>, snap: SyncSet<E>): SyncSet<E> {
    val had = snap.items.map { it.id }.toSet()
    return local.copy(gone = local.gone.filter { it.id !in had })
}

private fun <E : Entry<E>> unremove(local: Lists<E>, snap: Lists<E>): Lists<E> =
    local.mapValuesTo(byId<ListDoc<E>>()) { (pid, l) -> snap[pid]?.let { l.copy(set = unremove(l.set, it.set)) } ?: l }

/** Puts back everything the library lost since the snapshot, keeping what it gained: "Keep them" when asked about removals. */
fun keepRemoved(lib: Library, snapshot: Docs, now: Long) {
    val local = diff(view(lib, snapshot), snapshot, now)
    val f = local.feedback
    val s = snapshot.feedback
    val kept = Docs(
        unremove(local.favorites, snapshot.favorites),
        FeedbackDoc(unremove(f.unliked, s.unliked), unremove(f.hidden, s.hidden), unremove(f.artists, s.artists), unremove(f.genres, s.genres)),
        unremove(local.index, snapshot.index),
        unremove(local.lists, snapshot.lists),
        local.profile,
        local.recent,
        unremove(local.channels, snapshot.channels),
        local.videos.let { a ->
            val b = snapshot.videos
            VideosDoc(unremove(a.later, b.later), unremove(a.liked, b.liked), unremove(a.disliked, b.disliked), unremove(a.hidden, b.hidden), unremove(a.hiddenChannels, b.hiddenChannels))
        },
        local.watched,
        unremove(local.videoIndex, snapshot.videoIndex),
        unremove(local.videoLists, snapshot.videoLists),
    )
    apply(merge(kept, snapshot), lib)
}
