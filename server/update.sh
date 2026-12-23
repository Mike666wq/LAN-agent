#!/bin/bash
set -euo pipefail
umask 077
cd /opt/mihomo-migrate
exec 9>/run/mihomo-update.lock
flock -n 9
/usr/bin/python3 gen-config.py
if systemctl is-active --quiet mihomo.service; then
    systemctl reload mihomo.service
else
    systemctl start mihomo.service
fi
