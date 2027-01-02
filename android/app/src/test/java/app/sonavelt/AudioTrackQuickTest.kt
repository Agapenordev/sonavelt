package app.sonavelt

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Player-answer metadata only. No streams are requested by these tests. */
class AudioTrackQuickTest {
    private fun player(vararg formats: Any) =
        JSONObject().put("streamingData", JSONObject().put("adaptiveFormats", JSONArray(formats.toList())))

    private fun audio(name: String, bitrate: Int, id: String? = null, label: String? = null,
                      default: Boolean = false, auto: Boolean = false, xtags: String? = null): JSONObject =
        JSONObject().put("url", "https://audio.invalid/$name").put("mimeType", "audio/webm")
            .put("averageBitrate", bitrate).apply {
                if (id != null || label != null) put("audioTrack", JSONObject()
                    .put("id", id).put("displayName", label).put("audioIsDefault", default).put("isAutoDubbed", auto))
                if (xtags != null) put("xtags", xtags)
            }

    private val original = "ChEKBWFjb250EghvcmlnaW5hbA"
    private val dubbed = "ChQKBWFjb250EgtkdWJiZWQtYXV0bw"
    private fun url(format: JSONObject) = format.getString("url")

    @Test fun keepsLegacyDefaultAndOffersOnlyOneFormatPerActualTrack() {
        val d = audio("dub-default", 160, "en.3", "English", default = true, auto = true)
        val dHigh = audio("dub-variant", 192, "en.3", "English", auto = true)
        val lo = audio("spanish-low", 96, "es-419.4", "Spanish (Latin America)", xtags = original)
        val hi = audio("spanish-high", 256, "es-419.4", "Spanish (Latin America)", xtags = original)
        for (response in listOf(player(d, dHigh, lo, hi), player(hi, lo, dHigh, d))) {
            // This feature must never auto-select the original or demote the existing default.
            val current = bestAudio(response)!!
            assertEquals(url(d), current)
            assertEquals(current, videoSound(response))
            val tracks = videoAudioTracks(response, current).associateBy { it.id }
            assertEquals(setOf("en.3", "es-419.4"), tracks.keys)
            assertEquals(current, tracks.getValue("en.3").url)
            assertEquals(url(hi), tracks.getValue("es-419.4").url)
            assertFalse(tracks.getValue("en.3").isOriginal)
            assertTrue(tracks.getValue("es-419.4").isOriginal)
        }
    }

    @Test fun manualSelectionDoesNotCollapseSameLanguageTracksOrDuplicateFormats() {
        val orig = audio("native", 96, "en.4", "English", xtags = original)
        val dub = audio("dub", 192, "en.3", "English", xtags = dubbed)
        val desc = audio("description", 128, "en.2", "English descriptive")
        val neutral = audio("neutral", 96, "en.8", "English")
        val response = player(orig, dub, desc, neutral, JSONObject(dub.toString()))
        val tracks = videoAudioTracks(response, url(dub))
        assertEquals(4, tracks.size)
        assertEquals(setOf("en.4", "en.3", "en.2", "en.8"), tracks.map { it.id }.toSet())
        assertEquals(4, tracks.map { it.label }.toSet().size)
        assertEquals(1, tracks.count { it.isOriginal })
    }

    @Test fun filtersUnsupportedFormatsBeforeGrouping() {
        val current = audio("a", 96, "ja.4", "Japanese", default = true)
        val other = audio("b", 128, "es.3", "Spanish")
        val drc = audio("normalised", 320, "es.3").put("isDrc", true)
        val picture = audio("picture", 512, "fr.7").put("mimeType", "video/mp4")
        val noUrl = audio("no-url", 256, "it.3").also { it.remove("url") }
        val nullUrl = audio("null", 512, "ru.3").put("url", JSONObject.NULL)
        val empty = audio("blank", 256, "ar.3").put("url", " ")
        val response = player(drc, picture, noUrl, nullUrl, empty, "not-an-object", current, other)
        assertEquals(url(current), videoSound(response))
        val tracks = videoAudioTracks(response, url(current)).associateBy { it.id }
        assertEquals(setOf("ja.4", "es.3"), tracks.keys)
        assertEquals(url(other), tracks.getValue("es.3").url)
    }

