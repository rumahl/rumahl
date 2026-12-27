#!/bin/sh
# Existing provisioned devices upgraded from an image without an RRE password
# get a fresh independent recovery password once. New devices choose it in the
# web setup panel; this service is skipped while the device is unprovisioned
# and whenever the verifier already exists.
set -eu

state=/var/lib/rumahl
auth_file="$state/recovery-auth.json"
marker="$state/.provisioned"
[ -e "$marker" ] || exit 0
[ -s "$auth_file" ] && exit 0
console="${RUMAHL_FIRST_BOOT_CONSOLE:-/dev/console}"

mkdir -p "$state"
chmod 700 "$state" 2>/dev/null || true
password="$(RUMAHL_RECOVERY_AUTH_FILE="$auth_file" \
    /usr/bin/rumahl-platform-service generate-recovery-password)"
if id rumahl-platform >/dev/null 2>&1; then
    chown rumahl-platform:rumahl-web "$auth_file"
else
    chown root:rumahl-web "$auth_file" 2>/dev/null || true
fi
chmod 640 "$auth_file"

if [ -w "$console" ]; then
    printf '\n\nRRE recovery password: %s\n' "$password" >"$console" 2>/dev/null || true
    printf 'Save this password now. It is required to open the Recovery Environment when rumahl OS cannot be used.\n\n' >"$console" 2>/dev/null || true
fi
unset password

logger -t rumahl-recovery "Recovery Environment password provisioned; reset it from a console or administrative host if it was not saved." 2>/dev/null || true
