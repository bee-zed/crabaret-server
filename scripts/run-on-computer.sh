#!/bin/bash
# Runs the server on this computer. usage: scripts/run-on-computer.sh <folder with films> [port]
# The first time it asks for a user name and password. Settings and users are kept in ~/.local/share/crabaret. Stop with Ctrl+C.
set -euo pipefail; FILMS=$(realpath "${1:?Say which folder holds your films}"); PORT=${2:-8090}; cd "$(dirname "$0")/.."
D=${CRABARET_DATA:-$HOME/.local/share/crabaret}; WEB=${CRABARET_WEB:-../jellyfin-web/dist}
CARGO=$(command -v cargo || echo "$HOME/.cargo/bin/cargo")
[ -f "$WEB/index.html" ] || { echo "The web app is not built yet. In jellyfin-web, run: npm run build:production"; exit 1; }
"$CARGO" build --profile fast -p media-server
umask 077; mkdir -p "$D"
if [ ! -f "$D/config.json" ]; then
  read -rp "Name for your user: " NAME; read -rsp "Password: " PASS; echo
  printf '%s\n' "$PASS" | target/fast/media-server --data "$D" --add-user "$NAME"
  python3 -c 'import json,sys; print(json.dumps({"port": int(sys.argv[2]), "libraries": [{"name": "Films", "kind": "movies", "path": sys.argv[1]}]}, indent=2))' "$FILMS" "$PORT" > "$D/config.json"
fi
echo "Open http://localhost:$PORT in your browser. Stop with Ctrl+C."
exec target/fast/media-server --data "$D" --web "$WEB" --port "$PORT"
