#!/usr/bin/env bash
# Build the A/B update bundle from an image build.
#
# The bundle is a zstd-compressed tar with exactly three members:
#   manifest.json  version, payload sizes and SHA-256 digests
#   rootfs.ext4   the slot filesystem
#   bzImage       the matching kernel
#
# The manifest is unsigned here. Sign it offline with
# scripts/sign-system-update.sh before attaching the bundle to a release; the
# device refuses an update whose manifest carries no trusted signature.
set -euo pipefail

rootfs=""
kernel=""
version=""
out=""
key=""
key_id=""

usage() {
    cat >&2 <<'EOF'
usage: make-update.sh --rootfs PATH --kernel PATH --version VERSION --out FILE
                      [--key PEM --key-id ID]

  --rootfs PATH    root filesystem image (rootfs.ext2 from the build)
  --kernel PATH    bzImage from the same build
  --version VALUE  release version written into the manifest
  --out FILE       output bundle path (*.tar.zst, unsigned unless --key is set)
  --key PEM        Ed25519 private key for an offline-signed bundle
  --key-id ID      key ID registered in /etc/rumahl/system-update-keys.json
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --rootfs) rootfs="$2"; shift 2 ;;
        --kernel) kernel="$2"; shift 2 ;;
        --version) version="$2"; shift 2 ;;
        --out) out="$2"; shift 2 ;;
        --key) key="$2"; shift 2 ;;
        --key-id) key_id="$2"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) usage; exit 2 ;;
    esac
done

[ -n "$rootfs" ] && [ -n "$kernel" ] && [ -n "$version" ] && [ -n "$out" ] || { usage; exit 2; }
[ -f "$rootfs" ] || { echo "make-update.sh: rootfs not found: $rootfs" >&2; exit 1; }
[ -f "$kernel" ] || { echo "make-update.sh: kernel not found: $kernel" >&2; exit 1; }
case "$version" in
    *[!A-Za-z0-9._-]*|"") echo "make-update.sh: invalid version" >&2; exit 1 ;;
esac

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

cp "$rootfs" "$work/rootfs.ext4"
cp "$kernel" "$work/bzImage"

python3 - "$work" "$version" "$key" "$key_id" <<'PY'
import base64
import hashlib
import json
import pathlib
import subprocess
import sys

work = pathlib.Path(sys.argv[1])
version = sys.argv[2]
key = sys.argv[3]
key_id = sys.argv[4]

def digest(path):
    hasher = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            hasher.update(chunk)
            size += len(chunk)
    return hasher.hexdigest(), size

rootfs_sha, rootfs_size = digest(work / "rootfs.ext4")
kernel_sha, kernel_size = digest(work / "bzImage")

manifest = {
    "formatVersion": 1,
    "version": version,
    "keyId": key_id or "unsigned",
    "rootfs": {"name": "rootfs.ext4", "bytes": rootfs_size, "sha256": rootfs_sha},
    "kernel": {"name": "bzImage", "bytes": kernel_size, "sha256": kernel_sha},
    "signature": "",
}

if key:
    canonical = f"rumahl-update-v1\n{version}\n{rootfs_sha}\n{kernel_sha}\n{key_id}"
    canonical_file = work / "canonical.txt"
    canonical_file.write_text(canonical)
    signature = subprocess.run(
        ["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", str(canonical_file)],
        check=True, capture_output=True,
    ).stdout
    manifest["signature"] = base64.urlsafe_b64encode(signature).decode().rstrip("=")

(work / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
print(f"rootfs {rootfs_sha} {rootfs_size} bytes")
print(f"kernel {kernel_sha} {kernel_size} bytes")
print("signed" if key else "unsigned")
PY

tar -C "$work" -cf - manifest.json rootfs.ext4 bzImage | zstd -T0 -19 --force -o "$out"
echo "wrote $out"
