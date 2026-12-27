#!/bin/sh
# The service gets its own user, and is neither started nor turned on
set -e
U=crabaret-server; H=/var/lib/crabaret-server
if ! getent passwd $U >/dev/null; then
  { command -v systemd-sysusers >/dev/null && systemd-sysusers /usr/lib/sysusers.d/$U.conf; } || useradd --system --user-group --home-dir $H --no-create-home --shell /usr/sbin/nologin $U
fi
[ -d $H ] || install -d -m 0700 -o $U -g $U $H
if [ -d /run/systemd/system ]; then systemctl daemon-reload || true; systemctl try-restart $U.service || true; fi
exit 0
