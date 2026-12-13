#!/bin/sh
# Materialize a vendor package into a per-installation rootfs.
#
# The signed package manifest supplies only data: an apt repository, package
# name, the vendor signing key and its pinned fingerprint, and the relative
# binary to run. This helper adds that repository with `signed-by`, lets apt
# verify the repository metadata, downloads the named package, and extracts it
# with dpkg-deb. It never runs a command supplied by the package.
set -eu

source=
package=
key_url=
fingerprint=
executable=
rootfs=

while [ "$#" -gt 0 ]; do
    case "$1" in
        --source) source=$2 ;;
        --package) package=$2 ;;
        --key) key_url=$2 ;;
        --fingerprint) fingerprint=$2 ;;
        --executable) executable=$2 ;;
        --rootfs) rootfs=$2 ;;
        *) echo "upstream-rootfs: unknown argument $1" >&2; exit 2 ;;
    esac
    shift 2
done

for value in "$source" "$package" "$key_url" "$fingerprint" "$executable" "$rootfs"; do
    if [ -z "$value" ]; then
        echo "upstream-rootfs: missing required argument" >&2
        exit 2
    fi
done

case "$source" in
    https://*/) ;;
    https://*) source="$source/" ;;
    *) echo "upstream-rootfs: repository must be HTTPS" >&2; exit 2 ;;
esac
case "$executable" in
    /*|*..*) echo "upstream-rootfs: executable must stay inside the rootfs" >&2; exit 2 ;;
esac

# Work beside the destination, not in /tmp: a browser package is larger than
# a small tmpfs, and the state filesystem already has room for the rootfs.
work="$(dirname -- "$rootfs")/.upstream-work"
rm -rf "$work"
mkdir -p "$work"
trap 'rm -rf "$work"' EXIT INT TERM
mkdir -p \
    "$work/etc/apt/apt.conf.d" \
    "$work/etc/apt/preferences.d" \
    "$work/var/lib/apt/lists/partial" \
    "$work/var/cache/apt/archives/partial" \
    "$work/var/lib/dpkg"
: > "$work/var/lib/dpkg/status"

key_file="$work/key.asc"
if command -v curl >/dev/null 2>&1; then
    curl -fsSL --proto '=https' --tlsv1.2 --max-filesize 1048576 -o "$key_file" "$key_url"
elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$key_file" "$key_url"
else
    echo "upstream-rootfs: curl or wget is required" >&2
    exit 3
fi

actual=$(gpg --batch --no-tty --with-colons --import-options show-only \
    --import "$key_file" 2>/dev/null \
    | awk -F: '$1 == "fpr" { print $10; exit }')
expected=$(printf '%s' "$fingerprint" | tr -d ' :' | tr '[:lower:]' '[:upper:]')
actual=$(printf '%s' "$actual" | tr -d ' :' | tr '[:lower:]' '[:upper:]')
if [ -z "$actual" ] || [ "$actual" != "$expected" ]; then
    echo "upstream-rootfs: vendor key fingerprint does not match" >&2
    exit 4
fi

keyring="$work/vendor-keyring.gpg"
if head -c 5 "$key_file" | grep -q -- '-----'; then
    gpg --batch --yes --dearmor --output "$keyring" "$key_file" 2>/dev/null
else
    cp "$key_file" "$keyring"
fi

printf 'deb [signed-by=%s] %s stable main\n' "$keyring" "$source" > "$work/sources.list"
apt_opts="-o Dir::Etc::sourcelist=$work/sources.list -o Dir::Etc::sourceparts=- -o Dir::State=$work/var/lib/apt -o Dir::State::status=$work/var/lib/dpkg/status -o Dir::State::lists=$work/var/lib/apt/lists -o Dir::State::extended_states=$work/var/lib/apt/extended_states -o Dir::Cache=$work/var/cache/apt -o Dir::Cache::archives=$work/var/cache/apt/archives -o Dir::Cache::pkgcache=$work/var/cache/apt/pkgcache.bin -o Dir::Cache::srcpkgcache=$work/var/cache/apt/srcpkgcache.bin -o APT::Get::List-Cleanup=0 -o Acquire::https::Verify-Peer=true"
# shellcheck disable=SC2086
apt-get $apt_opts update >/dev/null
# shellcheck disable=SC2086
(cd "$work" && apt-get $apt_opts download "$package" >/dev/null)

deb=$(find "$work" -maxdepth 1 -type f -name '*.deb' | head -n 1)
if [ -z "$deb" ]; then
    echo "upstream-rootfs: apt produced no package" >&2
    exit 5
fi

rm -rf "$rootfs"
mkdir -p "$rootfs"
dpkg-deb -x "$deb" "$rootfs"
if [ ! -f "$rootfs/$executable" ]; then
    echo "upstream-rootfs: package does not contain $executable" >&2
    exit 6
fi
