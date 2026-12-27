#!/bin/bash
# Installs or unpacks one package in a clean container and tries it. usage: container.sh <image> <package file> [test port base]
set -euo pipefail; IMAGE=$1; FILE=$(realpath "$2"); HERE=$(cd "$(dirname "$0")" && pwd); W=$(mktemp -d "$HOME/try-XXXXXX"); mkdir "$W/home"; cp "$FILE" "$W/"; F=$W/$(basename "$FILE"); chmod +x "$F"
echo "== $(basename "$FILE") on $IMAGE"
C=$(docker run -d --rm --network host -v "$W:$W" "$IMAGE" tail -f /dev/null); trap 'docker rm -f $C >/dev/null; sudo rm -rf "$W"' EXIT
inside() { docker exec "$C" "$@"; }
PROGRAM=crabaret-server
case $F in
  *.deb) inside dpkg -i "$F" | tail -1; inside getent passwd crabaret-server;;
  *.rpm) inside rpm -i "$F"; inside getent passwd crabaret-server;;
  *.tar.gz) tar -C "$W" -xzf "$F"; PROGRAM=$(echo "$W"/crabaret-server-*/crabaret-server);;
  *.AppImage) PROGRAM=$F;;
esac
printf '#!/bin/sh\nexec docker exec -u %s -e HOME=%s -e TMDB_API=http://127.0.0.1:9 -e APPIMAGE_EXTRACT_AND_RUN=1 %s %s "$@"\n' "$(id -u):$(id -g)" "$W/home" "$C" "$PROGRAM" > "$W/start"; chmod +x "$W/start"
echo "version $("$W/start" --version)"
python3 -I "$HERE/check.py" "$W/start" "$W/home/.local/share/crabaret" "$W/films"
case $F in
  *.deb) inside dpkg -r crabaret-server >/dev/null; inside sh -c '[ ! -e /usr/lib/crabaret-server ] && [ ! -e /usr/bin/crabaret-server ] && [ -d /var/lib/crabaret-server ]'; inside dpkg --purge crabaret-server >/dev/null 2>&1; inside sh -c '[ ! -e /var/lib/crabaret-server ]'; echo "ok   removed; purge deletes the settings of the service";;
  *.rpm) inside rpm -e crabaret-server; inside sh -c '[ ! -e /usr/lib/crabaret-server ] && [ ! -e /usr/bin/crabaret-server ] && [ -d /var/lib/crabaret-server ]'; echo "ok   removed, the settings of the service stay";;
esac
