#!/bin/sh
# Re-apply a saved static network configuration after boot.
#
# The root filesystem is read-only and /run is volatile, so the configuration
# is stored on the data disk by rumahl-host-config and copied into
# systemd-networkd's runtime directory here. A device left on DHCP does nothing.
set -u

state=/var/lib/rumahl-host
runtime=/run/systemd/network
saved="$state/10-rumahl-static.network"
target="$runtime/10-rumahl-static.network"

[ -f "$saved" ] || exit 0
[ -d "$runtime" ] || mkdir -p "$runtime"
cp "$saved" "$target"
chmod 644 "$target"

interface="$(sed -n 's/^Name=//p' "$target" | head -n 1)"
/usr/bin/networkctl reload >/dev/null 2>&1 || true
if [ -n "$interface" ]; then
    /usr/bin/networkctl reconfigure "$interface" >/dev/null 2>&1 || true
fi
exit 0
