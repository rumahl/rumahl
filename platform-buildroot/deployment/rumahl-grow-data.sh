#!/bin/sh
# Grow the last rumahl-data partition to fill its disk and grow the ext4
# filesystem to the partition size.
#
# At boot (no arguments) the service runs before /var is mounted so both the
# GPT update and resize2fs operate on an unmounted data partition. With
# --online the same check runs from a timer while the system is running: when
# the underlying disk was enlarged, the last partition and mounted ext4
# filesystem are grown live. If nothing changed the script is a cheap no-op.
set -eu

online=0
[ "${1:-}" = "--online" ] && online=1

# Never touch the disk from the runtime timer during first-run setup or while
# the system is still booting. The timer starts the service only after the
# marker exists and multi-user.target has been reached.
if [ "$online" = "1" ] && [ ! -e /var/lib/rumahl/.provisioned ]; then
    exit 0
fi

# Runtime rescans are expensive on SATA/NVMe and can stall I/O while services
# are starting. Check at most every 30 seconds; the timer itself still ticks
# cheaply every five seconds.
if [ "$online" = "1" ]; then
    stamp=/run/rumahl-grow-data.online
    now="$(date +%s 2>/dev/null || echo 0)"
    last="$(cat "$stamp" 2>/dev/null || echo 0)"
    case "$last" in ''|*[!0-9]*) last=0 ;; esac
    if [ "$now" -gt 0 ] && [ "$last" -gt 0 ] && [ $((now - last)) -lt 30 ]; then
        exit 0
    fi
    if [ "$now" -gt 0 ]; then
        printf '%s\n' "$now" > "$stamp" 2>/dev/null || true
    fi
fi

data="$(findfs LABEL=rumahl-data 2>/dev/null || true)"
if [ -z "$data" ] && [ -L /dev/disk/by-label/rumahl-data ]; then
    data="$(readlink -f /dev/disk/by-label/rumahl-data 2>/dev/null || true)"
fi
[ -n "$data" ] && [ -b "$data" ] || exit 0

name="$(basename "$data")"
parent_name="$(lsblk -no PKNAME "$data" 2>/dev/null | head -n 1 | tr -d ' ' || true)"
part_num="$(cat "/sys/class/block/$name/partition" 2>/dev/null || true)"
part_sectors="$(cat "/sys/class/block/$name/size" 2>/dev/null || echo 0)"
grew=0
if [ -n "$parent_name" ] && [ -n "$part_num" ]; then
    parent="/dev/$parent_name"
    # SCSI/SATA/NVMe only report a larger capacity after a rescan; virtio-blk
    # updates /sys automatically. Bound each write so a slow controller rescan
    # can never hold the boot or setup path.
    case "$parent_name" in
        vd*|xvd*) rescan_paths="" ;;
        *) rescan_paths="/sys/class/block/$parent_name/device/rescan /sys/class/nvme/$parent_name/rescan_controller /sys/class/nvme/$(echo "$parent_name" | sed 's/n[0-9]*$//')/rescan_controller" ;;
    esac
    for rescan in $rescan_paths; do
        if [ -w "$rescan" ]; then
            timeout 5 sh -c 'printf 1 > "$1"' sh "$rescan" 2>/dev/null || true
        fi
    done
    disk_sectors="$(cat "/sys/class/block/$parent_name/size" 2>/dev/null || echo 0)"
    part_start="$(cat "/sys/class/block/$name/start" 2>/dev/null || echo 0)"
    # Leave room for the backup GPT (33 sectors plus alignment slack).
    if [ "$disk_sectors" -gt $((part_start + part_sectors + 2048)) ] && [ -b "$parent" ]; then
        last="$(lsblk -ln -o NAME,TYPE "$parent" 2>/dev/null | awk '$2 == "part" { last = $1 } END { print last }')"
        if [ "$last" = "$name" ]; then
            if printf ',+\n' | timeout 10 sfdisk --force --no-reread --no-tell-kernel -N "$part_num" "$parent" >/dev/null 2>&1; then
                timeout 10 partx -u -n "$part_num:$part_num" "$parent" >/dev/null 2>&1 \
                    || timeout 10 partx -u "$parent" >/dev/null 2>&1 \
                    || timeout 10 blockdev --rereadpt "$parent" >/dev/null 2>&1 \
                    || true
                tries=0
                while [ "$tries" -lt 5 ]; do
                    new_size="$(cat "/sys/class/block/$name/size" 2>/dev/null || echo 0)"
                    if [ "$new_size" -gt "$part_sectors" ]; then
                        grew=1
                        part_sectors="$new_size"
                        break
                    fi
                    tries=$((tries + 1))
                    sleep 1
                done
            fi
        fi
    fi
fi

if [ "$online" = "0" ]; then
    # The boot-time service owns the unmounted partition: always validate the
    # filesystem and let resize2fs make it match the partition.
    e2fsck -f -p "$data" >/dev/null 2>&1 || true
    resize2fs "$data" >/dev/null 2>&1 || true
    exit 0
fi

# Runtime mode: only touch the filesystem when the partition grew or the
# filesystem is still smaller than its partition. ext4 supports growing while
# mounted; resize2fs is safe to call here and never shrinks.
part_bytes=$((part_sectors * 512))
needs_resize=$grew
if [ "$needs_resize" = "0" ] && [ "$part_bytes" -gt 0 ]; then
    fs_blocks="$(dumpe2fs -h "$data" 2>/dev/null | awk -F: '$1 == "Block count" { gsub(/ /, "", $2); print $2; exit }' || true)"
    fs_block_size="$(dumpe2fs -h "$data" 2>/dev/null | awk -F: '$1 == "Block size" { gsub(/ /, "", $2); print $2; exit }' || true)"
    if [ -n "$fs_blocks" ] && [ -n "$fs_block_size" ]; then
        fs_bytes=$((fs_blocks * fs_block_size))
        [ "$fs_bytes" -lt "$part_bytes" ] && needs_resize=1
    else
        # Without a size probe only grow when the partition itself changed;
        # avoid invoking resize2fs on every timer tick.
        needs_resize=0
    fi
fi
if [ "$needs_resize" = "1" ]; then
    resize2fs "$data" >/dev/null 2>&1 || true
fi
exit 0
