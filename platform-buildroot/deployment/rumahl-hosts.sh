#!/bin/sh
# Generate the nginx shell-host allowlist and the login address banner from
# /etc/rumahl/platform.env and the current device addresses. Runs before nginx.
set -eu

env_file=/etc/rumahl/platform.env
[ -r "$env_file" ] || exit 0

value() {
    sed -n "s/^$1=//p" "$env_file" | tail -n 1
}

origin="$(value RUMAHL_PUBLIC_ORIGIN)"
[ -n "$origin" ] || exit 0
hosts_field="$(value RUMAHL_PUBLIC_HOSTS)"

authority="${origin#https://}"
authority="${authority#http://}"
authority="${authority%%/*}"
case "$authority" in
    *:*) port_suffix=":${authority##*:}" ;;
    *) port_suffix="" ;;
esac
primary="${authority%%:*}"
case "$authority" in
    \[*\]:*) primary="${authority%:*}" ;;
esac

# Configured host names, plus the primary origin host. The IP token only
# affects the detected-address list, which is always included.
hosts=""
add_host() {
    case " $hosts " in
        *" $1 "*) ;;
        *) hosts="${hosts:+$hosts }$1" ;;
    esac
}
add_host "$primary"

# The device name chosen in web setup is persisted on the data partition. It
# becomes the live kernel hostname (so mDNS follows it) and is accepted by nginx
# and the device certificate as <name> and <name>.local.
hostname_file=/var/lib/rumahl/hostname
device_host=""
if [ -r "$hostname_file" ]; then
    device_host="$(tr -d '[:space:]' < "$hostname_file" | tr 'A-Z' 'a-z')"
    case "$device_host" in
        ""|*[!a-z0-9-]*|-*|*-) device_host="" ;;
    esac
    [ "${#device_host}" -le 63 ] || device_host=""
fi
if [ -n "$device_host" ]; then
    add_host "$device_host"
    add_host "$device_host.local"
    current_host="$(tr -d '[:space:]' < /proc/sys/kernel/hostname 2>/dev/null || true)"
    if [ "$current_host" != "$device_host" ]; then
        if [ -w /proc/sys/kernel/hostname ]; then
            printf '%s\n' "$device_host" > /proc/sys/kernel/hostname 2>/dev/null || true
        else
            hostname "$device_host" 2>/dev/null || true
        fi
    fi
fi

if [ -n "$hosts_field" ]; then
    old_ifs="$IFS"
    IFS=','
    for entry in $hosts_field; do
        entry="$(printf '%s' "$entry" | tr -d '[:space:]')"
        [ -n "$entry" ] || continue
        case "$entry" in
            [Ii][Pp]) continue ;;
        esac
        add_host "$entry"
    done
    IFS="$old_ifs"
fi

# Current global unicast addresses (IPv4 and IPv6), excluding container
# bridges that are not reachable for web setup from another device.
ips="$(ip -o addr show scope global 2>/dev/null | awk '
    $2 ~ /^(docker|br-|veth|virbr|podman|cni|flannel|cali|weave|kube)/ { next }
    { print $4 }
' | cut -d/ -f1 || true)"

# Persist a valid global IPv4 address so the next boot requests the same lease.
primary_ipv4="$(printf '%s\n' "$ips" | grep -E '^([0-9]{1,3}\.){3}[0-9]{1,3}$' | head -n 1 || true)"
if [ -n "$primary_ipv4" ] && mkdir -p /var/lib/rumahl-host 2>/dev/null; then
    current_ipv4="$(tr -d '[:space:]' < /var/lib/rumahl-host/last-ipv4 2>/dev/null || true)"
    if [ "$current_ipv4" != "$primary_ipv4" ]; then
        printf '%s\n' "$primary_ipv4" > /var/lib/rumahl-host/.last-ipv4.tmp 2>/dev/null \
            && chmod 0644 /var/lib/rumahl-host/.last-ipv4.tmp 2>/dev/null \
            && mv /var/lib/rumahl-host/.last-ipv4.tmp /var/lib/rumahl-host/last-ipv4 2>/dev/null || true
    fi
fi

