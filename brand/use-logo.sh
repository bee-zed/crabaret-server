#!/bin/bash
# Puts one of the logo concepts into the web app and both phone apps. usage: use-logo.sh m_phone_peek   (see concepts/)
# COLOR: close to the blue of the user interface (--ui-accent-ink), light enough for dark screens
set -euo pipefail; cd "$(dirname "$0")"; N=$1; COLOR=${COLOR:-#35B8F0}; RENDER="python3 $HOME/.claude/skills/logo-design/scripts/render_png.py"
WEB=../jellyfin-web/src/assets/brand; APP=../crabaret-server/android/app/src/main/res; mkdir -p "$WEB/favicons" "$APP/drawable-nodpi" out
CLIENT=../crabaret-android/app/src/main/res; mkdir -p "$CLIENT/drawable-nodpi"
sed "s/#FF5A3C/$COLOR/g" concepts/$N-coral.svg > out/mark.svg; C=out/mark.svg
S=concepts/$N-small-coral.svg; [ -f "$S" ] || S=concepts/$N-coral.svg
sed "s/#FF5A3C/$COLOR/g" "$S" > out/small.svg
sed 's/#FF5A3C/#FFFFFF/g' concepts/$N-lockup-coral.svg > out/lockup-white.svg
sed 's/#FF5A3C/#FFFFFF/g' "$S" > out/mark-white.svg
sed 's/#FF5A3C/#0B0C0E/g' concepts/$N-coral.svg > out/mark-ink.svg
$RENDER $C -o $WEB/icon-transparent.png --size 512
$RENDER out/lockup-white.svg -o $WEB/banner-light.png --width 1000 --height 256
$RENDER concepts/$N-lockup.svg -o $WEB/banner-dark.png --width 1000 --height 256
for s in 72 114 144 512; do $RENDER $C -o $WEB/favicons/touchicon$s.png --size $s --padding 0.14 --bg '#0B0C0E'; done
$RENDER $C -o $WEB/favicons/touchicon.png --size 180 --padding 0.14 --bg '#0B0C0E'
$RENDER out/small.svg --ico $WEB/favicons/favicon.ico --ico-sizes 16 32 48
$RENDER $C -o $APP/drawable-nodpi/icon_fg.png --size 432 --padding 0.22
$RENDER out/mark-white.svg -o $APP/drawable-nodpi/status.png --size 96
# The app for watching: the same mark, dark on blue, so the two apps can be told apart
$RENDER out/mark-ink.svg -o $CLIENT/drawable-nodpi/icon_fg.png --size 432 --padding 0.22
$RENDER $C -o $CLIENT/drawable-nodpi/logo.png --size 256
$RENDER out/mark-white.svg -o $CLIENT/drawable-nodpi/status.png --size 96
echo "$N $COLOR" > out/in-use
