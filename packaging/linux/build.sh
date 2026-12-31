#!/bin/bash
# Makes the Linux packages from finished programs. usage: packaging/linux/build.sh <x86_64|aarch64> <folder with the two programs and THIRD-PARTY.txt> <web app from web-files.sh> <output folder>
# FFmpeg comes from its release, or from the folder FFMPEG_DIR: see packaging/ffmpeg.sh.
# Runs on x86_64, for either kind of processor. Needs curl and squashfs-free appimagetool's own files, which it downloads and checks.
set -euo pipefail; ARCH=$1; BIN=$(realpath "$2"); WEB=$(realpath "$3"); mkdir -p "$4"; OUT=$(realpath "$4"); [ -z "${FFMPEG_DIR:-}" ] || export FFMPEG_DIR="$(realpath "$FFMPEG_DIR")"; cd "$(dirname "$0")/../.."; . packaging/tools.env
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml); case $ARCH in x86_64) DEB=amd64;; aarch64) DEB=arm64;; *) exit 2;; esac
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT; export SOURCE_DATE_EPOCH; SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}
get() { curl -fsSL --retry 3 -o "$2" "$1"; echo "$3  $2" | sha256sum -c --quiet; }
# The program folder, the same in every package
P=$T/program; mkdir -p "$P"; install -m755 "$BIN/media-server" "$P/"; cp -r "$WEB" "$P/web"; mkdir "$T/licences"; cp LICENSE LICENSE-GPL-3 "$BIN/THIRD-PARTY.txt" "$T/licences/"
packaging/ffmpeg.sh linux "$ARCH" "$P/crabaret-ffmpeg" "$T/licences/ffmpeg"
chmod -R u=rwX,go=rX "$T"

# .tar.gz: unpack and start
D=$T/crabaret-server-$VERSION; mkdir "$D"; cp -r "$P" "$D/program"; cp -r "$T/licences" "$D/licences"; install -m755 "$BIN/crabaret-server" "$D/"; sed "s/@VERSION@/$VERSION/" packaging/linux/README.txt > "$D/README.txt"; chmod 644 "$D/README.txt"
tar -C "$T" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$SOURCE_DATE_EPOCH" -cf - "$(basename "$D")" | gzip -n9 > "$OUT/crabaret-server-$VERSION-linux-$ARCH.tar.gz"

# AppImage: one file. Its runtime needs no other files on the computer.
A=$T/AppDir; mkdir -p "$A/usr/share/icons/hicolor/256x256/apps"; cp -r "$P" "$A/program"; cp -r "$T/licences" "$A/licences"; install -m755 "$BIN/crabaret-server" "$A/AppRun"
cp packaging/linux/crabaret-server.desktop "$A/"; cp packaging/icons/crabaret-server.png "$A/"; cp packaging/icons/crabaret-server.png "$A/usr/share/icons/hicolor/256x256/apps/"; ln -s crabaret-server.png "$A/.DirIcon"
get "$APPIMAGETOOL_URL" "$T/tool" "$APPIMAGETOOL_SHA"; S=RUNTIME_SHA_$ARCH; get "$RUNTIME_URL/runtime-$ARCH" "$T/runtime" "${!S}"; chmod +x "$T/tool"
( cd "$T"; ARCH=$ARCH APPIMAGE_EXTRACT_AND_RUN=1 ./tool --no-appstream --runtime-file runtime AppDir "$OUT/crabaret-server-$VERSION-$ARCH.AppImage" )

# .deb and .rpm: also with a service, which is off at first
get "$NFPM_URL" "$T/nfpm.tgz" "$NFPM_SHA"; mkdir "$T/nfpm"; tar -xzf "$T/nfpm.tgz" -C "$T/nfpm" nfpm
sed "s#\${T}#$T#; s#\${BIN}#$BIN#; s#\${DEB}#$DEB#; s#\${VERSION}#$VERSION#" packaging/linux/nfpm.yaml > "$T/nfpm.yaml"
for k in deb rpm; do "$T/nfpm/nfpm" package -f "$T/nfpm.yaml" -p $k -t "$OUT/"; done
ls -l "$OUT"
