#!/bin/sh
# Only when it is removed, not when a newer version takes its place ("upgrade" on Debian, 1 on Fedora)
case "$1" in remove|0) if [ -d /run/systemd/system ]; then systemctl disable --now crabaret-server.service || true; fi;; esac
exit 0
