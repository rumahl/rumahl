#!/usr/bin/env bash
# Run the developer shell with the VM streaming adapter, using the guest
# compositor for app-only capture and one guest window per Shell window.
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
# The developer instance runs unprivileged on this host, so the Terminal app
# can offer its native host shell (still gated by Developer mode, Owner/Admin
# role and per-session password confirmation) next to the VM sandbox shell.
export RUMAHL_TERMINAL_HOST="${RUMAHL_TERMINAL_HOST:-1}"
# The validated 2026-12-12 launch: the distro browser runs on the guest
# compositor's Wayland socket, so Chrome draws its own titlebar and controls.
# Keep app-run.sh for the store install, but let this override win for the
# developer VM.
export RUMAHL_VM_SESSION_COMMAND="${RUMAHL_VM_SESSION_COMMAND:-/opt/rumahl-compositor/run.sh -- /usr/bin/google-chrome --disable-dev-shm-usage --start-maximized --restore-last-session --enable-features=PeriodicBackgroundSync}"
export RUMAHL_VM_FALLBACK_SESSION_COMMAND="${RUMAHL_VM_FALLBACK_SESSION_COMMAND:-/opt/rumahl-compositor/run.sh -- /usr/bin/google-chrome --disable-dev-shm-usage --start-maximized --restore-last-session --enable-features=PeriodicBackgroundSync}"

exec node frontend/packages/ssr/dev/start.js \
  --port "${RUMAHL_DEV_PORT:-8443}" \
  --host 127.0.0.1 \
  --binary "$repo/target/debug/rumahl-platform-service"
