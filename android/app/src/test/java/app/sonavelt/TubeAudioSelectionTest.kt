package app.sonavelt

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TubeAudioSelectionTest {
    private val original = VideoAudioTrack("es", "Spanish", "https://audio.invalid/es", true)
    private val dubbed = VideoAudioTrack("en", "English", "https://audio.invalid/en", false)
    private val tracks = listOf(original, dubbed)

    @Test fun initialSelectionUsesExistingDefaultNotFirstOrOriginal() {
        assertEquals(dubbed, selectedVideoAudio(tracks, null, dubbed.url))
        assertEquals(original, selectedVideoAudio(tracks.reversed(), null, original.url))
        assertNull(selectedVideoAudio(tracks, null, "https://audio.invalid/unknown"))
        assertNull(selectedVideoAudio(emptyList(), original.id, original.url))
    }

    @Test fun selectionSurvivesRefreshedUrlAndFallsBackWhenTrackVanishes() {
        val refreshed = original.copy(url = "https://audio.invalid/es-new")
        assertEquals(refreshed, selectedVideoAudio(listOf(dubbed, refreshed), original.id, dubbed.url))
        assertEquals(dubbed, selectedVideoAudio(listOf(dubbed), original.id, dubbed.url))
        assertEquals(original.id, retainedVideoAudioId(listOf(dubbed, refreshed), original.id))
        assertNull(retainedVideoAudioId(listOf(dubbed), original.id))
        assertNull(retainedVideoAudioId(tracks, null))
    }

    @Test fun takesOnlyCurrentVideosExistingDifferentTrack() {
        assertEquals(original, requestedVideoAudio(tracks, dubbed.id, original.id, "current", "current"))
        assertNull(requestedVideoAudio(tracks, original.id, original.id, "current", "current"))
        assertNull(requestedVideoAudio(tracks, dubbed.id, "missing", "current", "current"))
        assertNull(requestedVideoAudio(tracks, dubbed.id, original.id, "current", "previous"))
        assertNull(requestedVideoAudio(tracks, dubbed.id, original.id, null, "current"))
        assertNull(requestedVideoAudio(emptyList(), dubbed.id, original.id, "current", "current"))
    }

    @Test fun unidentifiedDefaultCanStillBeSelectedWhenKnownTracksExist() {
        val default = VideoAudioTrack("", "Audio", "https://audio.invalid/default", false)
        val mixed = listOf(original, default)
        assertEquals(default, selectedVideoAudio(mixed, null, default.url))
        assertEquals(default, selectedVideoAudio(mixed, "", original.url))
        assertEquals(default, requestedVideoAudio(mixed, original.id, "", "current", "current"))
        assertNull(retainedVideoAudioId(mixed, ""))
        val freshDefault = default.copy(url = "https://audio.invalid/fresh")
        assertEquals(freshDefault, selectedVideoAudio(listOf(original, freshDefault), retainedVideoAudioId(mixed, ""), freshDefault.url))
    }
}
