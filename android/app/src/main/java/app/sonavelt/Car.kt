// Android Auto: what the car's screen can browse and play. The lists are the app's own (picks, library, stations); the
// session in Playback.kt hands them over, and a small provider hands over their covers.
package app.sonavelt

import android.content.ContentProvider
import android.content.ContentResolver
import android.content.ContentValues
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Binder
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.os.Process
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.LibraryResult
import androidx.media3.session.MediaConstants
import androidx.media3.session.MediaLibraryService.LibraryParams
import androidx.media3.session.MediaLibraryService.MediaLibrarySession
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionError
import com.google.common.collect.ImmutableList
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import java.io.FileNotFoundException
import java.util.concurrent.ConcurrentHashMap

/** A list of songs or stations the car can open. */
class CarList(val id: String, val title: String, val tracks: List<Track>)

enum class CarTab(val title: String, val icon: Int) {
    Home("For you", R.drawable.car_home), Library("Library", R.drawable.car_library), Radio("Radio", R.drawable.car_radio);

    val id get() = "tab:$name"
}

/** What there is to browse at this moment. A song's id holds the list it was tapped in, so the rest of the list follows it. */
class CarShelf(private val lib: Library, private val home: Home, private val files: List<Track>, private val found: Map<String, List<Track>> = emptyMap()) {
    fun tabs(): List<CarTab> = if (lib.settings.music) CarTab.entries else emptyList()

    /** The lists on a tab, without the empty ones. */
    fun lists(tab: CarTab): List<CarList> = when (tab) {
        CarTab.Home -> home.mixes.map { CarList("mix:${it.title}", it.title, it.tracks) } + home.shelves.map { CarList("shelf:${it.title}", it.title, it.tracks) }
        CarTab.Library -> listOf(CarList("favorites", "Favorites", lib.favorites.filter { !it.isRadio }), CarList("recent", "Recently played", lib.recent.filter { !it.isRadio })) +
            lib.playlists.map { (name, tracks) -> CarList("list:$name", name, tracks) } + CarList("files", "Your files", files)
        CarTab.Radio -> emptyList()
    }.filter { it.tracks.isNotEmpty() }

    /** Stations you saved or played, then the hand-picked ones. */
    fun stations(): List<Track> = (lib.favorites + lib.playlists.values.flatten() + lib.recent).filter { it.isRadio }.plus(curatedRadios()).distinctBy { it.key }

    fun songs(list: String): List<Track> = when {
        list == CarTab.Radio.id -> stations()
        list.startsWith("found:") -> found[list.substringAfter(':')].orEmpty()
        else -> CarTab.entries.firstNotNullOfOrNull { tab -> lists(tab).firstOrNull { it.id == list } }?.tracks.orEmpty()
    }

    /** The list a tapped song plays in, and its place there. A song found by searching plays alone: similar ones follow it. */
    fun pick(id: String): Pair<List<Track>, Int>? {
        val (key, list) = split(id)
        val songs = songs(list)
        val at = songs.indexOfFirst { it.key == key }
        return if (at < 0) null else if (list.startsWith("found:")) listOf(songs[at]) to 0 else songs to at
    }

    companion object {
        const val ROOT = "root"
        fun songId(t: Track, list: String) = "${t.key}\n$list"
        fun split(id: String) = id.substringBefore('\n') to id.substringAfter('\n', "")
    }
}

/** Who may look through your library: this app, the system, and Google's apps that show it in a car. Any other app gets
 *  play and pause, as before. Certificates as Google lists them in its sample player (github.com/android/uamp). */
object CarGuests {
    private val certificates = listOf(
        "fdb00c43dbde8b51cb312aa81d3b5fa17713adb94b28f598d77f8eb89daceedf", // Android Auto
        "1ca8dcc0bed3cbd872d2cb791200c0292ca9975768a82d676b8b424fb65b5295", // Android Auto, its newer key
        "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83", // Google, for the Assistant
        "74b6fbf710e8d90d44d340125889b42306a62c4379d0e5a66220e3a68abf90e2", // Assistant while driving
    ).map { hex -> hex.chunked(2).map { it.toInt(16).toByte() }.toByteArray() }

