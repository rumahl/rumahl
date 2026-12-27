#!/usr/bin/env bash
# Development bridge: mirror the streaming host's rumahl home into the
# platform's Files "Home" area.
#
# In production the container host and the OS are the same machine, so the
# home directories are simply the account's. The VM is a separate container
# host in development; this loop copies its standard home directories into
# RUMAHL_HOME_ROOT so the Files app sees the files a streamed app writes
# (for example a browser download).
set -uo pipefail

ssh_target="${RUMAHL_VM_SSH:-}"
if [[ -z "$ssh_target" ]]; then
    exit 0
fi
key="${RUMAHL_VM_KEY:-$HOME/.ssh/rumahl-vm}"
local_root="${RUMAHL_HOME_ROOT:-}"
if [[ -z "$local_root" ]]; then
    echo "dev-stream-home-sync: RUMAHL_HOME_ROOT is required" >&2
    exit 2
fi
ssh_base=(ssh -n -i "$key" -o BatchMode=yes -o ConnectTimeout=10 "$ssh_target")
remote_home="$("${ssh_base[@]}" 'printf %s "$HOME"' 2>/dev/null || true)"
if [[ -z "$remote_home" ]]; then
    echo "dev-stream-home-sync: cannot resolve the remote home" >&2
    exit 2
fi

mkdir -p "$local_root"
dirs=(Desktop Documents Downloads Music Pictures Videos)
for dir in "${dirs[@]}"; do
    mkdir -p "$local_root/$dir"
done

while true; do
    for dir in "${dirs[@]}"; do
        rsync -az --delete \
            -e "ssh -i $(printf '%q' "$key") -o BatchMode=yes -o ConnectTimeout=10" \
            "$ssh_target:$remote_home/rumahl-vm/home/$dir/" "$local_root/$dir/" \
            >/dev/null 2>&1 || true
    done
    sleep 2
done
