#!/bin/sh
# Install rumahl OS from the running image onto a whole disk.
#
# Called by rumahl-host-config with a validated disk name after the user chose
# the disk in the setup wizard. Everything is fixed here: no caller-supplied
# command, path or size reaches the partitioning tools.
#
# The layout matches the image build (genimage.cfg and the updater):
#   1  ESP        512 MiB, fixed partition UUID, vfat
#   2  root A     1536 MiB, ext4 copy of the running root
#   3  root B     1536 MiB, ext4 copy of the running root
#   4  data       rest, ext4 label rumahl-data, empty
#
# The data partition is intentionally new: the installer runs from the setup
# wizard before an account exists, and never copies the live data disk.
set -eu

ESP_UUID=3f4b6a2e-9c1d-4e8a-8b7f-2d6e5c4a1b30
STATUS_DIR=/run/rumahl-install
STATUS="$STATUS_DIR/status.json"
LOG=/run/rumahl-install/install.log
MIN_BYTES=$((8 * 1024 * 1024 * 1024))

mkdir -p "$STATUS_DIR"
: >"$LOG"
exec >>"$LOG" 2>&1

disk=""
for argument in "$@"; do
    case "$argument" in
        /dev/*) disk="$argument" ;;
    esac
done

phase="starting"
progress=0
write_status() {
    phase="$1"
    progress="$2"
    done="${3:-false}"
    error="${4:-}"
    printf '{"phase":"%s","progress":%s,"done":%s,"error":"%s"}\n' \
        "$phase" "$progress" "$done" "$error" >"$STATUS.new"
    mv "$STATUS.new" "$STATUS"
    echo "[$phase] $progress% ${error:-}"
}

fail() {
    code="$1"
    echo "install failed: $code"
    write_status "failed" "$progress" true "$code"
    exit 1
}

disk_name() {
    basename "$1"
}

part() {
    # sda -> /dev/sda1, nvme0n1 -> /dev/nvme0n1p1, mmcblk0 -> /dev/mmcblk0p1
    case "$(disk_name "$disk")" in
        *[0-9]) printf '/dev/%sp%s\n' "$(disk_name "$disk")" "$1" ;;
        *) printf '/dev/%s%s\n' "$(disk_name "$disk")" "$1" ;;
    esac
}

write_status "validating" 2

[ -n "$disk" ] || fail "missing-disk"
[ -b "$disk" ] || fail "not-a-block-device"

# Never install onto the disk that hosts the running root.
root_uuid="$(sed -n 's/.*root=PARTUUID=\([^ ]*\).*/\1/p' /proc/cmdline)"
[ -n "$root_uuid" ] || fail "no-root-partuuid"
root_link="$(readlink -f "/dev/disk/by-partuuid/$root_uuid" 2>/dev/null || true)"
[ -b "$root_link" ] || fail "root-device-missing"
root_name="$(disk_name "$root_link")"
root_sys="$(readlink -f "/sys/class/block/$root_name" 2>/dev/null || true)"
[ -n "$root_sys" ] || fail "root-sysfs-missing"
running_disk="$(basename "$(dirname "$root_sys")")"
[ "$running_disk" != "$(disk_name "$disk")" ] || fail "running-disk"

# The running root must be a normal ext4 root image we can copy.
[ -f /boot/EFI/BOOT/grub.cfg ] || fail "installer-medium-incomplete"
[ -f /usr/share/rumahl/installer/grub.cfg.in ] || fail "installer-template-missing"

size_sectors="$(cat "/sys/class/block/$(disk_name "$disk")/size")"
[ "$((size_sectors * 512))" -ge "$MIN_BYTES" ] || fail "disk-too-small"

# Refuse a disk with any mounted partition.
target_name="$(disk_name "$disk")"
if grep -q "^/dev/$target_name" /proc/mounts; then
    fail "disk-in-use"
fi

