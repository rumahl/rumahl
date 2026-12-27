#!/usr/bin/env bash
# Downloads the pinned Selkies wheel into the ignored developer state and
# extracts the server binaries. The OS dev server points at this copy; nothing
# is installed system-wide and no Docker is required.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
state="${RUMAHL_DEV_STATE:-$repo/.rumahl-dev}"
version="${RUMAHL_STREAM_ENGINE_VERSION:-2.3.0}"
target="$state/streaming-engine"

mkdir -p "$state" "$target"
chmod 700 "$state" "$target"
if [ ! -f "$state/development-state.json" ]; then
  printf '{"kind":"rumahl-development-v1"}\n' > "$state/development-state.json"
  chmod 600 "$state/development-state.json"
fi

if [ -x "$target/selkies" ] && [ -x "$target/selkies-desktop" ]; then
  echo "Streaming engine already present: $target/selkies"
  exit 0
fi

python3 - "$version" "$target" <<'PY'
import json
import pathlib
import platform
import sys
import urllib.request
import zipfile

version, target = sys.argv[1], pathlib.Path(sys.argv[2])
machine = platform.machine().lower()
if machine in ("x86_64", "amd64"):
    tag = "manylinux_2_17_x86_64"
elif machine in ("aarch64", "arm64"):
    tag = "manylinux_2_28_aarch64"
else:
    raise SystemExit(f"unsupported architecture for the Selkies wheel: {machine}")

metadata = json.load(urllib.request.urlopen(
    f"https://pypi.org/pypi/selkies/{version}/json", timeout=30
))
wheel = next((entry for entry in metadata["urls"]
              if entry["filename"].endswith(f"{tag}.whl")), None)
if wheel is None:
    raise SystemExit(f"no {tag} wheel for Selkies {version}")

temporary = target / ".selkies.whl"
print(f"Downloading Selkies {version} ({wheel['size'] / 1024 / 1024:.0f} MiB)…")
urllib.request.urlretrieve(wheel["url"], temporary)
try:
    with zipfile.ZipFile(temporary) as archive:
        for member in archive.namelist():
            if not (member.endswith(".data/scripts/selkies")
                    or member.endswith(".data/scripts/selkies-desktop")):
                continue
            destination = target / pathlib.Path(member).name
            with archive.open(member) as source, open(destination, "wb") as output:
                output.write(source.read())
            destination.chmod(0o700)
finally:
    temporary.unlink(missing_ok=True)
PY

echo "Streaming engine: $target/selkies"
echo "The dev server starts the Selkies desktop panel by default. Override it with:"
echo "  RUMAHL_STREAM_SESSION_COMMAND='<wayland command>' pnpm --dir frontend dev"
