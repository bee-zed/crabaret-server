#!/bin/bash
# Builds tool.rs for the laptop and for 64-bit phones. usage: build-tool.sh <folder for the results>
set -euo pipefail; H=$(dirname "$(readlink -f "$0")"); O=${1:-$HOME/.local/share/jellyfin-dev/bench/v2}; mkdir -p "$O"; R=${RUSTC:-$HOME/.cargo/bin/rustc}
N=${ANDROID_NDK_HOME:-$HOME/Android/Sdk/ndk/28.2.13676358}/toolchains/llvm/prebuilt/linux-x86_64/bin
"$R" --edition 2021 -C opt-level=3 -C strip=symbols -o "$O/tool-linux" "$H/tool.rs"
"$R" --edition 2021 -C opt-level=3 -C strip=symbols --target aarch64-linux-android -C linker="$N/aarch64-linux-android26-clang" -C target-feature=+crt-static -o "$O/tool-arm64" "$H/tool.rs"
ls -l "$O"/tool-*; file "$O/tool-arm64"
