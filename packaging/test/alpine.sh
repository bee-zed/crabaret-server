#!/bin/bash
# Tries the .tar.gz, and the files of a container image, in a plain Alpine without root, containers or systemd: with proot, as apps for
# Android do that run Linux programs. Needs curl and, for the image, Docker. usage: alpine.sh <x86_64|aarch64> <package.tar.gz> [image]
set -euo pipefail; ARCH=$1; TGZ=$(realpath "$2"); IMAGE=${3:-}; HERE=$(cd "$(dirname "$0")" && pwd); . "$HERE/../tools.env"; W=$(mktemp -d "$HOME/alpine-XXXXXX"); trap 'chmod -R u+w "$W"; rm -rf "$W"' EXIT
get() { curl -fsSL --retry 3 -o "$2" "$1"; echo "$3  $2" | sha256sum -c --quiet; }
S=ALPINE_SHA_$ARCH; get "$ALPINE_URL/$ARCH/alpine-minirootfs-$ALPINE-$ARCH.tar.gz" "$W/a.tgz" "${!S}"
# Not the one from Ubuntu: 5.1 crashes with newer kernels on ARM
S=PROOT_SHA_$ARCH; get "$PROOT_URL-$ARCH-static" "$W/proot" "${!S}"; chmod +x "$W/proot"
 mkdir "$W/root" "$W/films"; tar -C "$W/root" -xzf "$W/a.tgz"; mkdir "$W/root/films" "$W/root/opt/c"; tar -C "$W/root/opt/c" --strip-components=1 -xzf "$TGZ"
IN="env -i PATH=/usr/bin:/bin:/usr/sbin:/sbin HOME=/root TMDB_API=http://127.0.0.1:9 $W/proot -0 -b /dev -b /proc -b $W/films:/films -w /"
echo "== $(basename "$TGZ") in Alpine with proot: $($IN -r "$W/root" /bin/cat /etc/alpine-release)"
"$HERE/../ffmpeg.sh" check linux "$ARCH" "$W/root/opt/c/program/crabaret-ffmpeg" "$W/root/opt/c/licences/ffmpeg"
C="$IN -r $W/root /opt/c/crabaret-server"; python3 -I "$HERE/plain.py" 16192 "$W/films" /films "$C --add-user anna" "$C --quiet" "$C --stop"
if [ -n "$IMAGE" ]; then
  echo "== the files of $IMAGE with proot"; X=$(docker create "$IMAGE"); mkdir "$W/image"; docker export "$X" | tar -C "$W/image" -xf - 2>/dev/null; docker rm "$X" >/dev/null; mkdir -p "$W/image/films"; rm -rf "$W/films/Films"
  "$HERE/../ffmpeg.sh" check linux "$ARCH" "$W/image/usr/local/bin/crabaret-ffmpeg" "$W/image/usr/share/licenses/crabaret/ffmpeg"
  C="$IN -r $W/image /usr/local/bin/media-server --data /data --web /usr/share/crabaret/web --port 8097"; python3 -I "$HERE/plain.py" 8097 "$W/films" /films "$C --add-user anna" "exec $C" "pkill -TERM -f '^/usr/local/bin/media-server .*--port 8097'"
fi
