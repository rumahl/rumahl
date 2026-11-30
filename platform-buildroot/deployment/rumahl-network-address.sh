#!/bin/sh
# Give the setup page an address even on a network without DHCP.
#
# systemd-networkd is configured with LinkLocalAddressing=ipv4, which assigns a
# tested 169.254.0.0/16 address after DHCP has failed. This helper only waits
# briefly for an address and, if networkd has not produced one yet, adds a
# MAC-derived link-local fallback. It never blocks boot for longer than the
# timeout and never needs user input.
set -u

timeout="${1:-20}"
case "$timeout" in
    ''|*[!0-9]*) timeout=20 ;;
esac

# Physical Ethernet/Wi-Fi interfaces only. Bridges and container veths also
# carry IPv4 addresses but say nothing about the network the device is on.
physical() {
    for path in /sys/class/net/*; do
        name="${path##*/}"
        [ "$name" = "lo" ] && continue
        [ -e "$path/device" ] || continue
        printf '%s\n' "$name"
    done
}

ipv4() {
    physical | while read -r name; do
        ip -o -4 addr show dev "$name" 2>/dev/null | awk '$4 !~ /^127\./ { print $4; }'
    done
}

i=0
while [ "$i" -lt "$timeout" ]; do
    [ -n "$(ipv4)" ] && exit 0
    i=$((i + 1))
    sleep 1
done

# Last resort: a stable per-interface link-local address. networkd performs
# RFC 3927 conflict detection; this fallback only runs when it produced nothing.
for path in /sys/class/net/*; do
    name="${path##*/}"
    [ "$name" = "lo" ] && continue
    [ -e "$path/device" ] || continue
    [ -r "$path/carrier" ] || continue
    [ "$(cat "$path/carrier" 2>/dev/null)" = "1" ] || continue
    [ -n "$(ip -o -4 addr show dev "$name" 2>/dev/null)" ] && exit 0
    mac="$(cat "$path/address" 2>/dev/null | tr -d ':')"
    case "$mac" in
        ????????????) last="${mac#"${mac%??}"}" ;;
        *) last="01" ;;
    esac
    octet=$((0x$last % 254 + 1))
    ip addr add "169.254.$octet.1/16" dev "$name" 2>/dev/null || true
    exit 0
done
exit 0