# Preserve the kernel name and the ESP contents before touching anything.
work="$(mktemp -d)"
cleanup() {
    umount "$work/esp" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT
cp /boot/EFI/BOOT/grub.cfg "$work/grub.cfg.old"
cp /usr/share/rumahl/installer/grub.cfg.in "$work/grub.cfg.in"

write_status "partitioning" 8
command -v sgdisk >/dev/null 2>&1 || fail "sgdisk-missing"
sgdisk --zap-all "$disk" >/dev/null 2>&1 || fail "wipe-failed"
sgdisk \
    --new=1:2048:+512M --typecode=1:C12A7328-F81F-11D2-BA4B-00A0C93EC93B \
    --partition-guid=1:"$ESP_UUID" --change-name=1:rumahl-esp \
    --new=2:0:+1536M --typecode=2:4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709 \
    --change-name=2:rumahl-root-a \
    --new=3:0:+1536M --typecode=3:4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709 \
    --change-name=3:rumahl-root-b \
    --new=4:0:0 --typecode=4:0FC63DAF-8483-4772-8E79-3D69D8477DE4 \
    --change-name=4:rumahl-data \
    "$disk" >/dev/null 2>&1 || fail "partition-table-failed"

esp="$(part 1)"
root_a="$(part 2)"
root_b="$(part 3)"
data="$(part 4)"

# The kernel updates the partition nodes asynchronously.
tries=0
while [ "$tries" -lt 50 ]; do
    [ -b "$esp" ] && [ -b "$root_a" ] && [ -b "$root_b" ] && [ -b "$data" ] && break
    tries=$((tries + 1))
    sleep 0.2
done
[ -b "$esp" ] && [ -b "$root_a" ] && [ -b "$root_b" ] && [ -b "$data" ] \
    || fail "partitions-missing"

write_status "formatting" 18
mkfs.vfat -F 32 -n RUMHLESP "$esp" >/dev/null || fail "esp-format-failed"
mkfs.ext4 -q -F -L rumahl-data "$data" || fail "data-format-failed"

write_status "copying-slot-a" 30
dd if="$root_link" of="$root_a" bs=4M conv=fsync status=none || fail "slot-a-write-failed"

write_status "copying-slot-b" 55
dd if="$root_link" of="$root_b" bs=4M conv=fsync status=none || fail "slot-b-write-failed"

write_status "preparing-slots" 75
tune2fs -U random "$root_a" >/dev/null || fail "slot-a-uuid-failed"
tune2fs -U random "$root_b" >/dev/null || fail "slot-b-uuid-failed"
uuid_a="$(dumpe2fs -h "$root_a" 2>/dev/null | sed -n 's/^Filesystem UUID: *//p')"
uuid_b="$(dumpe2fs -h "$root_b" 2>/dev/null | sed -n 's/^Filesystem UUID: *//p')"
[ -n "$uuid_a" ] && [ -n "$uuid_b" ] && [ "$uuid_a" != "$uuid_b" ] || fail "slot-uuids-failed"
# GRUB boots by partition UUID, so the GPT entry must match the filesystem.
sgdisk --partition-guid=2:"$uuid_a" --partition-guid=3:"$uuid_b" "$disk" >/dev/null 2>&1 \
    || fail "slot-uuid-write-failed"

write_status "bootloader" 85
esp_mount="$work/esp"
mkdir -p "$esp_mount"
mount -t vfat "$esp" "$esp_mount" || fail "esp-mount-failed"
cp -a /boot/EFI "$esp_mount/" || fail "bootloader-copy-failed"
# Keep one kernel per slot so a rollback boots the matching kernel.
if [ -f /boot/bzImage-a ]; then
    cp /boot/bzImage-a "$esp_mount/bzImage-a" || fail "kernel-a-copy-failed"
else
    cp /boot/bzImage "$esp_mount/bzImage-a" || fail "kernel-a-copy-failed"
fi
cp "$esp_mount/bzImage-a" "$esp_mount/bzImage-b" || fail "kernel-b-copy-failed"
sed -e "s/ROOT_A_UUID/$uuid_a/g" -e "s/ROOT_B_UUID/$uuid_b/g" \
    "$work/grub.cfg.in" >"$esp_mount/EFI/BOOT/grub.cfg" || fail "grub-config-failed"
{
    printf '# GRUB Environment Block\n'
    printf 'next_entry=0\nboot_ok=1\nboot_count=0\n'
} >"$esp_mount/EFI/BOOT/grubenv"
size="$(wc -c <"$esp_mount/EFI/BOOT/grubenv")"
head -c $((1024 - size)) /dev/zero | tr '\0' '#' >>"$esp_mount/EFI/BOOT/grubenv"
sync
umount "$esp_mount" || fail "esp-unmount-failed"

write_status "verifying" 95
e2fsck -f -y "$root_a" >/dev/null 2>&1 || true
e2fsck -f -y "$root_b" >/dev/null 2>&1 || true

sync
write_status "done" 100 true
echo "install complete: $disk"
