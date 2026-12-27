#!/bin/sh
if [ -d /run/systemd/system ]; then systemctl daemon-reload || true; fi
# Settings and users stay, unless somebody asks to purge them
if [ "$1" = purge ]; then rm -rf /var/lib/crabaret-server; fi
exit 0
