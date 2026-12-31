#!/bin/bash
# Builds the container image. usage: scripts/build-image.sh <production web build> [platform] [tag]
#   scripts/build-image.sh ../crabaret-web/dist
#   scripts/build-image.sh ../crabaret-web/dist linux/arm64 crabaret-server:arm64
# Works with Podman or Docker (ENGINE=docker). More compilers at once: JOBS=8. More options for the build: BUILD_ARGS="..."
# The image gets FFmpeg from its release on GitHub. With Podman, a copy of the release in a folder can be used instead:
# BUILD_ARGS="-v /that/folder:/ffmpeg:ro --build-arg FFMPEG_DIR=/ffmpeg"
set -euo pipefail; SRC=$(realpath "${1:?Say where the production build of the web app is}"); PLATFORM=${2:-linux/$(uname -m | sed 's/x86_64/amd64/; s/aarch64/arm64/')}; TAG=${3:-crabaret-server:local}
cd "$(dirname "$0")/.."; ENGINE=${ENGINE:-$(command -v podman >/dev/null && echo podman || echo docker)}
scripts/web-files.sh "$SRC" deploy/web
# Podman's own format has no health check, Docker's has
FORMAT=(); [ "$(basename "$ENGINE")" != podman ] || FORMAT=(--format docker)
# shellcheck disable=SC2086
nice "$ENGINE" build "${FORMAT[@]}" --platform "$PLATFORM" --build-arg "JOBS=${JOBS:-2}" ${BUILD_ARGS:-} -f deploy/Dockerfile -t "$TAG" .
"$ENGINE" image inspect "$TAG" --format '{{.Architecture}} {{.Size}} bytes'
