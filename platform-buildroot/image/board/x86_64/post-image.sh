#!/bin/sh
# Build the A/B disk image: two independent root slots with their own ext4 UUIDs,
# a fixed ESP partition UUID and a shared data partition.
set -eu
board_dir="$(cd "$(dirname "$0")" && pwd)"
: "${BINARIES_DIR:?BINARIES_DIR is not set}"

# Fixed GPT partition UUID for the ESP. fstab mounts it at /boot so the updater
# and the boot marker can read/write grubenv; the installer reuses the value.
esp_uuid="3f4b6a2e-9c1d-4e8a-8b7f-2d6e5c4a1b30"

uuid_of() {
    dumpe2fs -h "$1" 2>/dev/null | sed -n 's/^Filesystem UUID: *//p'
}

# Each slot needs its own filesystem identity. The same rootfs content is
# written twice and the partition UUID follows the filesystem UUID.
cp "$BINARIES_DIR/rootfs.ext2" "$BINARIES_DIR/rootfs-a.ext2"
cp "$BINARIES_DIR/rootfs.ext2" "$BINARIES_DIR/rootfs-b.ext2"
tune2fs -U random "$BINARIES_DIR/rootfs-a.ext2" >/dev/null
tune2fs -U random "$BINARIES_DIR/rootfs-b.ext2" >/dev/null
root_a="$(uuid_of "$BINARIES_DIR/rootfs-a.ext2")"
root_b="$(uuid_of "$BINARIES_DIR/rootfs-b.ext2")"
[ -n "$root_a" ] && [ -n "$root_b" ] && [ "$root_a" != "$root_b" ] \
    || { echo "post-image: root slot UUIDs are missing or identical" >&2; exit 1; }

sed -e "s/ROOT_A_UUID/$root_a/g" -e "s/ROOT_B_UUID/$root_b/g" \
    "$board_dir/grub.cfg" > "$BINARIES_DIR/efi-part/EFI/BOOT/grub.cfg"

# GRUB environment block, exactly 1024 bytes. A fresh device boots slot A and
# considers the boot successful until an update arms a new slot.
grubenv="$BINARIES_DIR/efi-part/EFI/BOOT/grubenv"
{
    printf '# GRUB Environment Block\n'
    printf 'next_entry=0\nboot_ok=1\nboot_count=0\n'
} > "$grubenv"
size="$(wc -c < "$grubenv")"
head -c $((1024 - size)) /dev/zero | tr '\0' '#' >> "$grubenv"
[ "$(wc -c < "$grubenv")" -eq 1024 ] \
    || { echo "post-image: grubenv is not 1024 bytes" >&2; exit 1; }

# The kernel lives on the ESP once per slot so a rollback keeps the matching
# kernel. Both files start with the same kernel built for this image.
cp "$BINARIES_DIR/bzImage" "$BINARIES_DIR/bzImage-a"
cp "$BINARIES_DIR/bzImage" "$BINARIES_DIR/bzImage-b"

# Optional Secure Boot chain: sign GRUB and both slot kernels with the
# operator's db key. Without the key pair the image stays unsigned and Secure
# Boot must remain disabled.
if [ -n "${RUMAHL_SECURE_BOOT_KEY:-}" ] && [ -n "${RUMAHL_SECURE_BOOT_CERT:-}" ]; then
    "$board_dir/../../sign-secure-boot.sh"
fi

sed -e "s/ESP_UUID/$esp_uuid/g" \
    -e "s/ROOT_A_UUID/$root_a/g" \
    -e "s/ROOT_B_UUID/$root_b/g" \
    "$board_dir/genimage.cfg" > "$BINARIES_DIR/genimage.cfg"
support/scripts/genimage.sh -c "$BINARIES_DIR/genimage.cfg"
