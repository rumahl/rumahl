#!/bin/sh
# Entry point kept for the installer's configured helper path. The implementation
# uses Python's standard library plus gpg so it also works on Buildroot images
# without apt, dpkg or ar.
set -eu
here="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
if [ -x /usr/bin/python3 ]; then
    exec /usr/bin/python3 -B "$here/upstream-rootfs.py" "$@"
fi
exec python3 -B "$here/upstream-rootfs.py" "$@"
