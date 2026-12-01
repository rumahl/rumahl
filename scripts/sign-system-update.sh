#!/usr/bin/env bash
# Sign an unsigned A/B update bundle offline.
#
# CI can build the bundle but must never hold the signing key. Run this on the
# signing machine, then attach the signed bundle to the GitHub release under the
# name rumahl-update-<version>.tar.zst. The device verifies the signature
# against /etc/rumahl/system-update-keys.json before writing any slot.
set -euo pipefail

unsigned=""
key=""
key_id=""
out=""

usage() {
    cat >&2 <<'EOF'
usage: sign-system-update.sh --unsigned FILE --key PEM --key-id ID --out FILE

  --unsigned FILE  bundle produced by make-update.sh (*.tar.zst.unsigned)
  --key PEM        Ed25519 private key (never commit or copy to CI)
  --key-id ID      key ID registered in the device trust store
  --out FILE       signed output bundle (rumahl-update-<version>.tar.zst)
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --unsigned) unsigned="$2"; shift 2 ;;
        --key) key="$2"; shift 2 ;;
        --key-id) key_id="$2"; shift 2 ;;
        --out) out="$2"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) usage; exit 2 ;;
    esac
done

[ -n "$unsigned" ] && [ -n "$key" ] && [ -n "$key_id" ] && [ -n "$out" ] || { usage; exit 2; }
[ -f "$unsigned" ] || { echo "sign-system-update: bundle not found: $unsigned" >&2; exit 1; }
[ -f "$key" ] || { echo "sign-system-update: key not found: $key" >&2; exit 1; }
case "$key_id" in
    *[!A-Za-z0-9._-]*|"") echo "sign-system-update: invalid key id" >&2; exit 1 ;;
esac

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

zstd -dc "$unsigned" | tar -x -C "$work" --no-same-owner --no-same-permissions
members="$(cd "$work" && ls -A | sort | tr '\n' ' ')"
[ "$members" = "bzImage manifest.json rootfs.ext4 " ] \
    || { echo "sign-system-update: unexpected bundle members: $members" >&2; exit 1; }

python3 - "$work" "$key" "$key_id" <<'PY'
import base64
import json
import pathlib
import subprocess
import sys

work = pathlib.Path(sys.argv[1])
key = sys.argv[2]
key_id = sys.argv[3]
manifest = json.loads((work / "manifest.json").read_text())
if manifest.get("signature"):
    raise SystemExit("sign-system-update: bundle is already signed")
manifest["keyId"] = key_id
canonical = "\n".join([
    "rumahl-update-v1",
    manifest["version"],
    manifest["rootfs"]["sha256"],
    manifest["kernel"]["sha256"],
    key_id,
])
canonical_file = work / "canonical.txt"
canonical_file.write_text(canonical)
signature = subprocess.run(
    ["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", str(canonical_file)],
    check=True, capture_output=True,
).stdout
manifest["signature"] = base64.urlsafe_b64encode(signature).decode().rstrip("=")
(work / "manifest.json").write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
print(f"signed {manifest['version']} with {key_id}")
PY

tar -C "$work" -cf - manifest.json rootfs.ext4 bzImage | zstd -T0 -19 --force -o "$out"
echo "wrote $out"
