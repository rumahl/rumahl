#!/bin/sh
# While the device has no account, the consoles show how to finish the setup in
# a browser instead of a Linux login prompt. Runs as root from
# rumahl-setup-hint.service, which conflicts with the gettys.
set -u

marker=/var/lib/rumahl/.provisioned
[ -e "$marker" ] && exit 0

addresses() {
    if command -v ip >/dev/null 2>&1; then
        {
            ip -4 -o addr show scope global 2>/dev/null | awk '{print $4}'
            ip -4 -o addr show scope link 2>/dev/null | awk '$4 ~ /^169\.254\./ {print $4}'
        } | cut -d/ -f1 | sed '/^$/d' | sort -u
    fi
}

screen() {
    ips="$(addresses)"
    printf '\033[2J\033[H'
    printf '\n  rumahl OS\n\n'
    printf '  Das Gerät ist noch nicht eingerichtet.\n'
    printf '  This device is not set up yet.\n\n'
    printf '  Einrichtung im Browser öffnen / open the setup in a browser:\n\n'
    if [ -n "$ips" ]; then
        for ip in $ips; do printf '    https://%s/\n' "$ip"; done
    else
        printf '    https://<device-ip>/\n'
    fi
    printf '    https://rumahl.local/    (mDNS)\n\n'
    printf '  Das Zertifikat ist selbstsigniert: Warnung einmal bestätigen.\n'
    printf '  The certificate is self-signed: accept the warning once.\n\n'
    printf '  Diese Anzeige verschwindet nach der Einrichtung.\n'
}

while [ ! -e "$marker" ]; do
    for tty in /dev/tty1 /dev/ttyS0; do
        [ -c "$tty" ] || continue
        screen >"$tty" 2>/dev/null || true
    done
    sleep 20
done

# Setup finished: give the consoles back to the login prompt.
systemctl start getty@tty1.service serial-getty@ttyS0.service >/dev/null 2>&1 || true
