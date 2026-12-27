#!/bin/bash
# Tests the part of the phone app that reads the update file and downloads, on this computer. usage: check-installer.sh   JSON_JAR: org.json for a computer
# What needs a phone is not in here: the package's name, version and signature, and Android's installer.
set -euo pipefail; cd "$(dirname "$0")/.."
export JAVA_HOME=${JAVA_HOME:-$(ls -d "$HOME"/.jdks/jdk-21* | head -1)}; JSON_JAR=${JSON_JAR:-$(find "$HOME/.gradle" "$HOME/.m2" -name 'json-20*.jar' 2>/dev/null | head -1 || true)}
T=$(mktemp -d); node scripts/installer/serve.mjs 8094 "$T/asked" & S=$!; trap 'kill $S; rm -rf "$T"' EXIT
"$JAVA_HOME/bin/javac" -d "$T/c" -cp "$JSON_JAR" android/app/src/updates/java/com/crabaret/hub/Release.java scripts/installer/ReleaseTest.java
"$JAVA_HOME/bin/java" -cp "$T/c:$JSON_JAR" com.crabaret.hub.ReleaseTest 8094 "$T"
[ "$(cut -d'|' -f1 "$T/asked" | sort -u)" = media-server ] && echo "ok   it does not say what kind of phone it is" || { echo "FAIL user agent"; sort -u "$T/asked"; exit 1; }
