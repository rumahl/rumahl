#!/usr/bin/env bash
# Builds, signs and verifies the example container package.
#
# Required:
#   RUMAHL_PACKAGE_CLI       path to the `rumahl-package` binary
#   RUMAHL_PACKAGE_KEYSTORE  signing keystore created by `rumahl-package keygen`
#   RUMAHL_PACKAGE_TRUST_STORE  trust store containing the same public key
#
# The resulting directory (`dist/`) can be imported in the shell's Advanced
# mode. A store envelope can wrap the same files.
set -euo pipefail

cd "$(dirname "$0")"

: "${RUMAHL_PACKAGE_CLI:?set RUMAHL_PACKAGE_CLI to the rumahl-package binary}"
: "${RUMAHL_PACKAGE_KEYSTORE:?set RUMAHL_PACKAGE_KEYSTORE to a signing keystore}"
: "${RUMAHL_PACKAGE_TRUST_STORE:?set RUMAHL_PACKAGE_TRUST_STORE to the trust store}"

docker build --pull -t rumahl-example-container:local .

rm -rf dist
mkdir -p dist/runtime
# The importer loads a Docker archive; it never pulls from a registry.
docker save rumahl-example-container:local -o dist/runtime/server.oci
cp manifest.json dist/package.json

"$RUMAHL_PACKAGE_CLI" sign \
  --package dist \
  --manifest manifest.json \
  --keystore "$RUMAHL_PACKAGE_KEYSTORE"
"$RUMAHL_PACKAGE_CLI" verify \
  --package dist \
  --trust-store "$RUMAHL_PACKAGE_TRUST_STORE"

echo "Built dist/ ($(du -h dist/runtime/server.oci | cut -f1) image archive)."
echo "Import it from the shell in Advanced mode."
