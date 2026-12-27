#!/bin/sh
# Rebuild the se project from the generated files. Refuses to run over an existing one.
# usage: tools/load.sh <jellyfin source> <jellyfin.db>
set -e
[ -e .se ] && { echo ".se exists; move it away first"; exit 1; }
O=$(mktemp -d); python3 tools/make_batch.py "$1" "$2" "$O"
se init --system "Jellyfin-compatible server" >/dev/null
for f in "$O"/1-base.txt "$O"/2-api.txt "$O"/3-messages.txt spec/rules-and-issues.batch; do echo "$f: $(se batch < "$f" 2>&1 | cut -c1-90 | tail -1)"; done
python3 tools/link_contracts.py
