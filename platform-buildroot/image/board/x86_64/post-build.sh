#!/bin/sh
set -eu
target="$1"
test -x "$target/usr/bin/rumahl-platform-service"
test -f "$target/usr/share/rumahl/frontend/packages/shell/dist/build-id.json"
# TLS lives on the persistent data partition.
if [ -L "$target/etc/rumahl/tls" ]; then
    test "$(readlink "$target/etc/rumahl/tls")" = /var/lib/rumahl-tls
else
    test ! -e "$target/etc/rumahl/tls"
    ln -s /var/lib/rumahl-tls "$target/etc/rumahl/tls"
fi
# rumahl OS layout: protected system tree and bind-mount targets for /user and
# /apps from the data partition.
rm -rf "$target/root"
install -d -m 0755 "$target/system"
install -d -m 0700 "$target/system/root"
install -d -m 0755 "$target/user" "$target/apps"
mkdir -p "$target/etc/systemd/system/multi-user.target.wants"
ln -sf /usr/lib/systemd/system/nginx.service "$target/etc/systemd/system/multi-user.target.wants/nginx.service"
if [ -e "$target/usr/lib/systemd/system/docker.service" ]; then
    ln -sf /usr/lib/systemd/system/docker.service "$target/etc/systemd/system/multi-user.target.wants/docker.service"
    mkdir -p "$target/etc/systemd/system/sockets.target.wants"
    if [ -e "$target/usr/lib/systemd/system/docker.socket" ]; then
        ln -sf /usr/lib/systemd/system/docker.socket "$target/etc/systemd/system/sockets.target.wants/docker.socket"
    fi
fi
if [ -e "$target/usr/lib/systemd/system/systemd-networkd-wait-online.service" ]; then
    mkdir -p "$target/etc/systemd/system/network-online.target.wants"
    ln -sf /usr/lib/systemd/system/systemd-networkd-wait-online.service "$target/etc/systemd/system/network-online.target.wants/systemd-networkd-wait-online.service"
fi
# mDNS and Wi-Fi management.
for unit in avahi-daemon.service iwd.service; do
    if [ -e "$target/usr/lib/systemd/system/$unit" ]; then
        ln -sf "/usr/lib/systemd/system/$unit" "$target/etc/systemd/system/multi-user.target.wants/$unit"
    fi
done
if [ -e "$target/usr/lib/systemd/system/avahi-daemon.socket" ]; then
    mkdir -p "$target/etc/systemd/system/sockets.target.wants"
    ln -sf /usr/lib/systemd/system/avahi-daemon.socket "$target/etc/systemd/system/sockets.target.wants/avahi-daemon.socket"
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

# Local display login (tty1) is always available; the serial console stays
# optional for headless debugging.
mkdir -p "$target/etc/systemd/system/getty.target.wants"
if [ -e "$target/usr/lib/systemd/system/getty@.service" ]; then
    ln -sf /usr/lib/systemd/system/getty@.service "$target/etc/systemd/system/getty.target.wants/getty@tty1.service"
fi
if [ -e "$target/usr/lib/systemd/system/getty.target" ]; then
    mkdir -p "$target/etc/systemd/system/multi-user.target.wants"
    ln -sf /usr/lib/systemd/system/getty.target "$target/etc/systemd/system/multi-user.target.wants/getty.target"
fi
if [ -e "$target/usr/lib/systemd/system/serial-getty@.service" ]; then
    ln -sf /usr/lib/systemd/system/serial-getty@.service "$target/etc/systemd/system/getty.target.wants/serial-getty@ttyS0.service"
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
