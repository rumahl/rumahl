#!/usr/bin/env bash
# Development-only streaming engine adapter.
#
# The platform supervisor in production starts a trusted engine binary directly.
# For container development this script presents the same command-line contract
# but runs the session inside Docker on a separate VM and forwards the engine's
# private Unix socket back to the workstation over SSH.
#
#   RUMAHL_STREAM_ENGINE=$PWD/scripts/rumahl-vm-engine.sh \
#   RUMAHL_VM_SSH=kaimdt@100.123.35.1 \
#     node frontend/packages/ssr/dev/start.js --port 8450
#
# The target app, its display stack and the engine all live in the container.
# Only the opaque engine socket crosses the SSH connection; the app sees no host
# filesystem, display or credential.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
portal_source="$repo_root/guest/compositor/file-portal.py"

remote="${RUMAHL_VM_SSH:-kaimdt@100.123.35.1}"
key="${RUMAHL_VM_KEY:-$HOME/.ssh/rumahl-vm}"
image="${RUMAHL_VM_IMAGE:-rumahl/streaming-engine:dev}"
# Extra `docker create` arguments for development debugging, for example
# RUMAHL_VM_DOCKER_ARGS='--cap-add=SYS_PTRACE --security-opt seccomp=unconfined'
# so gdb can attach to the guest compositor. Empty by default.
declare -a docker_extra=()
if [[ -n "${RUMAHL_VM_DOCKER_ARGS:-}" ]]; then
  read -r -a docker_extra <<< "${RUMAHL_VM_DOCKER_ARGS}"
fi
entrypoint="${RUMAHL_VM_ENTRYPOINT:-/usr/local/bin/selkies}"
session_command="${RUMAHL_VM_SESSION_COMMAND:-${RUMAHL_VM_FALLBACK_SESSION_COMMAND:-google-chrome --disable-dev-shm-usage --start-maximized --restore-last-session --enable-features=PeriodicBackgroundSync}}"
case "$session_command" in
  *google-chrome*|*chromium*|*microsoft-edge*|*brave*|*app-run.sh*)
    case "$session_command" in *PeriodicBackgroundSync*) ;; *) session_command="$session_command --enable-features=PeriodicBackgroundSync" ;; esac
    ;;
esac
# Development target mapping: the "default" entrypoint is the demo whose app
# has no client-side topbar; the streaming host draws the rumahl default one.
if [[ "${RUMAHL_STREAM_APP_ENTRYPOINT:-}" == "default" ]]; then
  session_command="/opt/rumahl-compositor/run.sh -- /opt/rumahl-compositor/default-demo.sh"
fi
ssh_base=(ssh -n -i "$key" -o BatchMode=yes -o StrictHostKeyChecking=accept-new "$remote")

runtime=""
socket=""
declare -a passthrough=()
while (($#)); do
  case "$1" in
    --runtime-dir)
      runtime="$2"
      shift 2
      ;;
    --unix-socket)
      socket="$2"
      shift 2
      ;;
    --session)
      # The in-container session command comes from RUMAHL_VM_SESSION_COMMAND.
      shift 2
      ;;
    session)
      shift
      ;;
    *)
      passthrough+=("$1")
      shift
      ;;
  esac
done

if [[ -z "$runtime" || -z "$socket" ]]; then
  echo "rumahl-vm-engine: --runtime-dir and --unix-socket are required" >&2
  exit 2
fi

base="$(basename "$runtime")"
remote_dir="/tmp/rumahl-s-$base"
remote_socket="$remote_dir/stream.sock"
# Keep the bridge outside the engine runtime dir: `selkies session` empties
# that directory at startup and would delete the forwarded socket before the
# guest compositor connects.
remote_bridge_dir="/tmp/rumahl-b-$base"
remote_bridge="$remote_bridge_dir/bridge.sock"
bridge_local="${RUMAHL_STREAM_BRIDGE_SOCKET:-}"
name="rumahl-s-$base"

