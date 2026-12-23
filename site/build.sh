#!/bin/sh
# Assemble the website into $1 (default _site): the page, its styles, scripts, media and the app's own fonts.
set -e
out=${1:-_site}
mkdir -p "$out/fonts"
cp -r site/index.html site/style.css site/player.js site/img site/media "$out/"
cp assets/fonts/Bricolage-*.ttf assets/fonts/InstrumentSerif.ttf assets/fonts/DMMono.ttf "$out/fonts/"
