#!/bin/bash
# Tries a container image the way deploy/compose.yaml runs it. Needs Docker. usage: image.sh <image>
set -euo pipefail; I=$1; HERE=$(cd "$(dirname "$0")" && pwd); W=$(mktemp -d "$HOME/image-XXXXXX"); mkdir "$W/media"; V=crabaret-try-$$
echo "== $I, $(docker image inspect "$I" --format '{{.Os}}/{{.Architecture}}, {{.Size}} bytes')"; docker volume create "$V" >/dev/null
trap 'docker rm -f $V >/dev/null 2>&1 || true; docker volume rm -f $V >/dev/null; rm -rf "$W"' EXIT
RUN="docker run -e TMDB_API=http://127.0.0.1:9 --network host --read-only --cap-drop ALL -v $V:/data -v $W/media:/media:ro"
# Docker takes the stopped container away a little later, and its name is free only then
STOP="docker stop -t 20 $V && timeout 30 sh -c 'while docker container inspect $V >/dev/null 2>&1; do sleep 0.2; done'"
ARCH=$(docker image inspect "$I" --format '{{.Architecture}}' | sed 's/amd64/x86_64/; s/arm64/aarch64/'); X=$(docker create "$I")
docker cp "$X:/usr/local/bin/crabaret-ffmpeg" "$W/crabaret-ffmpeg"; docker cp "$X:/usr/share/licenses/crabaret/ffmpeg" "$W/licences"; docker rm "$X" >/dev/null
"$HERE/../ffmpeg.sh" check linux "$ARCH" "$W/crabaret-ffmpeg" "$W/licences"
python3 -I "$HERE/plain.py" 16192 "$W/media" /media "$RUN --rm -i $I --add-user anna" "$RUN -d --rm --name $V $I" "$STOP"
P=$(docker run --rm --entrypoint sh "$I" -c 'id -u; ls /usr/share/licenses/crabaret /usr/share/crabaret/web/index.html* | tr "\n" " "'); echo "user and files: $P"; grep -q "^1000" <<<"$P"; grep -q THIRD-PARTY.txt <<<"$P"
eval "$RUN -d --rm --name $V $I" >/dev/null; sleep 2; docker exec "$V" sh -c "$(docker image inspect "$I" --format '{{index .Config.Healthcheck.Test 1}}')"; echo "ok   its own health check"
