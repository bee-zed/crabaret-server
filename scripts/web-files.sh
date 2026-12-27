#!/bin/bash
# Makes the web app's folder as the server wants it, from a production build. usage: web-files.sh <folder with the build> <new folder>
# A folder that this script made is only copied.
# Large files are carried compressed only. Readers for books, comics and styled subtitles are left out: this server has none of those yet.
set -euo pipefail; SRC=$(realpath "$1"); [ -f "$SRC/index.html" ] || [ -f "$SRC/index.html.gz" ] || { echo "No web app in $SRC. In jellyfin-web, run: npm run build:production"; exit 1; }
rm -rf "$2"; mkdir -p "$2"; cp -r "$SRC/." "$2/"; cd "$2"
if [ -f index.html.gz ] && [ ! -f index.html ]; then exit 0; fi
rm -f libraries/subtitles-octopus-worker* libraries/libarchive* libraries/pdf.worker*; find . -name '*.map' -delete -o -name '*.gz' -delete
# Devices have their own fonts for Chinese, Japanese and Korean; the page falls back to them
rm -f noto-sans-{jp,kr,sc,tc,hk}-*.woff2
find . -type f -size +1k \( -name '*.js' -o -name '*.css' -o -name '*.html' -o -name '*.json' -o -name '*.svg' -o -name '*.wasm' -o -name '*.ttf' \) -print0 | xargs -0 -P4 -n50 gzip -n9