# The supervisor gives each installation a persistent state directory. Its
# basename is the installation id; mirror it under the VM user's home so the
# browser profile (tabs, history, logins) survives a session or engine restart.
state_dir="${RUMAHL_STREAM_STATE_DIR:-}"
state_config=""
state_share=""
remote_home="$("${ssh_base[@]}" 'printf %s "$HOME"')"
if [[ -n "$state_dir" ]]; then
  state_id="$(basename "$state_dir")"
  remote_state="$remote_home/rumahl-vm/streaming-state/$state_id"
  # Mount the directories themselves, not a file below them: a bind mount whose
  # parent is missing makes Docker create that parent as root, and the app can
  # then no longer write its own config (mimeapps, dconf, ...).
  "${ssh_base[@]}" "mkdir -p $(printf '%q' "$remote_state/config") $(printf '%q' "$remote_state/local-share") && chmod 700 $(printf '%q' "$remote_state") $(printf '%q' "$remote_state/config") $(printf '%q' "$remote_state/local-share")"
  state_config="$remote_state/config:/home/rumahl/.config"
  state_share="$remote_state/local-share:/home/rumahl/.local/share"
fi

# App data is also mirrored into the shell's Apps area so Files can browse the
# browser profile. The installation already identifies the account, but the
# explicit user path keeps multiple accounts separate in one app directory.
host_app_data=""
app_id="${RUMAHL_STREAM_APP_ID:-}"
user_id="${RUMAHL_STREAM_USER_ID:-}"
apps_root="${RUMAHL_APPS_ROOT:-}"
profile_sync_pid=""
if [[ -n "$app_id" && -n "$user_id" && -n "$apps_root" && -n "${remote_state:-}" ]]; then
  case "$app_id" in */*|.|..) app_id="" ;; esac
  case "$user_id" in */*|.|..) user_id="" ;; esac
fi
if [[ -n "$app_id" && -n "$user_id" && -n "$apps_root" ]]; then
  host_app_data="$apps_root/$app_id/$user_id"
  mkdir -p "$host_app_data/config" "$host_app_data/local-share"
  chmod 700 "$apps_root/$app_id" "$host_app_data" "$host_app_data/config" "$host_app_data/local-share"
fi
profile_ssh="ssh -i $(printf '%q' "$key") -o BatchMode=yes -o StrictHostKeyChecking=accept-new"
# Chromium's profile singleton refers to a process and socket in one container.
# The rest of the profile can travel between the host and VM.
profile_lock_excludes=(--exclude=SingletonLock --exclude=SingletonSocket --exclude=SingletonCookie)
sync_profile_from_host() {
  [[ -n "$host_app_data" ]] || return 0
  if [[ -n "$(find "$host_app_data/config" -mindepth 1 -maxdepth 1 -print -quit 2>/dev/null)" ]]; then
    rsync -a --delete "${profile_lock_excludes[@]}" -e "$profile_ssh" "$host_app_data/config/" "$remote:$remote_state/config/"
  fi
  if [[ -n "$(find "$host_app_data/local-share" -mindepth 1 -maxdepth 1 -print -quit 2>/dev/null)" ]]; then
    rsync -a --delete -e "$profile_ssh" "$host_app_data/local-share/" "$remote:$remote_state/local-share/"
  fi
}
sync_profile_to_host() {
  [[ -n "$host_app_data" ]] || return 0
  rsync -a --delete "${profile_lock_excludes[@]}" -e "$profile_ssh" "$remote:$remote_state/config/" "$host_app_data/config/"
  rsync -a --delete -e "$profile_ssh" "$remote:$remote_state/local-share/" "$host_app_data/local-share/"
}

