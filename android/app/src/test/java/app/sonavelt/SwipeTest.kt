package app.sonavelt

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SwipeTest {
    private fun video(id: String) = View.Watch(Clip(id, id))

    @Test fun aVideoPulledDownShowsThePageItWasFoundOn() {
        assertEquals(View.VideoSearch, pageUnder(listOf(View.Videos, View.VideoSearch, video("a"))))
        assertEquals("past the videos before it", View.VideoSearch, pageUnder(listOf(View.Videos, View.VideoSearch, video("a"), video("b"))))
        assertEquals(View.Channel("c"), pageUnder(listOf(View.Videos, video("a"), View.Channel("c"), video("b"))))
        assertEquals("no video is open", View.VideoSearch, pageUnder(listOf(View.Videos, video("a"), View.VideoSearch)))
    }

    @Test fun theVideoShrinksIntoItsCorner() {
        val way = Way(Size(1080f, 2300f), 608f, 80f, Rect(548f, 1800f, 1056f, 2086f))
        assertEquals(listOf(0f, 80f, 1f, 2300f), listOf(way.left(0f), way.top(0f), way.scale(0f), way.height(0f)))
        assertEquals(listOf(548f, 1800f, 608f), listOf(way.left(1f), way.top(1f), way.height(1f)))
        assertEquals("as wide as the mini player", 508f, 1080 * way.scale(1f), 0.1f)
        assertEquals("most of its size halfway", 0.87f, way.scale(0.5f), 0.01f)
    }

    @Test fun theMiniPlayerGoesWhereItsThrown() {
        val screen = Size(1080f, 2400f)
        assertEquals(Corner(right = true, bottom = true), cornerFor(Offset(800f, 1900f), Offset.Zero, screen))
        assertEquals(Corner(right = false, bottom = true), cornerFor(Offset(300f, 1900f), Offset.Zero, screen))
        assertEquals("thrown to the left", Corner(right = false, bottom = true), cornerFor(Offset(800f, 1900f), Offset(-4000f, 0f), screen))
        assertEquals("thrown up", Corner(right = true, bottom = false), cornerFor(Offset(800f, 1900f), Offset(0f, -6000f), screen))
    }

    @Test fun aVideoGoesWhenPulledFarOrFlicked() {
        assertTrue(pulledAway(150f, 0f))
        assertTrue(pulledAway(40f, 1500f))
        assertFalse("too little", pulledAway(60f, 100f))
        assertFalse("on its way back up", pulledAway(300f, -900f))
        assertFalse("hardly touched", pulledAway(5f, 2000f))
    }
}
