#!/bin/sh
# Assemble the website into $1 (default _site): the page, its images and the app's own fonts.
set -e
out=${1:-_site}
mkdir -p "$out/fonts"
cp -r site/index.html site/img "$out/"
cp assets/fonts/*.ttf "$out/fonts/"
