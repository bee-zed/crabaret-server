#!/bin/bash
# Builds the media server for Android phones into android/app/src/main/jniLibs. Needs the Android NDK.
set -euo pipefail; cd "$(dirname "$0")/.."
NDK=${ANDROID_NDK_HOME:-$HOME/Android/Sdk/ndk/28.2.13676358}; BIN=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin
CARGO=${CARGO:-$HOME/.cargo/bin/cargo}; API=26; OUT=${CARGO_TARGET_DIR:-target}; export PATH=$(dirname "$CARGO"):$PATH
# The program carries the names of source files, for messages about mistakes. The builder's home folder is nobody's business.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME/.cargo/registry/src=cargo --remap-path-prefix=$PWD=crabaret --remap-path-prefix=$HOME=home"
SHORT="-ffile-prefix-map=$HOME/.cargo/registry/src=cargo -ffile-prefix-map=$PWD=crabaret -ffile-prefix-map=$HOME=home"
one() { # rust target, clang target, Android folder
  local env=${1//-/_}
  export "CFLAGS_$env=$SHORT" "CC_$env=$BIN/$2$API-clang" "AR_$env=$BIN/llvm-ar" "CARGO_TARGET_$(echo "$env" | tr a-z A-Z)_LINKER=$BIN/$2$API-clang"
  "$CARGO" build --release -p media-server --target "$1"
  mkdir -p "android/app/src/main/jniLibs/$3"; cp "$OUT/$1/release/media-server" "android/app/src/main/jniLibs/$3/libmedia_server.so"
  if grep -aqF "$HOME" "android/app/src/main/jniLibs/$3/libmedia_server.so"; then echo "The program for $3 still names $HOME"; exit 1; fi
}
one aarch64-linux-android aarch64-linux-android arm64-v8a
one armv7-linux-androideabi armv7a-linux-androideabi armeabi-v7a
# For the page Licences in the app
L=android/app/src/main/assets/licences; mkdir -p "$L"; cp LICENSE "$L/gpl-2.txt"; cp LICENSE-GPL-3 "$L/gpl-3.txt"
python3 -I packaging/licences.py aarch64-linux-android,armv7-linux-androideabi "$L/app.txt" media-server
ls -l android/app/src/main/jniLibs/*/
