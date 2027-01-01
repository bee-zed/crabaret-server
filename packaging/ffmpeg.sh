#!/bin/sh
# Puts the FFmpeg that a package brings into it, with its licences, or checks what a package holds.
#   ffmpeg.sh <linux|windows> <x86_64|aarch64> <file to make> <licence folder to make>
#   ffmpeg.sh check <linux|windows> <x86_64|aarch64> <file in the package> <licence folder in the package>
# Which build that is, and its sizes and SHA-256, is the table BUILDS in server/src/install.rs: the server takes no other.
# The files are those of FFmpeg's release. With FFMPEG_DIR they are taken from that folder, otherwise downloaded.
# Plain sh: it also runs in the Alpine that builds the container image, and in Git's bash on Windows. It runs no FFmpeg.
set -eu
# The licence files are checked against the release's own list, and the list against this
SUMS_SHA=2ddca6e8225d07334a32e9e977ceeca4298aa63c5cda6d7ae51590c58ebfc4c0
CHECK=; if [ "${1:-}" = check ]; then CHECK=1; shift; fi
[ $# = 4 ] || { echo "usage: ffmpeg.sh [check] <os> <arch> <file> <licence folder>" >&2; exit 2; }
OS=$1; ARCH=$2; FILE=$3; LICENCES=$4
TABLE=$(dirname "$0")/../server/src/install.rs
fail() { echo "ffmpeg.sh: $*" >&2; exit 1; }

# The fields of this system's entry, in the table's order
entry=$(tr -d '\r' < "$TABLE" | awk -v os="$OS" -v arch="$ARCH" '
  /^pub static BUILDS/ { list = 1; next }
  list && /^];/ { exit }
  list && /^ +Build \{/ { split("", f) }
  list && /^ +[a-z0-9_]+: / { k = $1; sub(":", "", k); v = $2; gsub(/[",]/, "", v); f[k] = v }
  list && /^ +},?$/ && f["os"] == os && f["arch"] == arch {
    print f["version"], f["url"], f["packed"], f["packed_sha256"], f["unpacked"], f["sha256"]; exit }')
read -r VERSION URL PACKED PACKED_SHA UNPACKED SHA <<END
$entry
END
[ -n "${SHA:-}" ] || fail "BUILDS in $TABLE has no whole entry for $OS $ARCH"
BASE=${URL%/*}; RELEASE=${URL%/releases/download/*}/releases/tag/${BASE##*/}

case $OS in linux) more=musl-COPYRIGHT.txt;; windows) more=mingw-w64-copyright.txt;; *) fail "no FFmpeg for $OS";; esac
NAMES="COPYING.GPLv2 COPYING.LGPLv2.1 FFmpeg-LICENSE.md x264-COPYING README.txt configure-$OS-$ARCH.txt zlib-LICENSE.txt gcc-runtime-copyright.txt $more"

sha() { sha256sum < "$1" | cut -d' ' -f1; }
# is <file> <size> <SHA-256>
is() { [ -f "$1" ] && [ "$(($(wc -c < "$1")))" = "$2" ] && [ "$(sha "$1")" = "$3" ]; }
# The licence files in a folder are those of the release
licences() {
  [ "$(sha "$1/SHA256SUMS")" = "$SUMS_SHA" ] || fail "SHA256SUMS is not the one of the release"
  for n in $NAMES; do
    [ -f "$1/$n" ] && [ "$(sha "$1/$n")" = "$(awk -v n="$n" '$2 == n { print $1 }' "$1/SHA256SUMS")" ] || fail "$n is missing or not the one of the release"
  done
}

if [ -n "$CHECK" ]; then
  is "$FILE" "$UNPACKED" "$SHA" || fail "$FILE is missing or not the FFmpeg of BUILDS"
  [ "$OS" = windows ] || [ -x "$FILE" ] || fail "$FILE may not be run"
  licences "$LICENCES"; [ -s "$LICENCES/NOTICE.txt" ] || fail "NOTICE.txt is missing"
  echo "ok   FFmpeg ${VERSION%-*} is in the package, with its licences"
  exit 0
fi

T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
# take <name in the release>, into $T
take() {
  if [ -n "${FFMPEG_DIR:-}" ]; then cp "$FFMPEG_DIR/$1" "$T/$1"
  else curl -fsSL --retry 5 -A crabaret-packaging -o "$T/$1" "$BASE/$1"; fi
}
GZ=${URL##*/}; take "$GZ"
is "$T/$GZ" "$PACKED" "$PACKED_SHA" || fail "$GZ is not what BUILDS says"
gzip -dc "$T/$GZ" > "$T/program"
is "$T/program" "$UNPACKED" "$SHA" || fail "$GZ does not unpack into what BUILDS says"
take SHA256SUMS; for n in $NAMES; do take "$n"; done
licences "$T"

mkdir -p "$(dirname "$FILE")" "$LICENCES"
cp "$T/program" "$FILE"; chmod 755 "$FILE"
for n in SHA256SUMS $NAMES; do cp "$T/$n" "$LICENCES/"; done
cat > "$LICENCES/NOTICE.txt" <<END
This package contains FFmpeg ${VERSION%-*} with the x264 encoder. Because x264 is in it, the program
is free software under the GNU General Public License, version 2 or (at your option) any later
version (see COPYING.GPLv2). It is the program crabaret-ffmpeg, which the Crabaret server runs as a
program of its own to convert a film's sound and to make its picture smaller.

It was built by scripts/ffmpeg/build.sh of the main repository, https://github.com/bee-zed/crabaret.
Its complete source, that of x264 and of what is linked into it, and that build script are at
$RELEASE

The other files here are the licences and notices of FFmpeg, of x264 and of what is linked into
it, and how it was configured. SHA256SUMS is that of the release.
END
chmod 755 "$LICENCES"; chmod 644 "$LICENCES"/*
