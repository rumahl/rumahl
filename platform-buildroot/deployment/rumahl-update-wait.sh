#!/bin/sh
# Wait briefly for udev to publish the GPT partition labels used by the A/B
# update helper. Booting must never fail just because a label is still late.
i=0
while [ "$i" -lt 50 ]; do
    if [ -e /dev/disk/by-partlabel/boot ] \
        && [ -e /dev/disk/by-partlabel/root_a ] \
        && [ -e /dev/disk/by-partlabel/root_b ]; then
        exit 0
    fi
    i=$((i + 1))
    sleep 0.2
done
exit 0
