#!/bin/bash
# The steps of the builds on GitHub, for .github/workflows/desktop.yml here and release.yml in the repository crabaret. Changes the computer it runs on.
#   ci.sh web <source of the web app> <web.tgz>             ci.sh packages <web.tgz> <folder with programs-x86_64 and programs-aarch64> <folder>
#   ci.sh programs <x86_64|aarch64> <folder>                ci.sh try <x86_64|aarch64> <folder with the packages> [folder for pictures]
#   ci.sh image <x86_64|aarch64> <web.tgz> <image.tar.gz>                 ci.sh alpine <x86_64|aarch64> <folder with the packages> <image.tar.gz>
set -euo pipefail; WHAT=$1; shift; A=(); for a in "$@"; do A+=("$(realpath -m "$a")"); done; cd "$(dirname "$0")/.."; . packaging/tools.env; bad=0
version() { sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml; }
# Goes on after a failure, so that one run shows all of them
t() { "$@" 2>&1 | { grep -vE '^ok ' || true; }; [ "${PIPESTATUS[0]}" = 0 ] || { echo "FAILED: $*"; bad=1; }; }
case $WHAT in
web)
  cd "${A[0]}"; npm ci --no-audit --no-fund; npm run build:production 2>&1 | tail -5; T=$(mktemp -d); "$OLDPWD/scripts/web-files.sh" dist "$T/web"; tar -C "$T" -czf "${A[1]}" web; ls -l "${A[1]}";;
programs)
  TARGET=$1-unknown-linux-musl; O=${A[1]}; mkdir -p "$O"; rustup toolchain install "$RUST" --profile minimal --target "$TARGET"; rustup default "$RUST"
  sudo apt-get update -q >/dev/null; sudo apt-get install -yq musl-tools >/dev/null
  cargo test --locked --workspace --target "$TARGET"; cargo build --release --locked --workspace --target "$TARGET"
  cp "target/$TARGET/release/"{media-server,crabaret-server} "$O/"; python3 -I packaging/licences.py "$TARGET" "$O/THIRD-PARTY.txt"; ls -l "$O"
  for f in media-server crabaret-server; do if readelf -d "$O/$f" | grep NEEDED || readelf -l "$O/$f" | grep INTERP; then echo "$f needs other files"; exit 1; fi; done
  [ "$("$O/media-server" --version)" = "$(version)" ];;
packages)
  T=$(mktemp -d); tar -C "$T" -xzf "${A[0]}"; for a in x86_64 aarch64; do packaging/linux/build.sh $a "${A[1]}/programs-$a" "$T/web" "${A[2]}"; done;;
try)
  O=${A[1]}; case $1 in
  x86_64)
    if [ -n "${3:-}" ]; then
      sudo apt-get update -q >/dev/null; sudo apt-get install -yq --no-install-recommends xvfb xdotool zenity imagemagick x11-apps >/dev/null
      T=$(mktemp -d); mkdir -p "${A[2]}"; tar -C "$T" -xzf "$O"/*-linux-x86_64.tar.gz; t packaging/test/window.sh "$T"/*/crabaret-server "${A[2]}/linux.png"
    fi
    DEB=amd64; ON="deb=debian:10 deb=ubuntu:26.04 rpm=centos:7 rpm=fedora:43 AppImage=centos:7 AppImage=debian:13 tar.gz=ubuntu:16.04 tar.gz=alpine:3.23";;
  aarch64) DEB=arm64; ON="deb=debian:10 rpm=fedora:43 AppImage=debian:12 tar.gz=ubuntu:18.04 tar.gz=alpine:3.23";;
  esac
  t packaging/test/service.sh "$O"/*_$DEB.deb
  for i in $ON; do case $i in deb=*) f=$(echo "$O"/*_$DEB.deb);; *) f=$(echo "$O"/crabaret-server*"$1.${i%%=*}");; esac; t packaging/test/container.sh "${i#*=}" "$f"; done
  exit $bad;;
image)
  T=$(mktemp -d); tar -C "$T" -xzf "${A[1]}"; TAG=crabaret-server:$(version); ENGINE=docker JOBS=$(nproc) scripts/build-image.sh "$T/web" "linux/$([ "$1" = x86_64 ] && echo amd64 || echo arm64)" "$TAG"
  t packaging/test/image.sh "$TAG"; [ $bad = 0 ] || exit 1; docker save "$TAG" | gzip -n6 > "${A[2]}"; ls -l "${A[2]}";;
alpine)
  docker load -q -i "${A[2]}"
  packaging/test/alpine.sh "$1" "$(echo "${A[1]}"/*-linux-"$1".tar.gz)" "crabaret-server:$(version)";;
*) echo "ci.sh does not know $WHAT"; exit 2;;
esac
