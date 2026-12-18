#!/bin/sh
set -eu
target="$1"
test -x "$target/usr/bin/rumahl-platform-service"
test -f "$target/usr/share/rumahl/frontend/packages/shell/dist/build-id.json"
# TLS keys are provisioned per device onto the persistent disk, never in firmware.
if [ -L "$target/etc/rumahl/tls" ]; then
    test "$(readlink "$target/etc/rumahl/tls")" = /var/lib/rumahl-tls
else
    test ! -e "$target/etc/rumahl/tls"
    ln -s /var/lib/rumahl-tls "$target/etc/rumahl/tls"
fi
# The QEMU runner exposes guest 443 at host 8443.
sed -i 's|^RUMAHL_PUBLIC_ORIGIN=.*|RUMAHL_PUBLIC_ORIGIN=https://rumahl.home.arpa:8443|' "$target/etc/rumahl/platform.env"
# rumahl OS layout: /system is the protected system tree (mode 0700). It holds
# the system services and the admin home /system/root, which replaces /root.
rm -rf "$target/root"
install -d -m 0755 "$target/system"
install -d -m 0700 "$target/system/root"
# Bind-mount targets for the data disk's user and app trees (see fstab).
install -d -m 0755 "$target/user" "$target/apps"
mkdir -p "$target/etc/systemd/system/multi-user.target.wants"
ln -sf /usr/lib/systemd/system/nginx.service "$target/etc/systemd/system/multi-user.target.wants/nginx.service"
# The runtime supervisor hosts app containers through Docker. Enable the engine
# and its socket whenever the image ships them.
if [ -e "$target/usr/lib/systemd/system/docker.service" ]; then
    ln -sf /usr/lib/systemd/system/docker.service "$target/etc/systemd/system/multi-user.target.wants/docker.service"
    mkdir -p "$target/etc/systemd/system/sockets.target.wants"
    if [ -e "$target/usr/lib/systemd/system/docker.socket" ]; then
        ln -sf /usr/lib/systemd/system/docker.socket "$target/etc/systemd/system/sockets.target.wants/docker.socket"
    fi
fi
# Linux login databases and the machine identity are bind-mounted from the
# data volume at boot; make sure all mount targets exist even on minimal
# Buildroot skeletons.
for name in passwd group shadow; do
    [ -e "$target/etc/$name" ] || : > "$target/etc/$name"
done
[ -e "$target/etc/machine-id" ] || : > "$target/etc/machine-id"
chmod 0444 "$target/etc/machine-id"
chmod 0644 "$target/etc/passwd" "$target/etc/group"
chmod 0600 "$target/etc/shadow"
if [ -e "$target/etc/gshadow" ]; then
    chmod 0600 "$target/etc/gshadow"
fi
# Local display login (tty1) as well as the QEMU serial console.
mkdir -p "$target/etc/systemd/system/getty.target.wants"
if [ -e "$target/usr/lib/systemd/system/getty@.service" ]; then
    ln -sf /usr/lib/systemd/system/getty@.service "$target/etc/systemd/system/getty.target.wants/getty@tty1.service"
fi
if [ -e "$target/usr/lib/systemd/system/getty.target" ]; then
    mkdir -p "$target/etc/systemd/system/multi-user.target.wants"
    ln -sf /usr/lib/systemd/system/getty.target "$target/etc/systemd/system/multi-user.target.wants/getty.target"
fi

# The host allowlist, TLS IP SANs and address display need the DHCP lease.
if [ -e "$target/usr/lib/systemd/system/systemd-networkd-wait-online.service" ]; then
    mkdir -p "$target/etc/systemd/system/network-online.target.wants"
    ln -sf /usr/lib/systemd/system/systemd-networkd-wait-online.service \
        "$target/etc/systemd/system/network-online.target.wants/systemd-networkd-wait-online.service"
fi

# Resolve public host names reliably on simple router/QEMU DNS servers: glibc
# resolves through /etc/resolv.conf directly, and systemd-resolved must not
# force opportunistic DNS-over-TLS/DNSSEC against servers that reject it.
sed -i 's|^hosts:.*|hosts:         files myhostname dns|' "$target/etc/nsswitch.conf"
mkdir -p "$target/etc/systemd/resolved.conf.d"
cat > "$target/etc/systemd/resolved.conf.d/10-rumahl.conf" <<'CONF'
[Resolve]
DNSOverTLS=no
DNSSEC=no
CONF
