#!/bin/bash
# Builds the signed phone apps. For the Play Store, which updates its apps itself: build-apk.sh -Pstore :app:assembleRelease. Run build-android-server.sh and pack-web.sh first. Set GRADLE and JAVA_HOME if the defaults do not fit.
set -euo pipefail; cd "$(dirname "$0")/../android"
export JAVA_HOME=${JAVA_HOME:-$(ls -d "$HOME"/.jdks/jdk-21* | head -1)}
GRADLE=${GRADLE:-$(ls "$HOME"/.gradle/wrapper/dists/gradle-8.14-all/*/gradle-8.14/bin/gradle | head -1)}
for f in licences/app.txt licences/gpl-3.txt modules/media/web.zip; do [ -s "app/src/main/assets/$f" ] || { echo "$f is missing. Run build-android-server.sh and pack-web.sh first."; exit 1; }; done
unzip -l app/src/main/assets/modules/media/web.zip licences.txt > /dev/null || { echo "The web app has no list of licences. Build it again."; exit 1; }
"$GRADLE" --offline --no-daemon -q -PperAbi "${@:-:app:assembleRelease}"
ls -l app/build/outputs/apk/release/*.apk