bridge_ssh=""
forward_ssh=""
container_started=0
container_owned=0
# A retry may replace this container with a newer engine for the same session.
# Only the engine that created the current container may stop and remove it.
engine_token="$(cat /proc/sys/kernel/random/uuid 2>/dev/null || date +%s%N)"
cleanup() {
  for pid in "$bridge_ssh" "$forward_ssh"; do
    if [[ -n "$pid" ]]; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  if [[ -n "$profile_sync_pid" ]]; then
    kill "$profile_sync_pid" 2>/dev/null || true
    wait "$profile_sync_pid" 2>/dev/null || true
  fi
  if [[ -n "$watchdog_pid" ]]; then
    kill "$watchdog_pid" 2>/dev/null || true
    wait "$watchdog_pid" 2>/dev/null || true
  fi
  if [[ "$container_owned" != 1 ]]; then
    return 0
  fi
  owner="$("${ssh_base[@]}" "docker inspect -f '{{index .Config.Labels \"rumahl.engine\"}}' '$name' 2>/dev/null" || true)"
  if [[ "$owner" != "$engine_token" ]]; then
    # A newer launch took over this session; leave its container and runtime
    # directory untouched.
    return 0
  fi
  # Stop first so the app and browser can persist their session; only then
  # mirror the profile back and remove the container. The remote state is kept.
  timeout 30 "${ssh_base[@]}" "docker stop -t 5 '$name' >/dev/null 2>&1 || true" >/dev/null 2>&1 || true
  if [[ "$container_started" == 1 ]]; then
    sync_profile_to_host >/dev/null 2>&1 || true
  fi
  timeout 30 "${ssh_base[@]}" "docker rm -f '$name' >/dev/null 2>&1 || true; rm -rf '$remote_dir' '$remote_bridge_dir'" >/dev/null 2>&1 || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

"${ssh_base[@]}" "mkdir -p '$remote_dir' '$remote_bridge_dir' && chmod 700 '$remote_dir' '$remote_bridge_dir'"

# The dev image's baked file portal may lag behind the compositor sources in
# this tree. Mount the current portal over it so sub-app icons and file dialogs
# use the same code as the branch under test.
portal_mount=""
if [[ -f "$portal_source" ]]; then
  scp -q -i "$key" -o BatchMode=yes -o StrictHostKeyChecking=accept-new "$portal_source" "$remote:$remote_dir/file-portal.py"
  "${ssh_base[@]}" "chmod 644 '$remote_dir/file-portal.py'"
  portal_mount="$remote_dir/file-portal.py:/opt/rumahl-compositor/file-portal.py:ro"
fi

# Managed browser policy (also overrides older baked dev images): keep Chrome
# alive after its last window closes so background sync can run while the app
# has permission to stay in the background. Downloads still land in the OS home.
local_policy="$(mktemp /tmp/rumahl-engine-policy.XXXXXX)"
printf '%s\n' '{"DownloadDirectory":"/home/rumahl/Downloads","PromptForDownload":false,"BackgroundModeEnabled":true}' > "$local_policy"
scp -q -i "$key" -o BatchMode=yes -o StrictHostKeyChecking=accept-new "$local_policy" "$remote:$remote_dir/rumahl-policy.json"
rm -f "$local_policy"
"${ssh_base[@]}" "chmod 644 '$remote_dir/rumahl-policy.json'"

# The guest compositor connects as soon as sway starts, so the remote forward
# must be ready before the container. A cold SSH handshake can take longer than
# the engine startup; wait for the socket rather than racing sway's connect.
if [[ -n "$bridge_local" ]]; then
  "${ssh_base[@]}" -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=6 \
    -R "$remote_bridge:$bridge_local" >/dev/null 2>&1 &
  bridge_ssh=$!
  for _ in $(seq 1 300); do
    if "${ssh_base[@]}" "test -S '$remote_bridge'" >/dev/null 2>&1; then
      break
    fi
    if ! kill -0 "$bridge_ssh" 2>/dev/null; then
      echo "rumahl-vm-engine: SSH bridge forward exited before opening its socket" >&2
      exit 1
    fi
    sleep 0.1
  done
  if ! "${ssh_base[@]}" "test -S '$remote_bridge'" >/dev/null 2>&1; then
    echo "rumahl-vm-engine: remote bridge socket did not appear" >&2
    exit 1
  fi
fi

# The rumahl OS home is the app's real file system: standard subdirectories
# are bind-mounted into the container so a browser download lands in the OS
# home instead of the container layer. Production points this at the account's
# home; the VM stands in for it in development.
host_home="${RUMAHL_STREAM_HOST_HOME:-$remote_home/rumahl-vm/home}"
home_dirs=(Desktop Documents Downloads Music Pictures Videos)
# The app's Downloads path follows the per-installation folder choice; the
# other standard folders stay available under their own names.
downloads_dir="${RUMAHL_STREAM_DOWNLOADS_DIR:-Downloads}"
# Any home-relative folder is allowed, but never an absolute or traversing
# path. The folder is created if it does not exist yet.
downloads_dir="${downloads_dir#./}"
if [[ -z "$downloads_dir" || "$downloads_dir" == /* || "$downloads_dir" == *".."* ]]; then
  downloads_dir=Downloads
fi
"${ssh_base[@]}" "mkdir -p $(printf '%q' "$host_home/$downloads_dir") && chmod 700 $(printf '%q' "$host_home/$downloads_dir")"
"${ssh_base[@]}" "mkdir -p $(printf '%q ' "${home_dirs[@]/#/$host_home/}") && chmod 700 $(printf '%q ' "$host_home" "${home_dirs[@]/#/$host_home/}")"

# An upstream app's vendor rootfs lives beside the supervisor's state. The VM
# engine cannot see the workstation path, so mirror it once per session and run
# the installed wrapper from the read-only mount. The wrapper resolves its own
# rootfs relative to its path.
upstream_dir="${RUMAHL_STREAM_APP_DIR:-}"
upstream_mount=""
if [[ -n "$upstream_dir" && -d "$upstream_dir" ]]; then
  app_id="$(basename "$(dirname "$upstream_dir")")"
  remote_app="$remote_home/rumahl-vm/upstream/$app_id"
  # The rootfs is hundreds of megabytes. Re-copying it on every launch made a
  # window take a minute even though the installation had not changed. The
  # installer rewrites app-run.sh/upstream.json and replaces rootfs on update,
  # so their mtimes and sizes identify the installed revision.
  fingerprint="$(cd "$upstream_dir" && stat -c '%n %s %Y' app-run.sh upstream.json rootfs 2>/dev/null | sha256sum | cut -d' ' -f1)"
  remote_fingerprint="$("${ssh_base[@]}" "cat $(printf '%q' "$remote_app/.rumahl-fingerprint") 2>/dev/null || true")"
  if [[ -z "$fingerprint" || "$fingerprint" != "$remote_fingerprint" ]]; then
    "${ssh_base[@]}" "rm -rf $(printf '%q' "$remote_app") && mkdir -p $(printf '%q' "$remote_app")"
    rsync -a --delete -e "ssh -i $(printf '%q' "$key") -o BatchMode=yes -o StrictHostKeyChecking=accept-new" \
      "$upstream_dir/" "$remote:$remote_app/"
    "${ssh_base[@]}" "chmod -R a+rX $(printf '%q' "$remote_app") && printf '%s\n' $(printf '%q' "$fingerprint") > $(printf '%q' "$remote_app/.rumahl-fingerprint")"
  fi
  # Chrome/Edge create their sandbox helper as a root-owned setuid binary.
  # The writable dev copy lets the root init wrapper repair that ownership
  # before dropping to the unprivileged session user.
  upstream_mount="$remote_app:/opt/rumahl-app:rw"
  if [[ -z "${RUMAHL_VM_SESSION_COMMAND:-}" ]]; then
    session_command="/opt/rumahl-compositor/run.sh -- /opt/rumahl-app/app-run.sh"
  fi
fi

container_args=(
  session
  --runtime-dir "$remote_dir"
  --unix-socket "$remote_socket"
  --session "$session_command"
  "${passthrough[@]}"
)
# Run as the image's unprivileged user so the bind-mounted runtime stays
# writable by the SSH user that forwards the socket.
container_user="${RUMAHL_VM_CONTAINER_USER:-1000:1000}"
# Only one container may serve an installation. A previous launch whose SSH
# forward died leaves the container running but its stream socket unreachable;
# starting another one would duplicate Chrome and keep the old memory/CPU use.
if [[ -n "${remote_app:-}" ]]; then
  for container in $("${ssh_base[@]}" "docker ps -aq --filter name=rumahl-s-" 2>/dev/null || true); do
    mounts="$("${ssh_base[@]}" "docker inspect -f '{{range .Mounts}}{{.Source}} {{end}}' '$container'" 2>/dev/null || true)"
    case " $mounts " in
      *" $remote_app "*) "${ssh_base[@]}" "docker rm -f '$container' >/dev/null 2>&1 || true" ;;
    esac
  done
fi

"${ssh_base[@]}" "docker rm -f '$name' >/dev/null 2>&1 || true"
# WebRTC media needs a real interface address: on Docker's bridge the engine
# would advertise the container's unreachable 172.x address. Host networking
# lets it enumerate the VM's own interfaces (LAN, Tailscale) automatically, so
# no address is configured anywhere.
network="${RUMAHL_VM_NETWORK:-bridge}"
declare -a network_args=()
if [[ "$network" != "bridge" ]]; then
  network_args=(--network "$network")
fi

# WebRTC browsers hide their host candidates behind mDNS, which a headless
# engine cannot rely on. The image carries coTURN; run it beside the session
# and point the engine at the address a client reaches (Tailscale first, then
# the default route, then the first host address). No address is configured
# here by hand: the wrapper picks the interface inside the container.
turn_user="rumahl"
turn_port="3478"
turn_password="$(openssl rand -hex 16 2>/dev/null || date +%s%N)"
turn_entrypoint=""
if [[ "${RUMAHL_VM_TURN:-1}" != "0" && "$entrypoint" == "/usr/local/bin/selkies" ]]; then
  turn_entrypoint="$remote_dir/entrypoint.sh"
  local_entrypoint="$(mktemp /tmp/rumahl-engine-entrypoint.XXXXXX)"
  cat > "$local_entrypoint" <<'WRAP'
#!/bin/bash
set -euo pipefail
turn_ip=""
if command -v ip >/dev/null 2>&1; then
  turn_ip="$(ip -4 -o addr show dev tailscale0 2>/dev/null | awk '{print $4}' | cut -d/ -f1 | head -n1 || true)"
  if [[ -z "$turn_ip" ]]; then
    turn_ip="$(ip -4 route get 1.1.1.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p' | head -n1 || true)"
  fi
fi
if [[ -z "$turn_ip" ]]; then
  turn_ip="$(hostname -I 2>/dev/null | awk '{print $1}')"
fi
if [[ -z "$turn_ip" ]]; then
  turn_ip="127.0.0.1"
fi
turn_port="${RUMAHL_TURN_PORT:-3478}"
turn_user="${RUMAHL_TURN_USER:-rumahl}"
turn_password="${RUMAHL_TURN_PASS:-rumahl}"
if command -v turnserver >/dev/null 2>&1; then
  turnserver --lt-cred-mech --user "${turn_user}:${turn_password}" --realm rumahl \
    --listening-ip=0.0.0.0 --listening-port "${turn_port}" --external-ip "${turn_ip}" \
    --min-port 49152 --max-port 65535 --no-cli --userdb /tmp/rumahl-turnserver-turndb \
    --log-file stdout --allow-loopback-peers > /tmp/rumahl-turnserver.log 2>&1 &
fi
exec /usr/local/bin/selkies "$@" --turn-host "${turn_ip}" --turn-port "${turn_port}" \
  --turn-username "${turn_user}" --turn-password "${turn_password}" --turn-protocol udp
WRAP
  chmod 700 "$local_entrypoint"
  scp -q -i "$key" -o BatchMode=yes -o StrictHostKeyChecking=accept-new \
    "$local_entrypoint" "$remote:$turn_entrypoint"
  rm -f "$local_entrypoint"
  "${ssh_base[@]}" "chmod 700 '$turn_entrypoint'"
  entrypoint="$turn_entrypoint"
fi
# Root init step for vendor browsers: repair the setuid sandbox helper on the
# writable rootfs copy, then drop back to the image's unprivileged user before
# the engine and the app start. Without this, Chrome aborts with
# "SUID sandbox helper binary ... is not configured correctly".
if [[ -n "$upstream_mount" ]]; then
  sandbox_entrypoint="$remote_dir/sandbox-entrypoint.sh"
  local_sandbox="$(mktemp /tmp/rumahl-engine-sandbox.XXXXXX)"
  cat > "$local_sandbox" <<WRAP
#!/bin/sh
set -eu
for sandbox in \
  /opt/rumahl-app/rootfs/opt/google/chrome/chrome-sandbox \
  /opt/rumahl-app/rootfs/opt/microsoft/msedge/msedge-sandbox; do
  if [ -e "\$sandbox" ]; then
    chown root:root "\$sandbox"
    chmod 4755 "\$sandbox"
  fi
done
exec setpriv --reuid=1000 --regid=1000 --init-groups $(printf '%q' "$entrypoint") "\$@"
WRAP
  chmod 700 "$local_sandbox"
  scp -q -i "$key" -o BatchMode=yes -o StrictHostKeyChecking=accept-new \
    "$local_sandbox" "$remote:$sandbox_entrypoint"
  rm -f "$local_sandbox"
  "${ssh_base[@]}" "chmod 700 '$sandbox_entrypoint'"
  entrypoint="$sandbox_entrypoint"
  container_user="0:0"
  # The SUID sandbox helper needs namespace creation. Docker's default
  # capability set drops SYS_ADMIN, so grant it only to sandboxed vendor apps;
  # the init wrapper still drops to uid 1000 before the engine starts.
  docker_extra+=(--cap-add=SYS_ADMIN)
fi

create=(
  docker create --name "$name" "${docker_extra[@]}" "${network_args[@]}"
  --hostname rumahl
  --user "$container_user"
  --shm-size=2g
  --no-healthcheck
  -v "$remote_dir:$remote_dir"
  -e "HOME=/home/rumahl"
  -e "USER=rumahl"
  -e "LOGNAME=rumahl"
  -e "XDG_DOWNLOAD_DIR=/home/rumahl/Downloads"
  -e "SELKIES_MASTER_TOKEN=${SELKIES_MASTER_TOKEN:-}"
  -e "SELKIES_WAYLAND=true"
  -e "SELKIES_ENABLE_HTTPS=false"
  # The image enables TCP 8080 by default. The Shell already uses the private
  # Unix socket, so concurrent host-network sessions need no TCP listener.
  -e "SELKIES_PORT="
  -e "SELKIES_HTTPS_PORT="
  -e "CUSTOM_WS_PORT="
  -e "SELKIES_VIDEO_ON_START=${SELKIES_VIDEO_ON_START:-true}"
  -e "RUMAHL_BRIDGE_SOCKET=$remote_bridge"
  -e "RUMAHL_BRIDGE_TOKEN=${RUMAHL_BRIDGE_TOKEN:-}"
  -e "RUMAHL_STREAM_FILE_PORTAL=${RUMAHL_STREAM_FILE_PORTAL:-0}"
  -e "RUMAHL_STREAM_SUBAPP=${RUMAHL_STREAM_SUBAPP:-}"
  -e "RUMAHL_TURN_USER=$turn_user"
  -e "RUMAHL_TURN_PASS=$turn_password"
  -e "RUMAHL_TURN_PORT=$turn_port"
)
for dir in "${home_dirs[@]}"; do
  create+=(-v "$host_home/$dir:/home/rumahl/$dir")
done
if [[ "$downloads_dir" != "Downloads" ]]; then
  create+=(-v "$host_home/$downloads_dir:/home/rumahl/Downloads")
fi
if [[ -n "$state_config" ]]; then
  create+=(-v "$state_config" -v "$state_share")
fi
if [[ -n "$upstream_mount" ]]; then
  create+=(-v "$upstream_mount")
fi
if [[ -n "$bridge_local" ]]; then
  # The bridge socket lives beside the engine runtime dir (which Selkies
  # empties), so mount its directory explicitly.
  create+=(-v "$remote_bridge_dir:$remote_bridge_dir")
fi
if [[ -n "$portal_mount" ]]; then
  create+=(-v "$portal_mount")
fi
create+=(-v "$remote_dir/rumahl-policy.json:/etc/opt/chrome/policies/managed/rumahl.json:ro"
  -v "$remote_dir/rumahl-policy.json:/etc/chromium/policies/managed/rumahl.json:ro")
create+=(--label "rumahl.engine=$engine_token" --entrypoint "$entrypoint" "$image" "${container_args[@]}")

remote_command=""
for argument in "${create[@]}"; do
  remote_command+=" $(printf '%q' "$argument")"
done
"${ssh_base[@]}" "$remote_command" >/dev/null
container_owned=1

# Clear stale Chromium IPC links after retiring the old container and syncing
# the saved profile. A running session using the profile must keep its links.
if [[ -n "${remote_state:-}" ]]; then
  profile="$remote_state/config"
  running="$("${ssh_base[@]}" "docker ps -q --filter name=rumahl-s-")"
  for container in $running; do
    mounts="$("${ssh_base[@]}" "docker inspect -f '{{range .Mounts}}{{println .Source}}{{end}}' $(printf '%q' "$container")")"
    if grep -Fxq -- "$profile" <<< "$mounts"; then
      echo "rumahl-vm-engine: browser profile is already mounted by a running session" >&2
      exit 1
    fi
  done
  sync_profile_from_host >/dev/null 2>&1 || true
  "${ssh_base[@]}" "find $(printf '%q' "$profile") -mindepth 1 -maxdepth 3 -type l \( -name SingletonLock -o -name SingletonSocket -o -name SingletonCookie \) -delete"
fi

"${ssh_base[@]}" "docker start '$name'" >/dev/null
container_started=1

for _ in $(seq 1 600); do
  if "${ssh_base[@]}" "test -S '$remote_socket'" >/dev/null 2>&1; then
    break
  fi
  if [[ "$("${ssh_base[@]}" "docker inspect -f '{{.State.Running}}' '$name' 2>/dev/null")" != true ]]; then
    echo "rumahl-vm-engine: container exited before opening its socket" >&2
    "${ssh_base[@]}" "docker logs --tail 30 '$name'" >&2 || true
    exit 1
  fi
  sleep 0.2
done
if ! "${ssh_base[@]}" "test -S '$remote_socket'" >/dev/null 2>&1; then
  echo "rumahl-vm-engine: remote engine socket did not appear" >&2
  exit 1
fi

# The container engine owns the socket. The SSH user only needs to connect.
"${ssh_base[@]}" "docker exec '$name' chmod 777 '$remote_socket'" >/dev/null 2>&1 || true

if [[ -n "$host_app_data" ]]; then
  (
    timer=""
    trap 'if [[ -n "$timer" ]]; then kill "$timer" 2>/dev/null || true; fi' EXIT
    trap 'exit 143' TERM
    while true; do
      sleep 60 &
      timer=$!
      wait "$timer"
      timer=""
      sync_profile_to_host || true
    done
  ) >/dev/null 2>&1 &
  profile_sync_pid=$!
fi

"${ssh_base[@]}" -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=6 \
  -L "$socket:$remote_socket" &
forward_ssh=$!
# A newer launch replaces the container for the same session by name. Without a
# check the previous engine would keep a dead SSH forward and leak forever.
if [[ -n "$name" ]]; then
  (
    while sleep 15; do
      state="$("${ssh_base[@]}" "docker inspect -f '{{.State.Running}} {{index .Config.Labels \"rumahl.engine\"}}' '$name' 2>/dev/null" || true)"
      if [[ "$state" != "true $engine_token" ]]; then
        kill -TERM "$$" 2>/dev/null || true
        exit 0
      fi
    done
  ) &
  watchdog_pid=$!
fi

# `wait` is interrupted by a signal, so the cleanup trap runs on SIGTERM
# instead of being deferred behind a foreground ssh child.
wait "$forward_ssh"
