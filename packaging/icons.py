#!/usr/bin/env python3
"""Makes assets/fonts/Icons.ttf and src/icon.rs: the Lucide icons the app uses, under the names below.

Shuffle and repeat are drawn here, with solid arrowheads: Lucide's are crowded at 18 px. To add one of Lucide's, add its line here and run (needs `pip install fonttools`):
    curl -L $(curl -s https://registry.npmjs.org/lucide-static/latest | jq -r .dist.tarball) | tar xz package/font
    packaging/icons.py package/font
"""
import math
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
REWIND rewind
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
size = font["head"].unitsPerEm


def curve(a, b, c, d):
    """Points along a cubic curve."""
    along = [i / 16 for i in range(17)]
    return [tuple((1 - t) ** 3 * p + 3 * (1 - t) ** 2 * t * q + 3 * (1 - t) * t * t * r + t**3 * s for p, q, r, s in zip(a, b, c, d)) for t in along]


def stroke(points, half=1.0):
    """A line's edge, with round ends."""
    points = [p for i, p in enumerate(points) if i == 0 or math.dist(p, points[i - 1]) > 1e-6]

    def side(line):
        for i, (x, y) in enumerate(line):
            before, after = line[max(i - 1, 0)], line[min(i + 1, len(line) - 1)]
            turn = math.atan2(after[1] - before[1], after[0] - before[0]) + math.pi / 2
            yield x + half * math.cos(turn), y + half * math.sin(turn)
        for step in range(1, 8):
            yield x + half * math.cos(turn - math.pi * step / 8), y + half * math.sin(turn - math.pi * step / 8)

    return [*side(points), *side(points[::-1])]


def drawn(*edges):
    pen = TTGlyphPen(None)
    for edge in edges:
        area = sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(edge, edge[1:] + edge[:1]))
        # all the same way round, so where they cross stays filled; 24 to the em, y down
        edge = [(round(x * size / 24), round((24 - y) * size / 24)) for x, y in (edge if area > 0 else edge[::-1])]
        pen.moveTo(edge[0])
        for point in edge[1:]:
            pen.lineTo(point)
        pen.closePath()
    return pen.glyph()


def head(x, y, way):
    """An arrowhead with its flat side at x, its corners rounded a little."""
    corners = [((0, -3.2), 6), ((4.4, 0), 10), ((0, 3.2), 2)]
    turns = [(cx + 0.6 * math.cos(math.tau * i / 12), cy + 0.6 * math.sin(math.tau * i / 12)) for (cx, cy), first in corners for i in range(first, first + 5)]
    return [(x + dx * way, y + dy) for dx, dy in turns]


loop = [
    stroke([(3.5, 11.5), (3.5, 10.5), *curve((3.5, 10.5), (3.5, 8), (5, 6.5), (7.5, 6.5)), (17, 6.5)]),
    head(17, 6.5, 1),
    stroke([(20.5, 12.5), (20.5, 13.5), *curve((20.5, 13.5), (20.5, 16), (19, 17.5), (16.5, 17.5)), (7, 17.5)]),
    head(7, 17.5, -1),
]
own = {
    # the heart of a song you kept and the play button's triangle: the outline's outer edge, filled
    "HEART_FULL": outline("heart", only_first=True),
    "PLAY_FULL": outline("play", only_first=True),
    "REPEAT": drawn(*loop),
    "REPEAT_ONCE": drawn(*loop, stroke([(10.9, 10.7), (12.4, 9.8)], 0.8), stroke([(12.4, 9.8), (12.4, 14.2)], 0.8)),
    "SHUFFLE": drawn(
        stroke([(2.5, 17.5), (4, 17.5), *curve((4, 17.5), (11.5, 17.5), (9.5, 6.5), (17, 6.5))]),
        head(17, 6.5, 1),
        stroke([(2.5, 6.5), (4, 6.5), *curve((4, 6.5), (11.5, 6.5), (9.5, 17.5), (17, 17.5))]),
        head(17, 17.5, 1),
    ),
}
for name, glyph in own.items():
    made[name] = glyph
    new[name] = FIRST + len(new)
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
    "//! The app's icons, from Lucide but for the last few, and the logos of other places, which only Phosphor has. Written by `packaging/icons.py`.",
    "",
    "pub use egui_phosphor::regular::{",
    "    DISCORD_LOGO, FACEBOOK_LOGO, GITHUB_LOGO, INSTAGRAM_LOGO, LINKEDIN_LOGO, PATREON_LOGO, PAYPAL_LOGO, REDDIT_LOGO, SOUNDCLOUD_LOGO, SPOTIFY_LOGO,",
    "    TELEGRAM_LOGO, THREADS_LOGO, TIKTOK_LOGO, TWITCH_LOGO, X_LOGO, YOUTUBE_LOGO,",
    "};",
    "",
]
lines += [f'pub const {name}: &str = "\\u{{{new[lucide]:X}}}";' for name, lucide in icons]
lines += [f'pub const {name}: &str = "\\u{{{new[name]:X}}}";' for name in own]
(root / "src/icon.rs").write_text("\n".join(lines) + "\n")
