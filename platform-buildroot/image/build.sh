#!/usr/bin/env bash
# Build the rumahl OS Buildroot image for the QEMU x86-64 acceptance target.
#
# Wraps the manual sequence documented in image/README.md:
#   1. fetch and verify the pinned Buildroot source archive
#   2. configure the external tree and the staged-artifacts path
#   3. build the cross toolchain
#   4. cross-compile the Rust services with that toolchain
#   5. build the frontend bundle
#   6. stage target assets (deployment/stage.py)
#   7. build the system image
#
# Run on a Linux build host with the Buildroot host prerequisites
# (https://buildroot.org/downloads/manual/manual.html#requirement-mandatory).
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
external="$repo/platform-buildroot/image"
source_json="$external/buildroot-source.json"
target="x86_64-unknown-linux-gnu"

usage() {
  cat >&2 <<'EOF'
usage: build.sh [options]

Options:
  --defconfig NAME  Buildroot defconfig target (default: rumahl_qemu_x86_64_defconfig)
  --source DIR      extracted Buildroot source tree
                    (default: $RUMAHL_BUILDROOT_SOURCE or <repo>/buildroot/buildroot-<version>)
  --output DIR      Buildroot output directory
                    (default: $RUMAHL_BUILDROOT_OUTPUT or <repo>/buildroot/output)
  --artifacts DIR   staging directory for target assets, replaced on each run
                    (default: $RUMAHL_ARTIFACTS or <repo>/buildroot/artifacts)
  --download DIR    directory that caches the source archive
                    (default: the parent of --source)
  --jobs N          parallel build jobs (default: $RUMAHL_BUILDROOT_JOBS or nproc)
  --trust-store FILE  override the package trust store (default:
                      platform-buildroot/deployment/package-trust-store.json)
  --version VERSION   version written into platform.env (default: git describe)
  --first-boot-env FILE  bake an unattended first-boot setup file (dev only)
  --config-fragment FILE  merge a Kconfig fragment after the defconfig
                    (repeatable; used for BR2_CCACHE, see image/ccache.fragment)
  -h, --help        show this help
EOF
}

die() {
  echo "build.sh: $*" >&2
  exit 1
}

json_field() {
  python3 - "$source_json" "$1" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as stream:
    print(json.load(stream)[sys.argv[2]])
PY
}

# Fail before the long toolchain build if a required host tool is missing or if
# the host install is the uutils coreutils that Buildroot rejects.
for tool in cargo rustup node pnpm python3 curl make tar sha256sum realpath; do
  command -v "$tool" >/dev/null 2>&1 || die "required tool not found in PATH: $tool"
done
if install --version 2>/dev/null | grep -q uutils; then
  die "the host 'install' is uutils coreutils; Buildroot requires GNU install (see host-setup.sh)"
fi

version="$(json_field version)"
url="$(json_field url)"
sha256="$(json_field sha256)"
[ -n "$version" ] && [ -n "$url" ] && [ -n "$sha256" ] \
  || die "buildroot-source.json must define version, url and sha256"

defconfig="rumahl_qemu_x86_64_defconfig"
source="${RUMAHL_BUILDROOT_SOURCE:-$repo/buildroot/buildroot-$version}"
output="${RUMAHL_BUILDROOT_OUTPUT:-$repo/buildroot/output}"
artifacts="${RUMAHL_ARTIFACTS:-$repo/buildroot/artifacts}"
jobs="${RUMAHL_BUILDROOT_JOBS:-$(nproc)}"
trust_store="$repo/platform-buildroot/deployment/package-trust-store.json"
[ -f "$trust_store" ] || trust_store=""
os_version="$(git -C "$repo" describe --tags --always --dirty 2>/dev/null || echo 0.0.0-dev)"
os_version="${os_version#v}"
first_boot_env=""
config_fragments=()

while [ "$#" -gt 0 ]; do
  case "$1" in
    --defconfig) defconfig="$2"; shift 2 ;;
    --source) source="$2"; shift 2 ;;
    --output) output="$2"; shift 2 ;;
    --artifacts) artifacts="$2"; shift 2 ;;
    --download) download="$2"; shift 2 ;;
    --jobs) jobs="$2"; shift 2 ;;
    --trust-store) trust_store="$2"; shift 2 ;;
    --version) os_version="$2"; shift 2 ;;
    --first-boot-env) first_boot_env="$2"; shift 2 ;;
    --config-fragment) config_fragments+=("$2"); shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) usage; die "unknown option: $1" ;;
  esac
done

download="${download:-$(dirname "$source")}"
source="$(realpath -m "$source")"
output="$(realpath -m "$output")"
artifacts="$(realpath -m "$artifacts")"
download="$(realpath -m "$download")"

case "$artifacts" in
  /|"") die "refusing to use $artifacts as the artifacts directory" ;;
esac
[ -n "$jobs" ] || die "job count must not be empty"

