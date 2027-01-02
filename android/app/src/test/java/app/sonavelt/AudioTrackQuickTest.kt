package app.sonavelt

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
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

    @Test fun startsWithOriginalAndOffersOnlyOneFormatPerActualTrack() {
        val d = audio("dub-default", 256, "en.3", "English", default = true, auto = true)
        val dHigh = audio("dub-variant", 320, "en.3", "English", auto = true)
        val lo = audio("spanish-low", 96, "es-419.4", "Spanish (Latin America)", xtags = original)
        val hi = audio("spanish-high", 128, "es-419.4", "Spanish (Latin America)")
        for (response in listOf(player(d, dHigh, lo, hi), player(hi, lo, dHigh, d))) {
            assertEquals(url(d), bestAudio(response))
            val current = videoSound(response)!!
            assertEquals(url(hi), current)
            val tracks = videoAudioTracks(response, current).associateBy { it.id }
            assertEquals(setOf("en.3", "es-419.4"), tracks.keys)
            assertEquals(url(dHigh), tracks.getValue("en.3").url)
            assertEquals(current, tracks.getValue("es-419.4").url)
            assertFalse(tracks.getValue("en.3").isOriginal)
            assertTrue(tracks.getValue("es-419.4").isOriginal)
        }
    }

    @Test fun originalServiceDefaultKeepsItsIdentityInsteadOfPickingTheHighestBitrateLanguage() {
        val dub = audio("dub", 320, "en.3", "English (dubbed)", default = true, xtags = dubbed)
        val a = audio("original-a", 256, "es.4", "Spanish", xtags = original)
        val b = audio("original-b-default", 64, "ca.4", "Catalan", default = true, xtags = original)
        val bHigh = audio("original-b-high", 128, "ca.4", "Catalan", xtags = original)
        for (response in listOf(player(dub, a, b, bHigh), player(bHigh, b, a, dub))) {
            assertEquals(url(dub), bestAudio(response))
            assertEquals(url(bHigh), videoSound(response))
            val tracks = videoAudioTracks(response, videoSound(response)!!).associateBy { it.id }
            assertEquals(url(a), tracks.getValue("es.4").url)
            assertEquals(url(bHigh), tracks.getValue("ca.4").url)
        }
    }

    @Test fun multipleOriginalsWithoutServiceDefaultFollowProviderOrderNotBitrate() {
        val dub = audio("dub", 320, "en.3", "English", default = true, auto = true)
        val a = audio("original-a", 64, "es.4", "Spanish", xtags = original)
        val aHigh = audio("original-a-high", 128, "es.4", "Spanish", xtags = original)
        val b = audio("original-b", 256, "ca.4", "Catalan", xtags = original)
        assertEquals(url(aHigh), videoSound(player(dub, a, b, aHigh)))
        assertEquals(url(b), videoSound(player(dub, b, a, aHigh)))
        assertEquals(url(aHigh), videoSound(player(a, aHigh)))
        assertNull(bestAudio(player(a, aHigh)))
    }

    @Test fun structuredOriginalOutranksLabelOnlyEvenWhenTheLabelHasServiceDefault() {
        val label = audio("named-original", 320, "es.4", "Spanish (original)", default = true)
        val typed = audio("typed-original", 64, "ca.4", "Catalan", xtags = original)
        for (response in listOf(player(label, typed), player(typed, label))) {
            assertEquals(url(label), bestAudio(response))
            assertEquals(url(typed), videoSound(response))
            assertEquals(2, videoAudioTracks(response, url(typed)).count { it.isOriginal })
        }
    }

    @Test fun noReliableOriginalKeepsThePreviousAutomaticFallbackPriorities() {
        val dub = audio("dub-default", 96, "en.3", "English", default = true, auto = true)
        // A sibling without its own role marker still belongs to the known alternate track.
        val dubHigh = audio("dub-high", 320, "en.3", "English")
        val unknown = audio("unknown", 256, "fr.4", "French")
        val unknownDefault = audio("unknown-default", 64, "it.4", "Italian", default = true)
        val anonymous = audio("a", 128)
        val anonymousHigh = audio("a-high", 192)
        val both = player(dub, dubHigh, unknown)
        assertEquals(url(unknown), videoSound(both))
        assertEquals(url(dub), bestAudio(both))
        assertEquals(url(unknownDefault), videoSound(player(dub, dubHigh, unknown, unknownDefault)))
        assertEquals(url(anonymousHigh), videoSound(player(dub, dubHigh, unknown, unknownDefault, anonymous, anonymousHigh)))
        assertEquals(url(dub), videoSound(player(dub, dubHigh)))
        assertEquals(url(dub), videoAudioTracks(player(dub, dubHigh), url(dub)).single().url)
        val knownAlternate = audio("alt", 64, "ar.3", "Arabic (dubbed)", xtags = dubbed)
        assertEquals(url(knownAlternate), videoSound(player(knownAlternate)))
        assertEquals(url(unknown), videoSound(player(unknown, knownAlternate)))
        assertTrue(videoAudioTracks(player(anonymous, anonymousHigh), url(anonymousHigh)).isEmpty())
        assertNull(videoSound(JSONObject()))
    }

    @Test fun unnamedOriginalRequiresStructuredEvidenceAndStillAllowsManualChoice() {
        val dub = audio("dub", 256, "en.3", "English", default = true, auto = true)
        val labelOnly = audio("label-only", 320, label = "Spanish (original)")
        val typed = audio("typed", 64, label = "Spanish", xtags = original)
        val otherTyped = audio("other-typed", 192, label = "Catalan", xtags = original)
        val ordinaryDefault = audio("ordinary-default", 32, "ja.4", "Japanese", default = true)
        assertEquals(url(ordinaryDefault), videoSound(player(ordinaryDefault, dub, labelOnly)))
        val response = player(dub, labelOnly, typed, otherTyped)
        assertEquals(url(typed), videoSound(response))
        val tracks = videoAudioTracks(response, url(typed)).associateBy { it.id }
        assertEquals(setOf("", "en.3"), tracks.keys)
        assertEquals(url(typed), tracks.getValue("").url)
        assertTrue(tracks.getValue("").isOriginal)
        assertFalse(tracks.getValue("en.3").isOriginal)
        val typedDefault = audio("typed-default", 32, label = "Catalan", default = true, xtags = original)
        assertEquals(url(typedDefault), videoSound(player(dub, typed, typedDefault)))
        val named = audio("named", 48, "ca.4", "Catalan", xtags = original)
        assertEquals(url(named), videoSound(player(dub, typed, named)))
        val namedLabel = audio("named-label", 32, "ca.4", "Catalan (original)")
        assertEquals(url(namedLabel), videoSound(player(dub, typed, namedLabel)))
        val unnamedDefault = audio("unnamed-default", 320)
        val currentNamed = player(unnamedDefault, named)
        assertEquals(url(unnamedDefault), bestAudio(currentNamed))
        assertEquals(url(named), videoSound(currentNamed))
        assertEquals(setOf("ca.4"), videoAudioTracks(currentNamed, url(named)).map { it.id }.toSet())
        val actualUnnamed = videoAudioTracks(currentNamed, url(unnamedDefault)).associateBy { it.id }
        assertEquals(url(unnamedDefault), actualUnnamed.getValue("").url)
        val badAnonymous = audio("bad-anonymous", 512, label = "German (original)", auto = true, xtags = original)
        assertEquals(url(dub), videoSound(player(dub, badAnonymous)))
    }

    @Test fun manualSelectionDoesNotCollapseSameLanguageTracksOrDuplicateFormats() {
        val orig = audio("native", 96, "en.4", "English", xtags = original)
        val dub = audio("dub", 192, "en.3", "English", xtags = dubbed)
        val desc = audio("description", 128, "en.2", "English descriptive")
        val neutral = audio("neutral", 96, "en.8", "English")
        val response = player(orig, dub, desc, neutral, JSONObject(dub.toString()))
        assertEquals(url(orig), videoSound(response))
        val tracks = videoAudioTracks(response, url(dub))
        assertEquals(4, tracks.size)
        assertEquals(setOf("en.4", "en.3", "en.2", "en.8"), tracks.map { it.id }.toSet())
        assertEquals(4, tracks.map { it.label }.toSet().size)
        assertEquals(1, tracks.count { it.isOriginal })
    }

    @Test fun filtersUnsupportedFormatsBeforeGrouping() {
        val current = audio("a", 96, "ja.4", "Japanese", default = true)
        val other = audio("b", 128, "es.3", "Spanish")
        val drc = audio("normalised", 320, "es.3", xtags = original).put("isDrc", true)
        val picture = audio("picture", 512, "fr.7", xtags = original).put("mimeType", "video/mp4")
        val noUrl = audio("no-url", 256, "it.3", xtags = original).also { it.remove("url") }
        val nullUrl = audio("null", 512, "ru.3", xtags = original).put("url", JSONObject.NULL)
        val empty = audio("blank", 256, "ar.3", xtags = original).put("url", " ")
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
        assertEquals(url(verified), videoSound(player(ordinaryDefault, verified, label, auto, conflict, falsePositive)))
        assertEquals(url(verified), videoSound(player(ordinaryDefault, label, verified, auto, conflict, falsePositive)))
        assertEquals(url(label), videoSound(player(ordinaryDefault, label, auto, conflict, falsePositive)))
        assertEquals(url(ordinaryDefault), videoSound(player(ordinaryDefault, auto, conflict, falsePositive)))
        val mislabelled = audio("dubbed-name", 256, "pt.4", "Portuguese (dubbed)", xtags = original)
        assertEquals(url(ordinaryDefault), videoSound(player(ordinaryDefault, mislabelled)))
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
        val a = audio("a", 256, "en.3", "English original", xtags = original)
        val b = audio("b", 96, "en.3", "English original", xtags = dubbed)
        val other = audio("c", 64, "en.4", "English", default = true)
        val auto = audio("auto", 96, "en.3", "English", auto = true)
        val badName = audio("bad-name", 96, "en.3", "English (dubbed)")
        for (response in listOf(player(a, b, other), player(other, b, a), player(a, auto, other), player(a, badName, other))) {
            assertEquals(url(other), videoSound(response))
            val tracks = videoAudioTracks(response, url(a))
            assertFalse(tracks.single { it.id == "en.3" }.isOriginal)
        }
    }
}