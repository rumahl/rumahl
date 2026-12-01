#!/usr/bin/env python3
"""Stage target-matching binaries and a built frontend into a NEW image overlay."""
import argparse
import json
from pathlib import Path
import shutil

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--binary", type=Path, required=True)
parser.add_argument("--supervisor-binary", type=Path)
parser.add_argument("--host-config-binary", type=Path)
parser.add_argument("--system-update-binary", type=Path)
parser.add_argument("--trust-store", type=Path)
parser.add_argument("--first-boot-env", type=Path)
parser.add_argument("--version", type=str)
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()
repo = Path(__file__).resolve().parents[2]
frontend = repo / "frontend/packages"
build = json.loads((frontend / "shell/dist/build-id.json").read_text())
renderer = (frontend / "ssr/dist/render.js").read_text()
if build["shellBuildId"] not in renderer:
    parser.error("renderer and client build do not match; rebuild both")
if not args.binary.is_file():
    parser.error("target platform binary is missing")
if args.supervisor_binary is not None and not args.supervisor_binary.is_file():
    parser.error("target runtime supervisor binary is missing")
if args.host_config_binary is not None and not args.host_config_binary.is_file():
    parser.error("target host config binary is missing")
if args.system_update_binary is not None and not args.system_update_binary.is_file():
    parser.error("target system update binary is missing")
if args.trust_store is not None and not args.trust_store.is_file():
    parser.error("package trust store is missing")
if args.first_boot_env is not None and not args.first_boot_env.is_file():
    parser.error("first-boot environment file is missing")
args.output.mkdir(parents=True, exist_ok=False)
root = args.output

def copy(source, target):
    target = root / target
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, target)

copy(args.binary, "usr/bin/rumahl-platform-service")
(root / "usr/bin/rumahl-platform-service").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-hosts.sh", "usr/libexec/rumahl-hosts.sh")
(root / "usr/libexec/rumahl-hosts.sh").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-network-address.sh", "usr/libexec/rumahl-network-address")
(root / "usr/libexec/rumahl-network-address").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-network-config.sh", "usr/libexec/rumahl-network-config")
(root / "usr/libexec/rumahl-network-config").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-first-boot.sh", "usr/libexec/rumahl-first-boot")
(root / "usr/libexec/rumahl-first-boot").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-install.sh", "usr/libexec/rumahl-install")
(root / "usr/libexec/rumahl-install").chmod(0o755)
# The installer writes the same GRUB menu the image build uses.
copy(repo / "platform-buildroot/image/board/x86_64/grub.cfg",
     "usr/share/rumahl/installer/grub.cfg.in")
copy(repo / "platform-buildroot/deployment/rumahl-setup-hint.sh", "usr/libexec/rumahl-setup-hint")
(root / "usr/libexec/rumahl-setup-hint").chmod(0o755)
supervisor_units = []
if args.supervisor_binary is not None:
    copy(args.supervisor_binary, "usr/bin/rumahl-runtime-supervisor")
    (root / "usr/bin/rumahl-runtime-supervisor").chmod(0o755)
    supervisor_units = ["rumahl-runtime-supervisor"]
if args.system_update_binary is not None:
    copy(args.system_update_binary, "usr/lib/rumahl/system-update")
    (root / "usr/lib/rumahl/system-update").chmod(0o755)
host_units = []
if args.host_config_binary is not None:
    copy(args.host_config_binary, "usr/bin/rumahl-host-config")
    (root / "usr/bin/rumahl-host-config").chmod(0o755)
    host_units = ["rumahl-host-config"]
for package in ["shell", "ssr"]:
    shutil.copytree(frontend / package / "dist", root / f"usr/share/rumahl/frontend/packages/{package}/dist", ignore=shutil.ignore_patterns("*.map"))
for module in ["server.js", "renderer-http.js"]:
    copy(frontend / "ssr" / module, f"usr/share/rumahl/frontend/packages/ssr/{module}")
(root / "usr/share/rumahl/frontend/packages/ssr/package.json").write_text('{"type":"module"}\n')
for name in ["rumahl-platform", "rumahl-shell", "rumahl-recovery", "rumahl-hosts", "rumahl-first-boot", "rumahl-setup-hint", "rumahl-app-network", "rumahl-network-config", *supervisor_units, *host_units]:
    copy(repo / f"platform-buildroot/systemd/{name}.service", f"usr/lib/systemd/system/{name}.service")
    wants = root / "etc/systemd/system/multi-user.target.wants"
    wants.mkdir(parents=True, exist_ok=True)
    (wants / f"{name}.service").symlink_to(f"/usr/lib/systemd/system/{name}.service")
docker_dropin = repo / "platform-buildroot/systemd/docker.service.d"
if docker_dropin.is_dir():
    shutil.copytree(docker_dropin, root / "usr/lib/systemd/system/docker.service.d",
                    dirs_exist_ok=True)
copy(repo / "platform-buildroot/deployment/platform.env.example", "etc/rumahl/platform.env")
if args.trust_store is not None:
    copy(args.trust_store, "etc/rumahl/package-trust-store.json")
    (root / "etc/rumahl/package-trust-store.json").chmod(0o644)
if args.first_boot_env is not None:
    copy(args.first_boot_env, "etc/rumahl/first-boot.env")
    (root / "etc/rumahl/first-boot.env").chmod(0o600)
if args.version:
    version = args.version.strip()
    if not version or "\n" in version or len(version) > 128:
        parser.error("--version must be a single line of at most 128 characters")
    with (root / "etc/rumahl/platform.env").open("a", encoding="utf-8") as stream:
        stream.write(f"RUMAHL_OS_VERSION={version}\n")
copy(repo / "platform-buildroot/deployment/rumahl.sysusers", "usr/lib/sysusers.d/rumahl.conf")
copy(repo / "platform-buildroot/deployment/rumahl-tmpfiles.conf", "usr/lib/tmpfiles.d/rumahl.conf")
copy(repo / "platform-buildroot/nginx/rumahl.conf", "etc/nginx/rumahl.conf")
copy(repo / "platform-buildroot/nginx/rumahl-proxy.inc", "etc/nginx/rumahl-proxy.inc")
dropin = root / "etc/systemd/system/nginx.service.d"
dropin.mkdir(parents=True, exist_ok=True)
(dropin / "rumahl.conf").write_text("[Unit]\nWants=rumahl-platform.service\nAfter=rumahl-platform.service\nRequiresMountsFor=/var/lib/rumahl-tls\n")
copy(repo / "LICENSE", "usr/share/licenses/rumahl/LICENSE")

copy(repo / "platform-buildroot/recovery/host.py", "usr/libexec/rumahl-recovery.py")
copy(repo / "platform-buildroot/deployment/recovery.json.example", "etc/rumahl/recovery.json")
# Interrupted restores must never start writers against mixed volume generations.
for unit in ["rumahl-platform", "rumahl-shell", "rumahl-runtime-supervisor", "docker"]:
    target = root / f"usr/lib/systemd/system/{unit}.service.d/20-recovery-guard.conf"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("[Unit]\nConditionPathExists=!/var/lib/rumahl-recovery/restore-pending.json\n")

for unit in ["rumahl-runtime-supervisor.service", "docker.service", "docker.socket"]:
    target = root / f"usr/lib/systemd/system/{unit}.d/30-safe-mode.conf"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("[Unit]\nConditionPathExists=!/var/lib/rumahl-recovery/safe-mode\nConditionPathExists=!/var/lib/rumahl-recovery/restore-pending.json\n")

print("Staged", build["shellBuildId"], "into", root)
