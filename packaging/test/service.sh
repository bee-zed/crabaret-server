#!/bin/bash
# Tries the .deb and its service on this computer, which must be a throw-away one with systemd. usage: service.sh <package.deb>
set -euo pipefail; DEB=$(realpath "$1"); HERE=$(cd "$(dirname "$0")" && pwd); U=http://127.0.0.1:16192
yes_() { echo "ok   $1"; }; no_() { echo "FAIL $1"; journalctl -u crabaret-server --no-pager | tail -20; exit 1; }; is() { local n=$1; shift; if "$@"; then yes_ "$n"; else no_ "$n"; fi; }; not() { ! "$@"; }; soon() { for _ in $(seq 40); do if curl -fsS -o /dev/null "$1/health" 2>/dev/null; then return 0; fi; sleep 0.25; done; return 1; }
sudo apt-get install -y --no-install-recommends "$DEB" >/dev/null
is "off after installing" not systemctl is-enabled --quiet crabaret-server; is "not running after installing" not systemctl is-active --quiet crabaret-server
echo "pw1234" | sudo crabaret-server --add-user anna
sudo systemctl enable --now crabaret-server; for _ in $(seq 50); do curl -fsS $U/health >/dev/null 2>&1 && break; sleep 0.2; done
is "answers" curl -fsS -o /dev/null $U/health; is "its own user" test "$(ps -o euid= -p "$(systemctl show -p MainPID --value crabaret-server)" | tr -d " ")" = "$(id -u crabaret-server)"
is "settings closed to others" test "$(sudo stat -c '%a %U' /var/lib/crabaret-server)" = "700 crabaret-server"
A='MediaBrowser Client="t", Device="t", DeviceId="t", Version="1"'; T=$(curl -fsS $U/Users/AuthenticateByName -H "Authorization: $A" -H 'Content-Type: application/json' -d '{"Username":"anna","Pw":"pw1234"}' | python3 -c 'import json,sys; print(json.load(sys.stdin)["AccessToken"])')
# The package brings FFmpeg, and it has to pass inside the service's confinement
converter() { curl -fsS $U/Crabaret/Converter -H "Authorization: $A, Token=\"$T\""; }; for _ in $(seq 100); do C=$(converter); if ! grep -q '"State":"testing"' <<<"$C"; then break; fi; sleep 0.25; done
is "the service has the included converter ready" grep -q '"Source":"included"' <<<"$C"; is "and it is ready" grep -q '"State":"ready"' <<<"$C"
is "the included converter converts pictures" grep -q '"Pictures":true' <<<"$C"
sudo mkdir -p "/srv/films/Größe (2001)"; sudo cp "$HERE/clip.mp4" "/srv/films/Größe (2001)/"; post() { curl -fsS $U/Crabaret/Settings -H "Authorization: $A, Token=\"$T\"" -H 'Content-Type: application/json' -d "$1"; }
post '{"libraries":[{"name":"Films","kind":"movies","path":"/srv/films"}]}' >/dev/null; sleep 1
is "finds a film" grep -q 'Größe' <(curl -fsS "$U/Items?recursive=true&includeItemTypes=Movie" -H "Authorization: $A, Token=\"$T\"")
P=$(systemctl show -p MainPID --value crabaret-server); inside() { sudo nsenter -t "$P" -m "$@" 2>/dev/null; }; is "can write in its own folder" inside touch /var/lib/crabaret-server/x; is "but not elsewhere, not even as root" not inside touch /srv/films/x; is "nor in the system" not inside touch /etc/x; sudo rm /var/lib/crabaret-server/x
post '{"port":8123}' >/dev/null; is "a new port starts it again" soon http://127.0.0.1:8123; is "with a new process" test "$P" != "$(systemctl show -p MainPID --value crabaret-server)"
curl -fsS http://127.0.0.1:8123/Crabaret/Settings -H "Authorization: $A, Token=\"$T\"" -H 'Content-Type: application/json' -d '{"port":16192}' >/dev/null; is "and back" soon $U; is "the person's own start shows the service" crabaret-server --quiet; is "and starts no second one" test ! -e "$HOME/.local/share/crabaret/lock"
sudo dpkg -i "$DEB" >/dev/null; is "runs on after an update" soon $U
systemd-analyze security crabaret-server --no-pager 2>/dev/null | tail -1
sudo systemctl stop crabaret-server; is "stops well" test "$(systemctl show -p Result --value crabaret-server)" = success; sudo systemctl start crabaret-server; sleep 1
sudo apt-get remove -y crabaret-server >/dev/null; is "stopped by removing" not curl -fsS -o /dev/null $U/health; is "keeps the settings" sudo test -f /var/lib/crabaret-server/server.db; is "leaves the films" test -f "/srv/films/Größe (2001)/clip.mp4"
