#!/bin/bash
# Tries the window that people see on Linux, on a screen that exists only in memory. Needs xvfb, xdotool and zenity. usage: window.sh <start program> <picture>
set -euo pipefail; PROGRAM=$(realpath "$1"); PIC=$2; W=$(mktemp -d "$HOME/window-XXXXXX"); export HOME=$W TMDB_API=http://127.0.0.1:9; unset WAYLAND_DISPLAY
mkdir "$W/bin"; printf '#!/bin/sh\necho "$1" >> "%s/opened"\n' "$W" > "$W/bin/xdg-open"; chmod +x "$W/bin/xdg-open"; export PATH=$W/bin:$PATH; touch "$W/opened"
Xvfb :77 -screen 0 900x500x24 >/dev/null 2>&1 & X=$!; export DISPLAY=:77; trap 'kill $X; rm -rf "$W"' EXIT; sleep 1
until_() { for _ in $(seq 100); do if "$@" >/dev/null 2>&1; then return 0; fi; sleep 0.1; done; echo "FAIL $*"; cat "$W/said"; exit 1; }
opened() { [ "$(wc -l < "$W/opened")" = "$1" ]; }; shows() { xdotool search --onlyvisible --name 'Crabaret Server'; }; gone() { ! kill -0 "$P" 2>/dev/null; }
setsid "$PROGRAM" </dev/null >"$W/said" 2>&1 & P=$!
until_ shows; until_ opened 1; echo "ok   a window, and the browser at $(sed 's/Start.*/Start\/.../' "$W/opened")"; sleep 1; import -window root "$PIC" || true
"$PROGRAM" </dev/null 2>/dev/null; until_ opened 2; echo "ok   a second start opens the browser again"
xdotool search --onlyvisible --name 'Crabaret Server' windowfocus --sync key Return; until_ opened 3; until_ shows; echo "ok   its button opens the browser, and the window stays"; sleep 1
xdotool search --onlyvisible --name 'Crabaret Server' windowfocus --sync key Escape; until_ gone; echo "ok   closing it stops the server"; tail -1 "$W/.local/share/crabaret/server.log" | grep "asked to stop"
setsid "$PROGRAM" </dev/null >"$W/said" 2>&1 & P=$!; until_ shows; "$PROGRAM" --stop; until_ gone; sleep 0.5; if shows >/dev/null; then echo "FAIL the window stays"; exit 1; fi; echo "ok   --stop closes the window too"
