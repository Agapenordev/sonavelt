#!/usr/bin/env python3
"""Makes assets/fonts/Icons.ttf and src/icon.rs: the Lucide icons the app uses, under the names below.

To add one, add its line here and run (needs `pip install fonttools`):
    curl -L $(curl -s https://registry.npmjs.org/lucide-static/latest | jq -r .dist.tarball) | tar xz package/font
    packaging/icons.py package/font
"""
import re
import sys
from pathlib import Path

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont

ICONS = """
ARROWS_CLOCKWISE refresh-cw
ARROWS_IN minimize-2
ARROWS_OUT maximize-2
ARROW_CIRCLE_UP circle-arrow-up
ARROW_CLOCKWISE rotate-cw
ARROW_COUNTER_CLOCKWISE rotate-ccw
ARROW_LEFT arrow-left
ARROW_LINE_DOWN arrow-down-to-line
ARROW_LINE_UP arrow-up-to-line
ARROW_RIGHT arrow-right
ARROW_SQUARE_OUT external-link
BELL bell
BROADCAST radio
BROOM brush-cleaning
CARET_DOWN chevron-down
CARET_LEFT chevron-left
CARET_RIGHT chevron-right
CARET_UP chevron-up
CASSETTE_TAPE cassette-tape
CHART_LINE_UP trending-up
CHECK check
CHECK_CIRCLE circle-check
CLOCK clock
CLOCK_COUNTER_CLOCKWISE history
CLOSED_CAPTIONING captions
CLOUD cloud
COFFEE coffee
COPY copy
COPY_SIMPLE copy
DISCO_BALL party-popper
DOTS_SIX_VERTICAL grip-vertical
DOTS_THREE ellipsis
DOTS_THREE_VERTICAL ellipsis-vertical
DOWNLOAD_SIMPLE download
EAR ear
EQUALIZER sliders-vertical
EXPORT share
EYE_SLASH eye-off
FAST_FORWARD fast-forward
FLOPPY_DISK save
FOLDER_OPEN folder-open
FOLDER_SIMPLE folder
GAUGE gauge
GEAR_SIX settings
GLOBE globe
GLOBE_HEMISPHERE_EAST earth
GLOBE_SIMPLE globe
GUITAR guitar
HEADPHONES headphones
HEART heart
HOUSE house
INFO info
KEY key-round
KEYBOARD keyboard
LINK link
LIST_PLUS list-plus
MAGNIFYING_GLASS search
MAP_PIN map-pin
MICROPHONE_STAGE mic-vocal
MINUS minus
MONITOR monitor
MONITOR_PLAY monitor-play
MUSIC_NOTE music-2
MUSIC_NOTES music
PALETTE palette
PAUSE pause
PENCIL_SIMPLE pencil
PIANO_KEYS piano
PLAY play
PLAYLIST list-music
PLUS plus
PROHIBIT ban
PUSH_PIN pin
QUEUE list-video
RADIO radio-tower
REPEAT repeat
REPEAT_ONCE repeat-1
REWIND rewind
SHUFFLE shuffle
SIDEBAR_SIMPLE panel-left
SKIP_BACK skip-back
SKIP_FORWARD skip-forward
SKULL skull
SLIDERS_HORIZONTAL sliders-horizontal
SORT_ASCENDING arrow-down-wide-narrow
SPARKLE sparkles
SPEAKER_HIGH volume-2
SPEAKER_LOW volume-1
SPEAKER_X volume-x
SQUARE square
SQUARES_FOUR layout-grid
SUN_HORIZON sunset
THUMBS_DOWN thumbs-down
THUMBS_UP thumbs-up
TRASH trash-2
TREE_PALM tree-palm
USER user-round
USERS users-round
VINYL_RECORD disc-3
WAVEFORM audio-lines
WIFI_SLASH wifi-off
X x
"""
# Phosphor's logos and solid icons begin at U+E000 too, so these go where no other font has anything
FIRST = 0xF0000

icons = [line.split() for line in ICONS.split("\n") if line]
source = Path(sys.argv[1])
root = Path(__file__).resolve().parent.parent
codes = {name: int(code, 16) for name, code in re.findall(r'\.icon-([\w-]+)::before\s*{\s*content:\s*"\\([0-9a-f]+)"', (source / "lucide.css").read_text())}
font = TTFont(source / "lucide.ttf")
glyphs, outlines = font.getBestCmap(), font.getGlyphSet()
new = {name: FIRST + i for i, name in enumerate(sorted({lucide for _, lucide in icons}))}


def outline(name, only_first=False):
    drawn = DecomposingRecordingPen(outlines)
    outlines[glyphs[codes[name]]].draw(drawn)
    pen = TTGlyphPen(None)
    for op, args in drawn.value:
        getattr(pen, op)(*args)
        if only_first and op == "closePath":
            break
    return pen.glyph()


made = {".notdef": TTGlyphPen(None).glyph()} | {name: outline(name) for name in new}
# the heart of a song you kept: the outline's outer edge, filled
made["heart-full"] = outline("heart", only_first=True)
new["heart-full"] = FIRST + len(new)
size = font["head"].unitsPerEm
build = FontBuilder(size, isTTF=True)
build.setupGlyphOrder(list(made))
build.setupCharacterMap({code: name for name, code in new.items()})
build.setupGlyf(made)
build.setupHorizontalMetrics({name: (size, made[name].xMin if made[name].numberOfContours else 0) for name in made})
build.setupHorizontalHeader(ascent=font["hhea"].ascent, descent=font["hhea"].descent)
build.setupNameTable({"familyName": "Sonavelt Icons", "styleName": "Regular", "copyright": "Lucide, ISC License, https://lucide.dev/license"})
build.setupOS2(sTypoAscender=font["hhea"].ascent, sTypoDescender=font["hhea"].descent)
build.setupPost(keepGlyphNames=False)
build.save(root / "assets/fonts/Icons.ttf")

lines = [
    "//! The app's icons, from Lucide, and the logos of other places, which only Phosphor has. Written by `packaging/icons.py`.",
    "",
    "pub use egui_phosphor::regular::{",
    "    DISCORD_LOGO, FACEBOOK_LOGO, GITHUB_LOGO, INSTAGRAM_LOGO, LINKEDIN_LOGO, PATREON_LOGO, PAYPAL_LOGO, REDDIT_LOGO, SOUNDCLOUD_LOGO, SPOTIFY_LOGO,",
    "    TELEGRAM_LOGO, THREADS_LOGO, TIKTOK_LOGO, TWITCH_LOGO, X_LOGO, YOUTUBE_LOGO,",
    "};",
    "",
]
lines += [f'pub const {name}: &str = "\\u{{{new[lucide]:X}}}";' for name, lucide in icons]
lines += ["/// The heart, filled.", f'pub const HEART_FULL: &str = "\\u{{{new["heart-full"]:X}}}";']
(root / "src/icon.rs").write_text("\n".join(lines) + "\n")
