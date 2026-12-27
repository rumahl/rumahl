#!/usr/bin/env bash
# Send the terminal container's stdin/stdout over SSH without an SSH PTY.
set -euo pipefail

case "${1:-}" in
  run|rm) ;;
  *) exit 2 ;;
esac
remote_command=docker
for arg in "$@"; do
  escaped=${arg//\'/\'\\\'\'}
  remote_command+=" '$escaped'"
done
exec ssh -T -i "${RUMAHL_VM_KEY:?}" -o BatchMode=yes -o StrictHostKeyChecking=accept-new \
  "${RUMAHL_VM_SSH:?}" "$remote_command"
