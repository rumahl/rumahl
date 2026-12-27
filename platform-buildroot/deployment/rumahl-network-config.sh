#!/bin/sh
# Publish managed network files from the persistent data volume into the
# runtime directory read by systemd-networkd. Runs after /var is mounted and
# before systemd-networkd starts; the root filesystem itself stays read-only.
set -eu
source_dir=/var/lib/rumahl-host/network
runtime_dir=/run/systemd/network
# The root image ships 20-wired.network / 20-wireless.network in /etc/systemd/
# network. systemd-networkd gives /etc precedence over /run, so the patched
# DHCP profiles must live in /etc as well (the persistent /etc overlay makes
# that directory writable). The unmodified defaults are read from the lower
# bind mount so an OS update can refresh them.
base_source=/run/rumahl-etc-lower/systemd/network
[ -d "$base_source" ] || base_source=/etc/systemd/network
base_target=/etc/systemd/network
if ! mkdir -p "$base_target" 2>/dev/null || [ ! -w "$base_target" ]; then
    base_target="$runtime_dir"
fi
state_dir=/var/lib/rumahl-host
machine_id_file="$state_dir/machine-id"
mkdir -p "$runtime_dir"

# Keep one machine identity per installation across the read-only rootfs,
# reboots and the setup restart. systemd-networkd derives DHCPv6 DUIDs from
# this value unless a profile pins one; overriding it before networkd starts
# also keeps device-bound state (for example recovery backups) stable.
mkdir -p "$state_dir"
chmod 0755 "$state_dir"
if [ ! -s "$machine_id_file" ]; then
    machine_id=""
    # Fall back to the machine identity prepared by rumahl-linux-auth or PID1;
    # otherwise generate one once per installation.
    for candidate in /run/machine-id /etc/machine-id; do
        value="$(tr -d '[:space:]' < "$candidate" 2>/dev/null | tr 'A-F' 'a-f' || true)"
        case "$value" in
            ""|*[!0-9a-f]*) continue ;;
        esac
        if [ "${#value}" -eq 32 ]; then
            machine_id="$value"
            break
        fi
    done
    if [ -z "$machine_id" ]; then
        machine_id="$(head -c 32 /dev/urandom | sha256sum | cut -c1-32)"
    fi
    printf '%s\n' "$machine_id" > "$machine_id_file.tmp"
    chmod 0444 "$machine_id_file.tmp"
    mv "$machine_id_file.tmp" "$machine_id_file"
fi
machine_id="$(tr -d '[:space:]' < "$machine_id_file" 2>/dev/null || true)"
case "$machine_id" in
    ""|*[!0-9a-f]*) machine_id="" ;;
esac
if [ "${#machine_id}" -eq 32 ]; then
    if [ -e /etc/machine-id ]; then
        mount --bind "$machine_id_file" /etc/machine-id 2>/dev/null || true
    fi
    if [ -e /run/machine-id ]; then
        mount --bind "$machine_id_file" /run/machine-id 2>/dev/null || true
    fi
fi

# Pin one DHCPv4 client identifier per installation on the data partition.
# Even if a NIC's link-layer address changes, the DHCP server still sees the
# same client identity and keeps the leased IPv4 address.
client_id_file="$state_dir/dhcp-client-id"
client_id=""
if [ -r "$client_id_file" ]; then
    candidate="$(tr -d '[:space:]' < "$client_id_file" 2>/dev/null | tr 'A-F' 'a-f' || true)"
    case "$candidate" in
        ""|*[!0-9a-f]*) ;;
        *) [ "${#candidate}" -ge 12 ] && client_id="$candidate" ;;
    esac
fi
if [ -z "$client_id" ]; then
    if [ "${#machine_id}" -eq 32 ]; then
        client_id="01$(printf '%s' "$machine_id" | cut -c1-12)"
    else
        client_id="01$(head -c 32 /dev/urandom | sha256sum | cut -c1-12)"
    fi
    printf '%s\n' "$client_id" > "$client_id_file.tmp"
    chmod 0644 "$client_id_file.tmp"
    mv "$client_id_file.tmp" "$client_id_file"
fi

# Apply the persisted device name before systemd-networkd starts. Changing the
# kernel hostname after the lease is acquired can make networkd re-run DHCP and
# some routers map a new hostname to a new lease; setting it first keeps boot,
# setup restart and reboot network identity identical.
hostname_file=/var/lib/rumahl/hostname
if [ -r "$hostname_file" ]; then
    device_host="$(tr -d '[:space:]' < "$hostname_file" | tr 'A-Z' 'a-z')"
    case "$device_host" in
        ""|*[!a-z0-9-]*|-*|*-) device_host="" ;;
    esac
    if [ -n "$device_host" ] && [ "${#device_host}" -le 63 ]; then
        if [ -w /proc/sys/kernel/hostname ]; then
            printf '%s\n' "$device_host" > /proc/sys/kernel/hostname 2>/dev/null || true
        else
            hostname "$device_host" 2>/dev/null || true
        fi
    fi
fi

