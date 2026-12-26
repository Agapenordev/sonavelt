package app.sonavelt

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CarTest {
    private fun song(id: String) = Track("Song $id", "Someone", "y:$id")
    private val fm = Track("My FM", "DE", "r:https://my.fm/live")
    private val lib = Library().apply {
        favorites += listOf(song("a"), fm, song("b"))
        playlists["Road trip"] = mutableListOf(song("c"), song("d"), song("e"))
        playlists["Empty"] = mutableListOf()
    }
    private val home = Home(shelves = listOf(Shelf("Quick picks", "", listOf(song("q")))), mixes = listOf(Shelf("Your mix", "", listOf(song("m"), song("a")))))
    private val shelf = CarShelf(lib, home, emptyList(), mapOf("queen" to listOf(song("x"), song("y"))))

    @Test fun theCarSeesListsWithSongsInThem() {
        assertEquals(listOf("Your mix", "Quick picks"), shelf.lists(CarTab.Home).map { it.title })
        assertEquals(listOf("Favorites", "Road trip"), shelf.lists(CarTab.Library).map { it.title })
        assertEquals(listOf("a", "b"), shelf.songs("favorites").map { it.ref })
        assertEquals(fm, shelf.songs(CarTab.Radio.id).first())
        assertTrue(shelf.stations().containsAll(curatedRadios()))
    }

    @Test fun aTappedSongPlaysInItsList() {
        val (songs, at) = shelf.pick(CarShelf.songId(song("d"), "list:Road trip"))!!
        assertEquals(listOf("c", "d", "e") to 1, songs.map { it.ref } to at)
        // the same song on another list goes on with that one
        assertEquals(1, shelf.pick(CarShelf.songId(song("a"), "mix:Your mix"))!!.second)
        // a found song plays alone, for similar ones to follow
        assertEquals(listOf(song("y")) to 0, shelf.pick(CarShelf.songId(song("y"), "found:queen")))
        for (id in listOf("y:d\nlist:Gone", "y:zzz\nfavorites", "y:a", "")) assertNull(id, shelf.pick(id))
    }

    @Test fun onlyYouTubeMeansNothingInTheCar() {
        lib.settings = lib.settings.copy(sides = Sides.YouTube)
        assertEquals(emptyList<CarTab>(), shelf.tabs())
    }
}
