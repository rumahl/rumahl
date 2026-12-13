#!/usr/bin/env bash
# Run the developer shell with the VM streaming adapter, using the guest
# compositor and the image's Chrome. This is the configuration validated on
# 2026-12-12: app-only capture, native Chrome chrome and one guest window per
# Shell window.
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
cd "$repo"
export PATH="${HOME}/.local/share/pnpm:${PATH}"

export RUMAHL_STREAM_ENGINE="${RUMAHL_STREAM_ENGINE:-$repo/scripts/rumahl-vm-engine.sh}"
export RUMAHL_VM_SSH="${RUMAHL_VM_SSH:-kaimdt@100.123.35.1}"
export RUMAHL_VM_KEY="${RUMAHL_VM_KEY:-$HOME/.ssh/rumahl-vm}"
export RUMAHL_VM_IMAGE="${RUMAHL_VM_IMAGE:-rumahl/streaming-engine:dev}"
export RUMAHL_VM_NETWORK="${RUMAHL_VM_NETWORK:-host}"
export RUMAHL_STREAM_TURN="${RUMAHL_STREAM_TURN:-adapter}"
export RUMAHL_STREAM_HOST_DISPLAY="${RUMAHL_STREAM_HOST_DISPLAY:-wayland-2}"
export RUMAHL_VM_SESSION_COMMAND="${RUMAHL_VM_SESSION_COMMAND:-/opt/rumahl-compositor/run.sh -- /usr/bin/google-chrome --no-sandbox --disable-dev-shm-usage --start-maximized --restore-last-session}"

exec node frontend/packages/ssr/dev/start.js \
  --port "${RUMAHL_DEV_PORT:-8443}" \
  --host 127.0.0.1 \
  --binary "$repo/target/debug/rumahl-platform-service"