mkdir -p /run/nginx /run/nginx/rumahl-apps /run/rumahl
if [ ! -f /run/nginx/rumahl-http-redirect.inc ]; then
    printf '%s\n' '# HTTP stays available on port 80.' > /run/nginx/rumahl-http-redirect.inc
    chmod 0644 /run/nginx/rumahl-http-redirect.inc
fi
tmp_hosts="/run/rumahl/.hosts.$$"
tmp_ips="/run/rumahl/.ips.$$"
tmp_map="/run/nginx/.rumahl-hosts.inc.$$"
tmp_issue="/run/rumahl/.issue.$$"
trap 'rm -f "$tmp_hosts" "$tmp_ips" "$tmp_map" "$tmp_issue"' EXIT
: > "$tmp_hosts"
for host in $hosts; do
    printf '%s\n' "$host" >> "$tmp_hosts"
done
: > "$tmp_ips"
for ip in $ips; do
    printf '%s\n' "$ip" >> "$tmp_ips"
done

{
    echo 'map $host $rumahl_shell_host_ok {'
    echo '    default 0;'
    for host in $hosts; do
        printf '    %s 1;\n' "$host"
    done
    for ip in $ips; do
        printf '    %s 1;\n' "$ip"
        printf '    [%s] 1;\n' "$ip"
    done
    echo '}'
} > "$tmp_map"

provisioned=0
[ -e /var/lib/rumahl/.provisioned ] && provisioned=1
recovery_boot=0
case " $(cat /proc/cmdline 2>/dev/null || true) " in
    *" rumahl.recovery=1 "*) recovery_boot=1 ;;
esac
browser_path=""
[ "$provisioned" -eq 1 ] && [ "$recovery_boot" -eq 1 ] && browser_path="/recovery"
{
    if [ "$provisioned" -eq 0 ]; then
        echo 'Set up rumahl OS'
        echo '================'
        echo
        echo 'Open one of these addresses in a browser to finish setting up rumahl OS:'
    elif [ "$recovery_boot" -eq 1 ]; then
        echo 'rumahl Recovery Environment'
        echo '=========================='
        echo
        echo 'Open the Recovery Environment in a browser:'
    else
        echo 'rumahl OS'
        echo
        echo 'Sign in from a browser:'
    fi
    echo
    for host in $hosts; do
        printf '  https://%s%s%s\n' "$host" "$port_suffix" "$browser_path"
    done
    for ip in $ips; do
        case "$ip" in
            *:*) printf '  https://[%s]%s%s\n' "$ip" "$port_suffix" "$browser_path" ;;
            *) printf '  https://%s%s%s\n' "$ip" "$port_suffix" "$browser_path" ;;
        esac
    done
    if [ -n "$ips" ]; then
        echo
        echo 'IP address:'
        for ip in $ips; do
            printf '  %s\n' "$ip"
        done
    fi
    echo
    if [ "$provisioned" -eq 0 ]; then
        echo 'The device restarts automatically after setup.'
        echo
    fi
} > "$tmp_issue"
mv "$tmp_hosts" /run/rumahl/hosts
mv "$tmp_ips" /run/rumahl/ips
mv "$tmp_map" /run/nginx/rumahl-hosts.inc
mv "$tmp_issue" /run/rumahl/issue
# agetty reads /etc/issue. The persistent /etc overlay is writable after
# rumahl-linux-auth; update the real file so later IP/DHCP refreshes are
# visible (a bind mount onto a renamed source inode would stay stale). Fall
# back to a bind mount only if /etc is still read-only.
if [ -f /etc/issue ] && [ -w /etc/issue ]; then
    cat /run/rumahl/issue > /etc/issue 2>/dev/null || true
elif [ -f /etc/issue ] && ! grep -qs ' /etc/issue ' /proc/mounts; then
    mount --bind /run/rumahl/issue /etc/issue 2>/dev/null || true
fi

# While setup is pending, rumahl-setup-screen owns the full console. Print the
# static login banner only after provisioning so it cannot overwrite that screen.
if [ "${RUMAHL_HOSTS_PRINT_BANNER:-0}" = "1" ] && [ "$provisioned" -eq 1 ]; then
    for terminal in /dev/console /dev/ttyS0; do
        if [ -w "$terminal" ]; then
            cat /run/rumahl/issue > "$terminal" 2>/dev/null || true
        fi
    done
fi
