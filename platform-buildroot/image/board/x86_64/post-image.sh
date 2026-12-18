#!/bin/sh
set -eu
board_dir="$(cd "$(dirname "$0")" && pwd)"
: "${BINARIES_DIR:?BINARIES_DIR is not set}"
# Two root slots with distinct filesystem UUIDs; GPT partition UUIDs stay
# fixed per slot, so the update helper can overwrite the inactive slot without
# touching the partition table.
uuid_a="$(python3 -c 'import uuid; print(uuid.uuid4())')"
uuid_b="$(python3 -c 'import uuid; print(uuid.uuid4())')"
cp --sparse=always "$BINARIES_DIR/rootfs.ext2" "$BINARIES_DIR/root-a.ext2"
cp --sparse=always "$BINARIES_DIR/rootfs.ext2" "$BINARIES_DIR/root-b.ext2"
tune2fs_bin="$(command -v tune2fs || true)"
[ -n "$tune2fs_bin" ] || tune2fs_bin="/usr/sbin/tune2fs"
"$tune2fs_bin" -U "$uuid_a" -L "rumahl-root-a" "$BINARIES_DIR/root-a.ext2" >/dev/null
"$tune2fs_bin" -U "$uuid_b" -L "rumahl-root-b" "$BINARIES_DIR/root-b.ext2" >/dev/null

cp "$BINARIES_DIR/bzImage" "$BINARIES_DIR/bzImage-a"
cp "$BINARIES_DIR/bzImage" "$BINARIES_DIR/bzImage-b"

grubenv="$BINARIES_DIR/efi-part/EFI/BOOT/grubenv"
rm -f "$grubenv"
grubeditenv="${HOST_DIR:-$BINARIES_DIR/../host}/bin/grub-editenv"
if [ ! -x "$grubeditenv" ]; then
    grubeditenv="$(command -v grub-editenv || true)"
fi
if [ -z "$grubeditenv" ] || [ ! -x "$grubeditenv" ]; then
    echo "post-image: grub-editenv is missing" >&2
    exit 1
fi
"$grubeditenv" "$grubenv" create
"$grubeditenv" "$grubenv" set fallback=A tries=0

sed -e "s/UUID_A/$uuid_a/g" -e "s/UUID_B/$uuid_b/g" \
    "$board_dir/grub.cfg" > "$BINARIES_DIR/efi-part/EFI/BOOT/grub.cfg"
sed -e "s/UUID_A/$uuid_a/g" -e "s/UUID_B/$uuid_b/g" \
    "$board_dir/genimage.cfg" > "$BINARIES_DIR/genimage.cfg"
support/scripts/genimage.sh -c "$BINARIES_DIR/genimage.cfg"