    fun may(ctx: Context, uid: Int) = uid == Process.myUid() || uid == Process.SYSTEM_UID ||
        uid > 0 && certificates.any { ctx.packageManager.hasSigningCertificate(uid, it, PackageManager.CERT_INPUT_SHA256) }
}

@OptIn(UnstableApi::class)
class CarLibrary(private val app: AppState) : MediaLibrarySession.Callback {
    private val found = object : LinkedHashMap<String, List<Track>>() {
        override fun removeEldestEntry(eldest: Map.Entry<String, List<Track>>) = size > 8
    }

    private val shelf get() = CarShelf(app.lib, app.home, app.local, found)

    private fun may(who: MediaSession.ControllerInfo) = who.isTrusted || CarGuests.may(app.ctx, who.uid)

    private fun <T> later(work: suspend () -> T): ListenableFuture<T> {
        val result = SettableFuture.create<T>()
        app.main.launch { runCatching { work() }.onSuccess(result::set).onFailure(result::setException) }
        return result
    }

    private fun <T : Any> refused(): ListenableFuture<LibraryResult<T>> = Futures.immediateFuture(LibraryResult.ofError(SessionError.ERROR_PERMISSION_DENIED))

    override fun onGetLibraryRoot(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, params: LibraryParams?): ListenableFuture<LibraryResult<MediaItem>> {
        if (!may(browser)) return refused()
        // lists as covers side by side, songs in rows
        val style = Bundle().apply {
            putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE, MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM)
            putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE, MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM)
        }
        return Futures.immediateFuture(LibraryResult.ofItem(folder(CarShelf.ROOT, "Sonavelt", null), LibraryParams.Builder().setExtras(style).build()))
    }

    override fun onGetChildren(
        session: MediaLibrarySession, browser: MediaSession.ControllerInfo, parentId: String, page: Int, pageSize: Int, params: LibraryParams?,
    ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> {
        if (!may(browser)) return refused()
        return later { LibraryResult.ofItemList(paged(children(parentId), page, pageSize), params) }
    }

    private suspend fun children(id: String): List<MediaItem> {
        if (id == CarShelf.ROOT) return shelf.tabs().map { folder(it.id, it.title, icon(it.icon)) }
        val tab = CarTab.entries.firstOrNull { it.id == id }
        // your files are read when their page opens, which may not have happened yet
        if (tab == CarTab.Library && app.local.isEmpty()) app.readFiles()
        if (tab == null || tab == CarTab.Radio) return songs(id)
        return shelf.lists(tab).map { folder(it.id, it.title, cover(it.tracks.first())) }
    }

    private fun songs(list: String) = shelf.songs(list).map { song(it, list) }

    override fun onGetItem(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, mediaId: String): ListenableFuture<LibraryResult<MediaItem>> {
        if (!may(browser)) return refused()
        val (songs, at) = shelf.pick(mediaId) ?: return Futures.immediateFuture(LibraryResult.ofError(SessionError.ERROR_BAD_VALUE))
        return Futures.immediateFuture(LibraryResult.ofItem(song(songs[at], CarShelf.split(mediaId).second), null))
    }

    override fun onSearch(session: MediaLibrarySession, browser: MediaSession.ControllerInfo, query: String, params: LibraryParams?): ListenableFuture<LibraryResult<Void>> {
        if (!may(browser)) return refused()
        app.main.launch {
            found[query] = app.lookFor(query)
            session.notifySearchResultChanged(browser, query, found[query].orEmpty().size, params)
        }
        return Futures.immediateFuture(LibraryResult.ofVoid())
    }

    override fun onGetSearchResult(
        session: MediaLibrarySession, browser: MediaSession.ControllerInfo, query: String, page: Int, pageSize: Int, params: LibraryParams?,
    ): ListenableFuture<LibraryResult<ImmutableList<MediaItem>>> {
        if (!may(browser)) return refused()
        return Futures.immediateFuture(LibraryResult.ofItemList(paged(songs("found:$query"), page, pageSize), params))
    }

    /** A song was tapped in the car, or asked for by voice: the player gets its whole list. */
    override fun onSetMediaItems(
        session: MediaSession, controller: MediaSession.ControllerInfo, items: MutableList<MediaItem>, startIndex: Int, startPositionMs: Long,
    ): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
        val asked = items.singleOrNull()
        if (asked == null || !may(controller)) return super.onSetMediaItems(session, controller, items, startIndex, startPositionMs)
        return later {
            val (songs, at) = shelf.pick(asked.mediaId) ?: gone(asked.mediaId) ?: spoken(asked.requestMetadata.searchQuery) ?: throw UnsupportedOperationException("Nothing to play")
            val (line, first) = app.lineUp(songs, at)
            MediaSession.MediaItemsWithStartPosition(line, first, C.TIME_UNSET)
        }
    }

    /** From a list that's no longer there: new picks came since. */
    private fun gone(id: String) = CarCovers.shown[CarShelf.split(id).first]?.let { listOf(it) to 0 }

    /** "Play something" goes on with your favorites or picks; anything else is looked up. */
    private suspend fun spoken(words: String?): Pair<List<Track>, Int>? {
        val s = shelf
        if (words.isNullOrBlank()) return listOf(CarTab.Library, CarTab.Home).flatMap(s::lists).firstOrNull()?.let { it.tracks to 0 }
        s.lists(CarTab.Library).firstOrNull { it.title.equals(words.trim(), ignoreCase = true) }?.let { return it.tracks to 0 }
        return app.lookFor(words).firstOrNull()?.let { listOf(it) to 0 }
    }

    private fun paged(all: List<MediaItem>, page: Int, size: Int): ImmutableList<MediaItem> =
        ImmutableList.copyOf(if (size == Int.MAX_VALUE || size <= 0) all else all.drop((page.toLong() * size).coerceAtMost(all.size.toLong()).toInt()).take(size))

    private fun icon(id: Int): Uri = Uri.Builder().scheme(ContentResolver.SCHEME_ANDROID_RESOURCE).authority(app.ctx.packageName)
        .appendPath("drawable").appendPath(app.ctx.resources.getResourceEntryName(id)).build()

    private fun cover(t: Track): Uri { CarCovers.shown[t.key] = t; return Uri.Builder().scheme("content").authority("${app.ctx.packageName}.covers").appendPath(t.key).build() }

    private fun folder(id: String, title: String, picture: Uri?) = MediaItem.Builder().setMediaId(id).setMediaMetadata(
        MediaMetadata.Builder().setTitle(title).setArtworkUri(picture).setIsBrowsable(true).setIsPlayable(false).setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED).build(),
    ).build()

    private fun song(t: Track, list: String) = MediaItem.Builder().setMediaId(CarShelf.songId(t, list)).setMediaMetadata(
        mediaItem(t).mediaMetadata.buildUpon().setArtworkUri(cover(t)).setIsBrowsable(false).build(),
    ).build()
}

/** Covers for the car, which shows only pictures an app hands over itself: those of the songs on its lists, and no other. */
class CarCovers : ContentProvider() {
    companion object {
        val shown = ConcurrentHashMap<String, Track>()
    }

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val ctx = context ?: throw FileNotFoundException()
        if (mode != "r" || !CarGuests.may(ctx, Binder.getCallingUid())) throw SecurityException("Not for this app")
        val t = uri.lastPathSegment?.let(shown::get) ?: throw FileNotFoundException()
        val file = runBlocking { ArtCache.onDisk(t) } ?: throw FileNotFoundException()
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    override fun onCreate() = true
    override fun getType(uri: Uri) = "image/png"
    override fun query(uri: Uri, projection: Array<String>?, selection: String?, args: Array<String>?, order: String?) = null
    override fun insert(uri: Uri, values: ContentValues?) = null
    override fun delete(uri: Uri, selection: String?, args: Array<String>?) = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, args: Array<String>?) = 0
}
