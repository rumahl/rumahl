#!/usr/bin/env bash
# Build the rumahl Streaming Engine on our own Selkies base image.
#
# The base is built from the upstream `addons/base` Dockerfile rather than
# modifying a published desktop image. Point SELKIES_SRC at the Selkies source
# tree to build (our fork, or a checkout of selkies-project/selkies). Without it
# the script fetches SELKIES_REPO at SELKIES_REF into .build/selkies.
#
# The engine needs two source patches, applied idempotently:
#   engine/base/rumahl-base.patch            bundle build copies scripts/ci/fetch.sh
#   engine/selkies/rumahl-multidisplay.patch  display2..displayN, no stream takeover
# The second patch is against the pinned Selkies commit; keep SELKIES_REF there
# unless you are maintaining a rebased patch.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SELKIES_REPO="${SELKIES_REPO:-https://github.com/selkies-project/selkies.git}"
SELKIES_REF="${SELKIES_REF:-bfc7d88}"
SELKIES_SRC="${SELKIES_SRC:-$root/.build/selkies}"
BASE_TAG="${BASE_TAG:-rumahl/streaming-engine-base:dev}"
DESKTOP_TAG="${DESKTOP_TAG:-rumahl/streaming-desktop:dev}"
ENGINE_TAG="${ENGINE_TAG:-rumahl/streaming-engine:dev}"
COMPOSITOR_TAG="${COMPOSITOR_TAG:-rumahl/guest-compositor:dev}"

if [[ ! -f "$SELKIES_SRC/addons/base/Dockerfile" ]]; then
  mkdir -p "$(dirname "$SELKIES_SRC")"
  if [[ ! -d "$SELKIES_SRC/.git" ]]; then
    git init -q "$SELKIES_SRC"
    git -C "$SELKIES_SRC" remote add origin "$SELKIES_REPO"
  fi
  git -C "$SELKIES_SRC" fetch --depth 1 origin "$SELKIES_REF"
  git -C "$SELKIES_SRC" checkout -q --detach FETCH_HEAD
fi

# The upstream base Dockerfile's in-image bundle build calls scripts/ci/fetch.sh,
# which its web stage did not copy. Add the fetcher so a source build works
# without a prebuilt bundle.
if ! grep -q "scripts/ci/fetch.sh ./scripts/ci/" "$SELKIES_SRC/addons/base/Dockerfile"; then
  patch -d "$SELKIES_SRC" -p1 --forward < "$root/engine/base/rumahl-base.patch"
fi

# display2..displayN and the removal of the one-secondary takeover. The marker
# is the generic display-number parser exported by the fork.
if ! grep -q "display_number, wayland_output_id" "$SELKIES_SRC/crates/selkies/src/display/mod.rs"; then
  patch -d "$SELKIES_SRC" -p1 --forward < "$root/engine/selkies/rumahl-multidisplay.patch"
fi

# The base addon builds the Selkies server and web client from this source
# tree. It needs the bundle toolchain image on first build.
docker build \
  -f "$SELKIES_SRC/addons/base/Dockerfile" \
  -t "$BASE_TAG" \
  ${SELKIES_BUILD_ARGS:-} \
  "$SELKIES_SRC"

# The desktop layer is the 1:1 Selkies desktop image built on our base: the
# desktop addon supplies Chrome, its launcher flags and the session desktop.
docker build \
  -f "$SELKIES_SRC/addons/desktop/Dockerfile" \
  -t "$DESKTOP_TAG" \
  --build-arg BASE_IMAGE="$BASE_TAG" \
  ${DESKTOP_BUILD_ARGS:-} \
  "$SELKIES_SRC"

docker build \
  -f "$root/guest/compositor/Dockerfile" \
  -t "$ENGINE_TAG" \
  -t "$COMPOSITOR_TAG" \
  --build-arg BASE="$DESKTOP_TAG" \
  ${ENGINE_BUILD_ARGS:-} \
  "$root/guest/compositor"

printf 'Built %s (base %s, desktop %s, compositor alias %s)\n' "$ENGINE_TAG" "$BASE_TAG" "$DESKTOP_TAG" "$COMPOSITOR_TAG"