# 1. Fetch, verify and extract the pinned Buildroot source.
if [ ! -d "$source" ]; then
  echo "==> Fetching Buildroot $version"
  mkdir -p "$download" "$(dirname "$source")"
  tarball="$download/buildroot-$version.tar.gz"
  if [ ! -f "$tarball" ]; then
    curl --fail --location "$url" --output "$tarball"
  fi
  echo "$sha256  $tarball" | sha256sum --check --status \
    || die "checksum mismatch for $tarball"
  tar --extract --gzip --file "$tarball" --directory "$download"
  if [ "$source" != "$download/buildroot-$version" ]; then
    mv "$download/buildroot-$version" "$source"
  fi
else
  echo "==> Reusing Buildroot source at $source"
fi

[ -x "$source/utils/config" ] || die "$source is not a Buildroot source tree"

# 2. Configure the external tree and the staged-artifacts path.
echo "==> Configuring $output"
make -C "$source" O="$output" BR2_EXTERNAL="$external" "$defconfig"
"$source/utils/config" --file "$output/.config" \
  --set-str BR2_PACKAGE_RUMAHL_SHELL_ARTIFACTS "$artifacts"
if [ "${#config_fragments[@]}" -gt 0 ]; then
  merge="$source/support/kconfig/merge_config.sh"
  [ -x "$merge" ] || die "merge_config.sh not found in the Buildroot source"
  for fragment in "${config_fragments[@]}"; do
    [ -f "$fragment" ] || die "config fragment not found: $fragment"
    echo "==> Merging config fragment $(basename "$fragment")"
    # -O makes merge_config.sh write the merged result back to
    # $output/.config; with only -m it would write to ./.config.
    "$merge" -m -O "$output" "$output/.config" "$(realpath "$fragment")"
  done
fi
make -C "$source" O="$output" olddefconfig

# 3. The Rust services must be built with this image's toolchain.
echo "==> Building cross toolchain (-j$jobs)"
make -C "$source" O="$output" -j"$jobs" toolchain

# 4. Cross-compile the platform service and the runtime supervisor. The C
#    compiler variables let C dependencies (for example SQLite) use the
#    Buildroot toolchain instead of the host toolchain.
echo "==> Cross-compiling Rust services"
rustup target add "$target"
linker="$output/host/bin/x86_64-buildroot-linux-gnu-gcc"
[ -x "$linker" ] || die "expected cross linker at $linker"
export CARGO_TARGET_DIR="$repo/target/buildroot"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$linker"
export CC_x86_64_unknown_linux_gnu="$linker"
cargo build --locked --release --target "$target" -p rumahl-platform-service
cargo build --locked --release --target "$target" \
  -p rumahl-platform-buildroot --bin rumahl-runtime-supervisor
cargo build --locked --release --target "$target" \
  -p rumahl-platform-buildroot --bin rumahl-host-config
cargo build --locked --release --target "$target" \
  -p rumahl-platform-buildroot --bin rumahl-system-update

# 5. Build the frontend bundle the image serves.
echo "==> Building frontend"
(cd "$repo/frontend" && pnpm install --frozen-lockfile && pnpm build)

# 6. Stage target assets into a fresh directory. stage.py refuses to overwrite.
echo "==> Staging target assets into $artifacts"
rm -rf "$artifacts"
stage_args=(--binary "$repo/target/buildroot/$target/release/rumahl-platform-service"
  --supervisor-binary "$repo/target/buildroot/$target/release/rumahl-runtime-supervisor"
  --host-config-binary "$repo/target/buildroot/$target/release/rumahl-host-config"
  --system-update-binary "$repo/target/buildroot/$target/release/rumahl-system-update"
  --output "$artifacts")
if [ -n "$trust_store" ]; then
  stage_args+=(--trust-store "$(realpath "$trust_store")")
fi
if [ -n "$first_boot_env" ]; then
  stage_args+=(--first-boot-env "$(realpath "$first_boot_env")")
fi
stage_args+=(--version "$os_version")
python3 "$repo/platform-buildroot/deployment/stage.py" "${stage_args[@]}"

# 7. Build the image. A previously built local package must be cleaned so it
#    picks up the freshly staged assets.
if compgen -G "$output/build/rumahl-shell-*" >/dev/null; then
  echo "==> Cleaning previous rumahl-shell package build"
  make -C "$source" O="$output" rumahl-shell-dirclean
fi
# Stale development-only files must not survive an incremental target tree.
if [ -z "$first_boot_env" ]; then
  rm -f "$output/target/etc/rumahl/first-boot.env"
fi
if [ -z "$trust_store" ]; then
  rm -f "$output/target/etc/rumahl/package-trust-store.json"
fi
echo "==> Building system image (-j$jobs)"
make -C "$source" O="$output" -j"$jobs"

echo
echo "Images in $output/images:"
ls -1 "$output/images" 2>/dev/null || true
if [ "$defconfig" = "rumahl_qemu_x86_64_defconfig" ]; then
  echo "Boot with: $repo/platform-buildroot/image/boot.sh --output '$output'"
else
  echo "Disk image: $output/images/rumahl-disk.img"
  echo "Boot with: $repo/platform-buildroot/image/boot-uefi.sh '$output'"
fi
