#!/usr/bin/env bash
# Boot the x86_64 UEFI disk image in QEMU/OVMF for development acceptance.
set -euo pipefail
repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
output=""
tpm=0
host_port=""

usage() {
  cat >&2 <<'USAGE'
usage: boot-uefi.sh [--output DIR] [--tpm] [--host-port PORT]

  --output DIR     Buildroot output directory containing images/rumahl-disk.img
  --tpm            start swtpm and attach a TPM 2.0 device (requires swtpm)
  --host-port N    host port forwarded to guest HTTPS (default: 8443, or the
                   next free port when 8443 is already in use)

Environment:
  OVMF_CODE, OVMF_VARS  firmware paths (default: /usr/share/OVMF/OVMF_*_4M.fd)
  SWTPM                 swtpm executable (default: swtpm)
  RUMAHL_QEMU_HTTPS_PORT  default value for --host-port
USAGE
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --output) output="$2"; shift 2 ;;
    --tpm) tpm=1; shift ;;
    --host-port) host_port="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    -*) usage; exit 2 ;;
    *) output="$1"; shift ;;
  esac
done
output="${output:-${RUMAHL_BUILDROOT_OUTPUT:-$repo/buildroot/uefi-output}}"
disk="$output/images/rumahl-disk.img"
ovmf_code="${OVMF_CODE:-/usr/share/OVMF/OVMF_CODE_4M.fd}"
ovmf_vars="${OVMF_VARS:-/usr/share/OVMF/OVMF_VARS_4M.fd}"
test -f "$disk" || { echo "missing $disk; build the UEFI image first" >&2; exit 1; }
test -f "$ovmf_code" || { echo "missing OVMF code: $ovmf_code" >&2; exit 1; }
test -f "$ovmf_vars" || { echo "missing OVMF vars: $ovmf_vars" >&2; exit 1; }
vars="$output/OVMF_VARS.fd"
[ -f "$vars" ] || cp "$ovmf_vars" "$vars"

# 8443 is the documented development port, but it may already be taken by a
# previous VM or another local service. Only auto-select when the caller did
# not pin a port explicitly.
explicit_port=0
[ -n "$host_port" ] && explicit_port=1
host_port="${host_port:-${RUMAHL_QEMU_HTTPS_PORT:-8443}}"
port_in_use() {
  (exec 3<>"/dev/tcp/127.0.0.1/$1") >/dev/null 2>&1
}
if [ "$explicit_port" = 0 ] && port_in_use "$host_port"; then
  for candidate in $(seq $((host_port + 1)) $((host_port + 20))); do
    if ! port_in_use "$candidate"; then
      echo "==> port $host_port is in use; forwarding HTTPS on $candidate" >&2
      host_port="$candidate"
      break
    fi
  done
fi
echo "==> HTTPS: https://127.0.0.1:$host_port/" >&2

swtpm_pid=""
cleanup() {
  [ -n "$swtpm_pid" ] && kill "$swtpm_pid" 2>/dev/null || true
}
trap cleanup EXIT
tpm_args=()
if [ "$tpm" = "1" ]; then
  swtpm_bin="${SWTPM:-swtpm}"
  command -v "$swtpm_bin" >/dev/null 2>&1 \
    || { echo "--tpm requires swtpm (set SWTPM or install swtpm)" >&2; exit 1; }
  socket="$output/swtpm/swtpm.sock"
  mkdir -p "$output/swtpm"
  rm -f "$socket"
  "$swtpm_bin" socket --tpm2 --tpmstate "dir=$output/swtpm" \
    --ctrl "type=unixio,path=$socket" --log "file=$output/swtpm/swtpm.log" &
  swtpm_pid=$!
  for _ in $(seq 1 50); do
    [ -S "$socket" ] && break
    sleep 0.1
  done
  [ -S "$socket" ] || { echo "swtpm did not create $socket" >&2; exit 1; }
  tpm_args=(-chardev "socket,id=chrtpm,path=$socket" \
    -tpmdev emulator,id=tpm0,chardev=chrtpm -device tpm-tis,tpmdev=tpm0)
fi

# KVM is much faster, but the script must also work on hosts without
# /dev/kvm (nested VMs, CI, unprivileged runs). Fall back to TCG there.
if [ -r /dev/kvm ] && [ -w /dev/kvm ]; then
  accel_args=(-enable-kvm -cpu host)
else
  echo "==> KVM not available; using slow TCG emulation" >&2
  accel_args=(-accel tcg,thread=multi -cpu max)
fi

qemu-system-x86_64 -machine q35 -m 2048 -smp 2 "${accel_args[@]}" -nographic \
  -drive "if=pflash,format=raw,readonly=on,file=$ovmf_code" \
  -drive "if=pflash,format=raw,file=$vars" \
  -drive "file=$disk,format=raw,if=virtio" \
  -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:$host_port-:443" \
  -device virtio-net-pci,netdev=net0 \
  "${tpm_args[@]}"