# Set two or three keys inside [Section], creating the section if needed and
# never appending keys to a different section.
patch_section() {
    patch_target="$1"
    patch_header="$2"
    patch_key1="$3"
    patch_value1="$4"
    patch_key2="$5"
    patch_value2="$6"
    patch_key3="${7:-}"
    patch_value3="${8:-}"
    patch_temporary="${patch_target}.tmp"
    awk -v header="$patch_header" \
        -v k1="$patch_key1" -v v1="$patch_value1" \
        -v k2="$patch_key2" -v v2="$patch_value2" \
        -v k3="$patch_key3" -v v3="$patch_value3" '
        function emit_missing() {
            if (!seen1) { print k1 "=" v1; seen1 = 1 }
            if (!seen2) { print k2 "=" v2; seen2 = 1 }
            if (k3 != "" && !seen3) { print k3 "=" v3; seen3 = 1 }
        }
        /^\[/ {
            if (inside) { emit_missing(); inside = 0 }
            if ($0 == header) { inside = 1; found = 1; print; next }
            print
            next
        }
        inside && index($0, k1 "=") == 1 {
            if (!seen1) { print k1 "=" v1; seen1 = 1 }
            next
        }
        inside && index($0, k2 "=") == 1 {
            if (!seen2) { print k2 "=" v2; seen2 = 1 }
            next
        }
        inside && k3 != "" && index($0, k3 "=") == 1 {
            if (!seen3) { print k3 "=" v3; seen3 = 1 }
            next
        }
        { print }
        END {
            if (inside) emit_missing()
            if (!found) {
                print ""
                print header
                print k1 "=" v1
                print k2 "=" v2
                if (k3 != "") print k3 "=" v3
            }
        }
    ' "$patch_target" > "$patch_temporary"
    mv "$patch_temporary" "$patch_target"
}

# Remember the last leased IPv4 address so the DHCP client asks for the same
# address again after a reboot. The router still owns the lease; this only
# removes avoidable address churn.
last_ipv4=""
if [ -r "$state_dir/last-ipv4" ]; then
    candidate="$(tr -d '[:space:]' < "$state_dir/last-ipv4" 2>/dev/null || true)"
    if printf '%s\n' "$candidate" | grep -Eq '^([0-9]{1,3}\.){3}[0-9]{1,3}$'; then
        last_ipv4="$candidate"
    fi
fi

patch_dhcp_profile() {
    profile="$1"
    if [ -n "$last_ipv4" ]; then
        patch_section "$profile" "[DHCPv4]" ClientIdentifier "0x$client_id" SendHostname no RequestAddress "$last_ipv4"
    else
        patch_section "$profile" "[DHCPv4]" ClientIdentifier "0x$client_id" SendHostname no
    fi
    patch_section "$profile" "[DHCPv6]" DUIDType link-layer SendHostname no
    patch_section "$profile" "[Network]" IPv6PrivacyExtensions false IPv6LinkLocalAddressGenerationMode eui64
}

is_dhcp_profile() {
    grep -Eq '^[[:space:]]*DHCP=(yes|ipv4|ipv6|both)' "$1"
}

if [ -d "$source_dir" ]; then
    for file in "$source_dir"/10-rumahl-*.network; do
        [ -f "$file" ] || continue
        name="$(basename "$file")"
        temporary="$runtime_dir/.$name.tmp"
        cp "$file" "$temporary"
        if is_dhcp_profile "$temporary"; then
            # Older auto-DHCP profiles relied on the transient machine-id or the
            # changing device hostname. Pin DHCPv4 to the persistent client id,
            # pin DHCPv6 to a link-layer DUID and never send the setup hostname.
            patch_dhcp_profile "$temporary"
        fi
        chmod 0644 "$temporary"
        mv "$temporary" "$runtime_dir/$name"
    done
fi

# Patch the image's generic fallback profiles and publish them with higher
# precedence than the read-only root defaults. Managed profiles from
# /var/lib/rumahl-host/network stay in /run with their 10- prefix so they take
# precedence over these 20- defaults when a user configured an interface.
mkdir -p "$base_target"
for file in "$base_source"/*.network; do
    [ -f "$file" ] || continue
    name="$(basename "$file")"
    case "$name" in
        10-rumahl-*.network) continue ;;
    esac
    temporary="$base_target/.$name.tmp.$$"
    cp "$file" "$temporary"
    if is_dhcp_profile "$temporary"; then
        patch_dhcp_profile "$temporary"
    fi
    chmod 0644 "$temporary"
    mv "$temporary" "$base_target/$name"
done

# Containerized VPN apps (Tailscale, WireGuard, OpenVPN) commonly act as
# subnet routers or exit nodes and rely on host forwarding. Docker containers
# on the host network cannot enable these kernel switches themselves.
if [ -w /proc/sys/net/ipv4/ip_forward ]; then
    printf '1\n' > /proc/sys/net/ipv4/ip_forward 2>/dev/null || true
fi
if [ -w /proc/sys/net/ipv6/conf/all/forwarding ]; then
    printf '1\n' > /proc/sys/net/ipv6/conf/all/forwarding 2>/dev/null || true
fi
