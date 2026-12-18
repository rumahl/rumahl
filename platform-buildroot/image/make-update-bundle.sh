#!/usr/bin/env bash
# Build a signed rumahl OS A/B update bundle from a built rootfs and kernel.
#
# Example:
#   make-update-bundle.sh --version 1.2.0 --rootfs images/rootfs.ext2 \
#     --kernel images/bzImage --keystore update-key.json --output rumahl-update-1.2.0.tar.zst \
#     --schema-version 2 --min-schema-version 2 --min-installed-version 0.1.0
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
binary="${RUMAHL_UPDATE_BUNDLE_BIN:-$repo/target/debug/rumahl-update-bundle}"
if [ ! -x "$binary" ]; then
  (cd "$repo" && cargo build --locked -p rumahl-app-packages --bin rumahl-update-bundle)
fi
exec "$binary" "$@"
