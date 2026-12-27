#!/bin/sh
# Configure zram0 as compressed swap. Default size is half of RAM, capped at
# 8 GiB. The memory is compressed in RAM, so this expands effective memory
# without wearing or needing a disk swap partition.
set -eu

[ -b /dev/zram0 ] || exit 0
[ -e /sys/block/zram0/disksize ] || exit 0

# Already active (for example after a service restart): keep the existing swap.
if grep -q '^/dev/zram0 ' /proc/swaps 2>/dev/null; then
    exit 0
fi

mem_kb="$(awk '/^MemTotal:/ { print $2; exit }' /proc/meminfo 2>/dev/null || true)"
case "$mem_kb" in
    ""|*[!0-9]*) mem_kb=0 ;;
esac
if [ "$mem_kb" -gt 0 ]; then
    size_bytes=$((mem_kb * 1024 / 2))
else
    size_bytes=$((1024 * 1024 * 1024))
fi
max_bytes=$((8 * 1024 * 1024 * 1024))
if [ "$size_bytes" -gt "$max_bytes" ]; then
    size_bytes=$max_bytes
fi
min_bytes=$((64 * 1024 * 1024))
if [ "$size_bytes" -lt "$min_bytes" ]; then
    size_bytes=$min_bytes
fi

algorithms="$(tr -d '[]' < /sys/block/zram0/comp_algorithm 2>/dev/null || true)"
chosen=""
for candidate in lz4 zstd lzo-rle lzo; do
    case " $algorithms " in
        *" $candidate "*) chosen="$candidate"; break ;;
    esac
done

if [ -e /sys/block/zram0/reset ]; then
    echo 1 > /sys/block/zram0/reset 2>/dev/null || true
fi
if [ -n "$chosen" ] && [ -w /sys/block/zram0/comp_algorithm ]; then
    echo "$chosen" > /sys/block/zram0/comp_algorithm 2>/dev/null || true
fi
echo "$size_bytes" > /sys/block/zram0/disksize
mkswap /dev/zram0 >/dev/null 2>&1
swapon -p 100 /dev/zram0
