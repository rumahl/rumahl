#!/bin/sh
# Prepare the persistent data tree after /var is mounted and before the /user
# and /apps bind mounts start. A fresh data partition has no directories yet,
# and devices from before the /user rename may still carry /var/home.
set -eu
if [ -d /var/home ] && [ ! -e /var/user ]; then
    mv /var/home /var/user
fi
mkdir -p /var/user /var/apps
# Root-owned A/B update control state and pre-update database snapshots.
mkdir -p /var/lib/rumahl-update
chown root:root /var/lib/rumahl-update
chmod 700 /var/lib/rumahl-update
# Keep /user listable and traversable for local Linux login users while the
# platform service keeps group write access to create new homes. Home folders
# themselves stay private (ACL only for owner and platform service).
chmod 2775 /var/user
chmod 2770 /var/apps
