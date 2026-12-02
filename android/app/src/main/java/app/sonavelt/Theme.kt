// Aura theme: near-black ink under a color field taken from the current artwork, white text at a
// few opacities, and an accent picked from the cover. All UI colors come from here. Port of theme.rs.
package app.sonavelt

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily

val INK = Color(9, 9, 11)
val MENU = Color(24, 24, 28)
val FALLBACK_ACCENT = Color(236, 226, 208)
fun white(a: Int) = Color(255, 255, 255, a)
fun black(a: Int) = Color(0, 0, 0, a)
val TEXT = white(242)
val TEXT2 = white(165)
val MUTED = white(110)
val HAIR = white(22)
val SELECTED = white(26)
val HEART_RED = Color(255, 59, 92)
/** The Favorites quick tile: a deep version of the heart red. */
val FAVORITES_TILE = Color(120, 22, 48)
val TOAST_BG = Color(30, 30, 34)

val Sans = FontFamily(Font(R.font.bricolage))
val SemiBold = FontFamily(Font(R.font.bricolage_semibold))
val Serif = FontFamily(Font(R.font.instrument_serif))
val Mono = FontFamily(Font(R.font.dm_mono))
val Phosphor = FontFamily(Font(R.font.phosphor))
val PhosphorFill = FontFamily(Font(R.font.phosphor_fill))

/** Phosphor icon glyphs (regular weight; HEART also exists in the fill font). */
// res/font/phosphor*.ttf hold only these glyphs (subset from egui-phosphor 0.14 for startup speed):
// a new icon must be added here AND re-subset: pyftsubset <full.ttf> --unicodes=<all Ic codepoints> --no-hinting --layout-features=''
object Ic {
    const val ARROWS_CLOCKWISE = ""
    const val BOOKS = ""
    const val BROADCAST = ""
    const val CARET_DOWN = ""
    const val CARET_LEFT = ""
    const val CHECK = ""
    const val CLOCK_COUNTER_CLOCKWISE = ""
    const val DOTS_THREE_VERTICAL = ""
    const val EXPORT = ""
    const val EYE_SLASH = ""
    const val FOLDER_SIMPLE = ""
    const val GEAR_SIX = ""
    const val HEART = ""
    const val HOUSE = ""
    const val MAGNIFYING_GLASS = ""
    const val MICROPHONE_STAGE = ""
    const val MINUS = ""
    const val MOON = ""
    const val PAUSE = ""
    const val PLAY = ""
    const val PLAYLIST = ""
    const val PLUS = ""
    const val PROHIBIT = ""
    const val QUEUE = ""
    const val RADIO = ""
    const val REPEAT = ""
    const val REPEAT_ONCE = ""
    const val SHUFFLE = ""
    const val SKIP_BACK = ""
    const val SKIP_FORWARD = ""
    const val TRASH = ""
    const val VINYL_RECORD = ""
    const val X = ""
    const val YOUTUBE_LOGO = ""
}
