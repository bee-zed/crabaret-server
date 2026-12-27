#!/bin/bash
# Packs a production build of the web app for the phone app. usage: pack-web.sh <folder with the build>
set -euo pipefail; SRC=$(realpath "$1"); cd "$(dirname "$0")"; OUT=$(realpath ../android/app/src/main/assets/modules/media)/web.zip
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; ./web-files.sh "$SRC" "$T/web"; cd "$T/web"
rm -f "$OUT"; zip -q -r -9 -n .gz:.png:.woff2:.webp:.jpg "$OUT" .; ls -l "$OUT"
