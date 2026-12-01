#!/bin/sh
# Sign the Secure Boot chain of a rumahl image.
#
# Firmware verifies the GRUB EFI binary; GRUB then loads the per-slot kernels.
# Signing is opt-in: without RUMAHL_SECURE_BOOT_KEY/CERT the image keeps the
# unsigned chain and Secure Boot must stay disabled.
#
# Required tools: sbsign and sbverify (sbsigntools) on the build host.
# Operator keys are never part of the repository.
set -eu
binaries="${BINARIES_DIR:?BINARIES_DIR is not set}"

key="${RUMAHL_SECURE_BOOT_KEY:?RUMAHL_SECURE_BOOT_KEY is not set}"
cert="${RUMAHL_SECURE_BOOT_CERT:?RUMAHL_SECURE_BOOT_CERT is not set}"
enforce="${RUMAHL_SECURE_BOOT_ENFORCE:-0}"

[ -f "$key" ] || { echo "sign-secure-boot: key not found: $key" >&2; exit 1; }
[ -f "$cert" ] || { echo "sign-secure-boot: certificate not found: $cert" >&2; exit 1; }
command -v sbsign >/dev/null 2>&1 || { echo "sign-secure-boot: sbsign is required" >&2; exit 1; }
command -v sbverify >/dev/null 2>&1 || { echo "sign-secure-boot: sbverify is required" >&2; exit 1; }

sign() {
    target="$1"
    [ -f "$target" ] || { echo "sign-secure-boot: missing $target" >&2; exit 1; }
    sbsign --key "$key" --cert "$cert" --output "$target.signed" "$target" >/dev/null
    mv "$target.signed" "$target"
    sbverify --cert "$cert" "$target" >/dev/null
    echo "signed $target"
}

efi="$binaries/efi-part/EFI/BOOT/bootx64.efi"
[ -f "$efi" ] || { echo "sign-secure-boot: GRUB EFI binary not found" >&2; exit 1; }
sign "$efi"
for kernel in "$binaries/bzImage-a" "$binaries/bzImage-b"; do
    [ -f "$kernel" ] && sign "$kernel"
done

# The certificate is published on the ESP so an operator can enroll the same
# key in the firmware's db, and so GRUB could trust it if enforcement is on.
cp "$cert" "$binaries/efi-part/EFI/BOOT/rumahl-secureboot.crt"

mode="signed"
if [ "$enforce" = "1" ]; then
    mode="enforcing"
fi
printf '%s\n' "$mode" > "$binaries/efi-part/EFI/BOOT/secure-boot-mode"
echo "secure boot: $mode (enroll the certificate in the firmware db)"
