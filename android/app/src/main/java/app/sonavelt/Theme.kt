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
/** A playback mode that is on: shuffle, repeat. */
val ON = Color(52, 208, 118)
/** YouTube mode: its mark, and how far a video has played. */
val VIDEO_RED = Color(255, 38, 56)
/** Links in a video's description, on plain black. */
val LINK_BLUE = Color(98, 170, 255)
/** The Favorites cover: a deep version of the heart red. */
val FAVORITES_TILE = Color(120, 22, 48)
val HEART_RED = Color(255, 59, 92)
/** The Favorites quick tile: a deep version of the heart red. */
val TOAST_BG = Color(30, 30, 34)

val Sans = FontFamily(Font(R.font.bricolage))
val SemiBold = FontFamily(Font(R.font.bricolage_semibold))
val Serif = FontFamily(Font(R.font.instrument_serif))
val Mono = FontFamily(Font(R.font.dm_mono))
val Phosphor = FontFamily(Font(R.font.phosphor))
val PhosphorFill = FontFamily(Font(R.font.phosphor_fill))

/** Phosphor icon glyphs (regular weight; HEART also exists in the fill font). */
// res/font/phosphor*.ttf hold only these glyphs (subset from egui-phosphor 0.15 for startup speed):
// a new icon must be added here AND re-subset: pyftsubset <full.ttf> --unicodes=<all Ic codepoints> --no-hinting --layout-features=''
object Ic {
    const val ARROW_LINE_DOWN = "\uE05C"
    const val ARROW_LINE_UP = "\uE066"
    const val DOTS_SIX_VERTICAL = "\uEAE2"
    const val ARROW_CIRCLE_UP = "\uE030"
    const val ARROWS_IN = "\uE09A"
    const val ARROWS_OUT = "\uE0A2"
    const val BELL = "\uE0CE"
    const val BOOKS = "\uE758"
    const val BROADCAST = "\uE0F2"
    const val CARET_DOWN = "\uE136"
    const val CARET_LEFT = "\uE138"
    const val CARET_RIGHT = "\uE13A"
    const val CARET_UP = "\uE13C"
    const val CASSETTE_TAPE = "\uED2E"
    const val CHECK = "\uE182"
    const val CLOCK = "\uE19A"
    const val CLOCK_COUNTER_CLOCKWISE = "\uE1A0"
    const val CLOSED_CAPTIONING = "\uE1A4"
    const val CLOUD = "\uE1AA"
    const val COFFEE = "\uE1C2"
    const val COMPASS = "\uE1C8"
    const val COPY = "\uE1CA"
    const val DEVICE_MOBILE = "\uE1E0"
    const val DISCO_BALL = "\uED98"
    const val DOTS_THREE = "\uE1FE"
    const val DOTS_THREE_VERTICAL = "\uE208"
    const val DOWNLOAD_SIMPLE = "\uE20C"
    const val EXPORT = "\uEAF0"
    const val EYE_SLASH = "\uE224"
    const val FAST_FORWARD = "\uE6A6"
    const val FILE_TEXT = "\uE23A"
    const val FOLDER_SIMPLE = "\uE25A"
    const val ARROWS_CLOCKWISE = "\uE094"
    const val GAUGE = "\uE628"
    const val GEAR_SIX = "\uE272"
    const val GLOBE_HEMISPHERE_EAST = "\uE28A"
    const val GUITAR = "\uEA8A"
    const val HEART = "\uE2A8"
    const val HOUSE = "\uE2C2"
    const val IMAGE = "\uE2CA"
    const val LINK = "\uE2E2"
    const val LIST_PLUS = "\uE2F8"
    const val MAGNIFYING_GLASS = "\uE30C"
    const val MICROPHONE_STAGE = "\uE75C"
    const val MONITOR_PLAY = "\uE58C"
    const val MUSIC_NOTE = "\uE33C"
    const val MUSIC_NOTES = "\uE340"
    const val PALETTE = "\uE6C8"
    const val PAUSE = "\uE39E"
    const val PENCIL_SIMPLE = "\uE3B4"
    const val PIANO_KEYS = "\uE9C8"
    const val PLAY = "\uE3D0"
    const val PLAYLIST = "\uE6AA"
    const val PLUS = "\uE3D4"
    const val PROHIBIT = "\uE3DE"
    const val PUSH_PIN = "\uE3E2"
    const val QUEUE = "\uE6AC"
    const val RADIO = "\uE77E"
    const val QR_CODE = "\uE3E6"
    const val REPEAT = "\uE3F6"
    const val REPEAT_ONCE = "\uE3F8"
    const val REWIND = "\uE6A8"
    const val SHUFFLE = "\uE422"
    const val SKIP_BACK = "\uE5A4"
    const val SKIP_FORWARD = "\uE5A6"
    const val SKULL = "\uE916"
    const val SLIDERS_HORIZONTAL = "\uE434"
    const val SPARKLE = "\uE6A2"
    const val SUN_HORIZON = "\uE5B6"
    const val THUMBS_DOWN = "\uE48C"
    const val THUMBS_UP = "\uE48E"
    const val TRASH = "\uE4A6"
    const val TREE_PALM = "\uE91A"
    const val USER = "\uE4C2"
    const val VINYL_RECORD = "\uECAC"
    const val WAVEFORM = "\uE802"
    const val X = "\uE4F6"
    const val YOUTUBE_LOGO = "\uE4FC"
    const val INSTAGRAM_LOGO = "\uE2D0"
    const val TIKTOK_LOGO = "\uEAF2"
    const val X_LOGO = "\uE4BC"
    const val FACEBOOK_LOGO = "\uE226"
    const val DISCORD_LOGO = "\uE61A"
    const val PATREON_LOGO = "\uE98A"
    const val PAYPAL_LOGO = "\uE98C"
    const val REDDIT_LOGO = "\uE59C"
    const val TWITCH_LOGO = "\uE5CE"
    const val SPOTIFY_LOGO = "\uE66E"
    const val SOUNDCLOUD_LOGO = "\uE8DE"
    const val GITHUB_LOGO = "\uE576"
    const val TELEGRAM_LOGO = "\uE5BC"
    const val LINKEDIN_LOGO = "\uE2EE"
    const val THREADS_LOGO = "\uED9E"
    const val GLOBE_SIMPLE = "\uE28E"
    const val MAP_PIN = "\uE316"
    const val INFO = "\uE2CE"
    const val USERS = "\uE4D6"
    const val CHART_LINE_UP = "\uE156"
    const val ARROW_SQUARE_OUT = "\uE5DE"
    const val CHECK_CIRCLE = "\uE184"
    const val HEADPHONES = "\uE2A6"
    const val EAR = "\uE70C"
    const val EQUALIZER = "\uEBBC"
    const val ARROW_CIRCLE_DOWN = "\uE028"
}
