// Tune by ear: the song that's playing, two ways, a few times over. The one that sounds better decides where the curve
// goes next. Both are as loud as each other, and which one is which changes, so only the sound counts. Port of ear.rs.
package app.sonavelt

import kotlin.math.round

/** What each question is about: bass, body, voices, air. */
private val ABOUT = listOf(
    listOf(1f, 1f, 0.8f, 0.3f, 0f, 0f, 0f, 0f, 0f, 0f),
    listOf(0f, 0f, 0.4f, 1f, 0.8f, 0.3f, 0f, 0f, 0f, 0f),
    listOf(0f, 0f, 0f, 0f, 0.1f, 0.6f, 1f, 0.8f, 0.2f, 0f),
    listOf(0f, 0f, 0f, 0f, 0f, 0f, 0.1f, 0.5f, 1f, 1f),
)
/** Which of them is asked in each round, and how far apart the two are from the middle, in dB: far at first, then closer. */
private val ROUNDS = listOf(0 to 4f, 3 to 3.5f, 2 to 3f, 1 to 3f, 0 to 2f, 3 to 2f, 2 to 1.5f, 1 to 1.5f)
val EAR_ROUNDS = ROUNDS.size

/** `turned`: whether the second is the one with more, a bit for each round. */
class Ear(private val turned: Int) {
    var round = 0
        private set
    private var gains = FLAT

    private fun with(by: Float) = gains.mapIndexed { i, g -> g + ABOUT[ROUNDS[round].first][i] * by }

    private fun by(second: Boolean) = if ((turned shr round and 1 == 1) == second) ROUNDS[round].second else -ROUNDS[round].second

    fun heard(second: Boolean) = with(by(second))

    /** The better one, null when there's no difference. The curve, once every round is through. */
    fun choose(second: Boolean?): List<Float>? {
        // what's right lies somewhere between the two: halfway, and the next round asks closer around it
        if (second != null) gains = with(by(second) / 2)
        if (++round < EAR_ROUNDS) return null
        // a curve that only turns everything up or down says nothing
        val middle = gains.average().toFloat()
        return gains.map { (round((it - middle) * 2) / 2 + 0f).coerceIn(-EQ_MOST, EQ_MOST) }
    }
}