    @Test fun anonymousSelectedSourceRemainsAvailableWithoutInventingOtherLanguages() {
        val selected = audio("playing", 256)
        val anonymous = audio("same-audio-lower", 96)
        val blankId = audio("blank-id", 128, " ", "Unknown")
        assertTrue(videoAudioTracks(player(selected, anonymous, blankId), url(selected)).isEmpty())
        val named = audio("known", 128, "es.4", "Spanish")
        val tracks = videoAudioTracks(player(anonymous, selected, blankId, named), url(selected))
        assertEquals(2, tracks.size)
        assertEquals(url(selected), tracks.single { it.id.isEmpty() }.url)
        assertEquals(url(named), tracks.single { it.id == "es.4" }.url)
        assertTrue(tracks.all { it.label.isNotBlank() })
        assertTrue(videoAudioTracks(JSONObject(), url(selected)).isEmpty())
    }

    @Test fun explicitOriginalMarkerIsNeverInferredFromDefaultOrOverrulesContradictoryEvidence() {
        val ordinaryDefault = audio("default", 192, "en.3", "English", default = true)
        val verified = audio("typed", 96, "fr.2", "French", xtags = original)
        val label = audio("label", 96, "it.4", "Italian (original)", xtags = "invalid base64!")
        val auto = audio("auto", 256, "ar.7", "Arabic (original)", auto = true, xtags = original)
        val conflict = audio("conflict", 128, "de.8", "German (original)", xtags = dubbed)
        val falsePositive = audio("unrelated", 128, "ja.2", "Originality")
        val tracks = videoAudioTracks(player(ordinaryDefault, verified, label, auto, conflict, falsePositive),
            url(ordinaryDefault))
        assertEquals(setOf("fr.2", "it.4"), tracks.filter { it.isOriginal }.map { it.id }.toSet())
        assertEquals(url(ordinaryDefault), bestAudio(player(ordinaryDefault, verified, label, auto, conflict, falsePositive)))
    }

    @Test fun missingProviderNameStillProducesUsefulNonemptyLabelAndUsesBitrateFallback() {
        val current = audio("playing", 128, "en.3", "English", default = true)
        val low = audio("low", 96, "fr-CA.4")
        val high = audio("high", 192, "fr-CA.4").also { it.remove("averageBitrate"); it.put("bitrate", 192) }
        val tracks = videoAudioTracks(player(current, low, high), url(current)).associateBy { it.id }
        assertEquals(url(high), tracks.getValue("fr-CA.4").url)
        assertTrue(tracks.getValue("fr-CA.4").label.isNotBlank())
    }

    @Test fun numberedFallbackLabelsNeverCollideAndAreStableAcrossFormatOrder() {
        val a = audio("a", 128, "en.3", "English")
        val b = audio("b", 128, "en.4", "English")
        val numbered = audio("c", 128, "en.7", "English (1)")
        val normal = videoAudioTracks(player(a, b, numbered), url(a)).associate { it.id to it.label }
        val reversed = videoAudioTracks(player(numbered, b, a), url(a)).associate { it.id to it.label }
        assertEquals(normal, reversed)
        assertEquals(3, normal.values.toSet().size)
    }

    @Test fun conflictingRolesAcrossFormatsOfSameTrackAreNotReportedAsOriginal() {
        val a = audio("a", 128, "en.3", "English original", xtags = original)
        val b = audio("b", 96, "en.3", "English original", xtags = dubbed)
        val other = audio("c", 128, "en.4", "English")
        for (response in listOf(player(a, b, other), player(other, b, a))) {
            val tracks = videoAudioTracks(response, url(a))
            assertFalse(tracks.single { it.id == "en.3" }.isOriginal)
        }
    }
}