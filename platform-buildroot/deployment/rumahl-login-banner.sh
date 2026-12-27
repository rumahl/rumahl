#!/bin/sh
# Give DHCP a moment to publish an address so the tty1 login banner includes
# the current rumahl OS IP. Never fail or block the login indefinitely.
i=0
while [ "$i" -lt 16 ]; do
    if [ -s /run/rumahl/ips ]; then
        break
    fi
    sleep 0.5
    i=$((i + 1))
done
if [ -x /usr/libexec/rumahl-hosts.sh ]; then
    /usr/libexec/rumahl-hosts.sh >/dev/null 2>&1 || true
fi
exit 0
