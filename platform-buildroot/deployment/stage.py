#!/usr/bin/env python3
"""Stage target-matching binaries and a built frontend into a NEW image overlay."""
import argparse
import ipaddress
import json
from pathlib import Path
import shutil
import urllib.parse

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--binary", type=Path, required=True)
parser.add_argument("--supervisor-binary", type=Path)
parser.add_argument("--host-config-binary", type=Path)
parser.add_argument("--trust-store", type=Path)
parser.add_argument("--update-trust-store", type=Path)
parser.add_argument("--update-binary", type=Path)
parser.add_argument("--os-version")
parser.add_argument("--os-channel")
parser.add_argument("--update-server")
parser.add_argument("--first-boot-env", type=Path)
parser.add_argument("--output", type=Path, required=True)
args = parser.parse_args()

PRIVATE_UPDATE_NETWORKS = (
    ipaddress.ip_network("10.0.0.0/8"),
    ipaddress.ip_network("172.16.0.0/12"),
    ipaddress.ip_network("192.168.0.0/16"),
    ipaddress.ip_network("127.0.0.0/8"),
    ipaddress.ip_network("169.254.0.0/16"),
    ipaddress.ip_network("fc00::/7"),
    ipaddress.ip_network("fe80::/10"),
    ipaddress.ip_network("::1/128"),
)


def validate_update_server(value: str) -> str:
    """Validate the build-time development update server URL.

    Only a literal private IP address is accepted: no hostnames, public
    addresses, credentials, query or fragment parts. The URL is baked into a
    read-only image file and can never be changed at runtime.
    """
    raw = value.strip()
    if not raw or len(raw) > 512:
        raise ValueError("update server URL is empty or too long")
    parsed = urllib.parse.urlsplit(raw)
    if parsed.scheme not in ("http", "https"):
        raise ValueError("update server URL must use http or https")
    if parsed.username is not None or parsed.password is not None:
        raise ValueError("update server URL must not contain credentials")
    if parsed.path not in ("", "/") or parsed.query or parsed.fragment:
        raise ValueError("update server URL must not contain a path, query or fragment")
    host = parsed.hostname
    if not host:
        raise ValueError("update server URL is missing a host")
    try:
        address = ipaddress.ip_address(host)
    except ValueError as error:
        raise ValueError("update server host must be a private IP address literal") from error
    if not any(address in network for network in PRIVATE_UPDATE_NETWORKS):
        raise ValueError("update server host must be a private IP address")
    try:
        port = parsed.port
    except ValueError as error:
        raise ValueError("update server URL has an invalid port") from error
    host_literal = f"[{address.compressed}]" if address.version == 6 else address.compressed
    suffix = f":{port}" if port is not None else ""
    return f"{parsed.scheme}://{host_literal}{suffix}"


if args.update_server is not None:
    try:
        args.update_server = validate_update_server(args.update_server)
    except ValueError as error:
        parser.error(str(error))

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
if args.trust_store is not None and not args.trust_store.is_file():
    parser.error("package trust store is missing")
if args.update_trust_store is not None and not args.update_trust_store.is_file():
    parser.error("update trust store is missing")
if args.update_binary is not None and not args.update_binary.is_file():
    parser.error("system update helper binary is missing")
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
if args.update_binary is not None:
    copy(args.update_binary, "usr/lib/rumahl/system-update")
    (root / "usr/lib/rumahl/system-update").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-hosts.sh", "usr/libexec/rumahl-hosts.sh")
(root / "usr/libexec/rumahl-hosts.sh").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-login-banner.sh", "usr/libexec/rumahl-login-banner.sh")
(root / "usr/libexec/rumahl-login-banner.sh").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-shutdown-hook.sh", "usr/libexec/rumahl-shutdown-hook.sh")
(root / "usr/libexec/rumahl-shutdown-hook.sh").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-shell-profile.sh", "etc/profile.d/rumahl-shell.sh")
(root / "etc/profile.d/rumahl-shell.sh").chmod(0o644)
copy(repo / "platform-buildroot/deployment/rumahl-setup-screen.py", "usr/libexec/rumahl-setup-screen.py")
(root / "usr/libexec/rumahl-setup-screen.py").chmod(0o755)
# The read-only root filesystem keeps the generated machine identity on the
# persistent data volume (rumahl-network-config). Mask systemd's transient
# commit unit, which would otherwise fail trying to write /etc/machine-id.
commit_mask = root / "etc/systemd/system/systemd-machine-id-commit.service"
commit_mask.parent.mkdir(parents=True, exist_ok=True)
if commit_mask.exists() or commit_mask.is_symlink():
    commit_mask.unlink()
commit_mask.symlink_to("/dev/null")
copy(repo / "platform-buildroot/deployment/rumahl-first-boot.sh", "usr/libexec/rumahl-first-boot")
(root / "usr/libexec/rumahl-first-boot").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-data-dirs.sh", "usr/libexec/rumahl-data-dirs")
(root / "usr/libexec/rumahl-data-dirs").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-linux-auth.py", "usr/libexec/rumahl-linux-auth.py")
(root / "usr/libexec/rumahl-linux-auth.py").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-terminal-host.py", "usr/libexec/rumahl-terminal-host.py")
(root / "usr/libexec/rumahl-terminal-host.py").chmod(0o755)
copy(repo / "platform-web/src/terminal_cli.py", "usr/libexec/rumahl/rumahl.py")
(root / "usr/libexec/rumahl/rumahl.py").chmod(0o755)
for command in ("rumahl", "rml", "rsh"):
    link = root / "usr/bin" / command
    link.parent.mkdir(parents=True, exist_ok=True)
    if link.exists() or link.is_symlink():
        link.unlink()
    link.symlink_to("/usr/libexec/rumahl/rumahl.py")
copy(repo / "platform-buildroot/deployment/rumahl-network-config.sh", "usr/libexec/rumahl-network-config")
(root / "usr/libexec/rumahl-network-config").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-grow-data.sh", "usr/libexec/rumahl-grow-data")
(root / "usr/libexec/rumahl-grow-data").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-zram.sh", "usr/libexec/rumahl-zram")
(root / "usr/libexec/rumahl-zram").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-update-wait.sh", "usr/libexec/rumahl-update-wait")
(root / "usr/libexec/rumahl-update-wait").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-recovery-password.sh", "usr/libexec/rumahl-recovery-password")
(root / "usr/libexec/rumahl-recovery-password").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-web-guard.py", "usr/libexec/rumahl-web-guard.py")
(root / "usr/libexec/rumahl-web-guard.py").chmod(0o755)
copy(repo / "platform-buildroot/deployment/rumahl-recovery-console.sh", "usr/libexec/rumahl-recovery-console")
(root / "usr/libexec/rumahl-recovery-console").chmod(0o755)
for upstream_file in ("upstream-rootfs.sh", "upstream-rootfs.py"):
    copy(repo / "scripts" / upstream_file, f"usr/local/libexec/rumahl/{upstream_file}")
    (root / f"usr/local/libexec/rumahl/{upstream_file}").chmod(0o755)
supervisor_units = []
if args.supervisor_binary is not None:
    copy(args.supervisor_binary, "usr/bin/rumahl-runtime-supervisor")
    (root / "usr/bin/rumahl-runtime-supervisor").chmod(0o755)
    copy(repo / "platform-buildroot/deployment/rumahl-app-network.sh", "usr/libexec/rumahl-app-network.sh")
    (root / "usr/libexec/rumahl-app-network.sh").chmod(0o755)
    supervisor_units = ["rumahl-runtime-supervisor", "rumahl-app-network"]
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
copy(repo / "platform-buildroot/systemd/rumahl-journal.conf", "usr/lib/systemd/journald.conf.d/60-rumahl.conf")
copy(repo / "platform-buildroot/systemd/rumahl-update-watchdog.service", "usr/lib/systemd/system/rumahl-update-watchdog.service")
for name in ["rumahl-platform", "rumahl-shell", "rumahl-recovery", "rumahl-recovery-console", "rumahl-hosts", "rumahl-first-boot", "rumahl-setup-screen", "rumahl-recovery-password", "rumahl-web-guard", "rumahl-data-dirs", "rumahl-linux-auth", "rumahl-network-config", "rumahl-grow-data", "rumahl-zram", "rumahl-update-boot", "rumahl-shutdown", *supervisor_units, *host_units]:
    copy(repo / f"platform-buildroot/systemd/{name}.service", f"usr/lib/systemd/system/{name}.service")
    target = "local-fs-pre.target" if name == "rumahl-grow-data" else "local-fs.target" if name in ("rumahl-data-dirs", "rumahl-linux-auth", "rumahl-network-config", "rumahl-update-boot") else "multi-user.target"
    wants = root / f"etc/systemd/system/{target}.wants"
    wants.mkdir(parents=True, exist_ok=True)
    (wants / f"{name}.service").symlink_to(f"/usr/lib/systemd/system/{name}.service")
# getty.target collects the configured tty gettys; it must itself be pulled
# into the default multi-user transaction or no Linux login prompt appears.
getty_target_wants = root / "etc/systemd/system/multi-user.target.wants"
getty_target_wants.mkdir(parents=True, exist_ok=True)
(getty_target_wants / "getty.target").symlink_to("/usr/lib/systemd/system/getty.target")
tty1_dropin = root / "etc/systemd/system/getty@tty1.service.d"
tty1_dropin.mkdir(parents=True, exist_ok=True)
(tty1_dropin / "20-rumahl-login-banner.conf").write_text(
    "[Service]\nExecStartPre=/usr/libexec/rumahl-login-banner.sh\n"
)
logind_dropin = root / "etc/systemd/logind.conf.d"
logind_dropin.mkdir(parents=True, exist_ok=True)
(logind_dropin / "10-rumahl.conf").write_text(
    "[Login]\n"
    "HandlePowerKey=poweroff\n"
    "HandlePowerKeyLongPress=poweroff\n"
    "HandleSuspendKey=ignore\n"
    "HandleHibernateKey=ignore\n"
    "HandleLidSwitch=ignore\n"
    "HandleLidSwitchExternalPower=ignore\n"
    "HandleLidSwitchDocked=ignore\n"
)
# Timer-driven helpers are installed as units but must never be enabled as
# boot services in multi-user.target: the disk growth check is background-only
# and the host refresh is driven exclusively by its timer.
for name in ["rumahl-grow-data-online", "rumahl-hosts-refresh"]:
    copy(repo / f"platform-buildroot/systemd/{name}.service", f"usr/lib/systemd/system/{name}.service")
copy(repo / "platform-buildroot/systemd/rumahl-grow-data-online.timer", "usr/lib/systemd/system/rumahl-grow-data-online.timer")
copy(repo / "platform-buildroot/systemd/rumahl-hosts-refresh.timer", "usr/lib/systemd/system/rumahl-hosts-refresh.timer")
timers = root / "etc/systemd/system/timers.target.wants"
timers.mkdir(parents=True, exist_ok=True)
(timers / "rumahl-grow-data-online.timer").symlink_to("/usr/lib/systemd/system/rumahl-grow-data-online.timer")
(timers / "rumahl-hosts-refresh.timer").symlink_to("/usr/lib/systemd/system/rumahl-hosts-refresh.timer")
copy(repo / "platform-buildroot/systemd/rumahl-update-watchdog.timer", "usr/lib/systemd/system/rumahl-update-watchdog.timer")
(timers / "rumahl-update-watchdog.timer").symlink_to("/usr/lib/systemd/system/rumahl-update-watchdog.timer")
docker_dropin = repo / "platform-buildroot/systemd/docker.service.d"
if docker_dropin.is_dir():
    shutil.copytree(docker_dropin, root / "usr/lib/systemd/system/docker.service.d",
                    dirs_exist_ok=True)
copy(repo / "platform-buildroot/deployment/platform.env.example", "etc/rumahl/platform.env")
if args.trust_store is not None:
    copy(args.trust_store, "etc/rumahl/package-trust-store.json")
    (root / "etc/rumahl/package-trust-store.json").chmod(0o644)
if args.update_trust_store is not None:
    copy(args.update_trust_store, "etc/rumahl/update-trust-store.json")
    (root / "etc/rumahl/update-trust-store.json").chmod(0o644)
if args.os_version:
    version_file = root / "etc/rumahl/os-version"
    version_file.parent.mkdir(parents=True, exist_ok=True)
    version_file.write_text(args.os_version.strip() + "\n")
    version_file.chmod(0o644)
if args.os_channel:
    channel_file = root / "etc/rumahl/os-channel"
    channel_file.parent.mkdir(parents=True, exist_ok=True)
    channel_file.write_text(args.os_channel.strip() + "\n")
    channel_file.chmod(0o644)
if args.update_server:
    server_file = root / "etc/rumahl/update-server"
    server_file.parent.mkdir(parents=True, exist_ok=True)
    server_file.write_text(args.update_server + "\n")
    server_file.chmod(0o444)
if args.first_boot_env is not None:
    copy(args.first_boot_env, "etc/rumahl/first-boot.env")
    (root / "etc/rumahl/first-boot.env").chmod(0o600)
copy(repo / "platform-buildroot/deployment/rumahl.sysusers", "usr/lib/sysusers.d/rumahl.conf")
copy(repo / "platform-buildroot/deployment/rumahl-tmpfiles.conf", "usr/lib/tmpfiles.d/rumahl.conf")
copy(repo / "platform-buildroot/nginx/rumahl.conf", "etc/nginx/rumahl.conf")
copy(repo / "platform-buildroot/nginx/rumahl-proxy.inc", "etc/nginx/rumahl-proxy.inc")
copy(repo / "platform-buildroot/nginx/rumahl-host-check.inc", "etc/nginx/rumahl-host-check.inc")
copy(repo / "platform-web/src/app_file_bridge.js", "usr/share/rumahl/app-file-bridge.js")
(root / "usr/share/rumahl/app-file-bridge.js").chmod(0o644)
copy(repo / "platform-web/src/boot.html", "usr/share/rumahl/boot.html")
(root / "usr/share/rumahl/boot.html").chmod(0o644)
copy(repo / "platform-web/src/error.html", "usr/share/rumahl/error.html")
(root / "usr/share/rumahl/error.html").chmod(0o644)
# Standalone Recovery Environment assets. The web availability guard serves
# these itself when the platform service fails, so Live RRE takes over without
# depending on the failed process.
for source, target in [
    ("platform-web/src/recovery.html", "usr/share/rumahl/recovery.html"),
    ("platform-web/src/recovery.js", "usr/share/rumahl/recovery.js"),
    ("platform-web/src/rre-i18n.json", "usr/share/rumahl/rre-i18n.json"),
    ("platform-web/assets/login-wallpaper.jpg", "usr/share/rumahl/wallpaper.jpg"),
    ("frontend/packages/shell/public/icon.svg", "usr/share/rumahl/icon.svg"),
    ("frontend/packages/shell/public/icon-512.png", "usr/share/rumahl/icon-512.png"),
]:
    copy(repo / source, target)
    (root / target).chmod(0o644)
xterm_root = frontend / "shell/node_modules/@xterm"
for source, target in [
    (xterm_root / "xterm/lib/xterm.js", "usr/share/rumahl/recovery/xterm.js"),
    (xterm_root / "xterm/css/xterm.css", "usr/share/rumahl/recovery/xterm.css"),
    (xterm_root / "addon-fit/lib/addon-fit.js", "usr/share/rumahl/recovery/xterm-fit.js"),
]:
    if not source.is_file():
        parser.error(f"missing Recovery terminal asset: {source}")
    copy(source, target)
    (root / target).chmod(0o644)
dropin = root / "etc/systemd/system/nginx.service.d"
dropin.mkdir(parents=True, exist_ok=True)
# Start nginx as soon as the certificate/host config is ready, before the
# platform gateway. While the gateway starts (or restarts) nginx serves the
# static boot screen instead of a browser connection error.
(dropin / "rumahl.conf").write_text("[Unit]\nWants=rumahl-platform.service rumahl-host-config.service rumahl-hosts.service\nAfter=rumahl-host-config.service rumahl-hosts.service\nRequiresMountsFor=/var/lib/rumahl-tls\n")
networkd_dropin = root / "etc/systemd/system/systemd-networkd.service.d"
networkd_dropin.mkdir(parents=True, exist_ok=True)
(networkd_dropin / "rumahl-network-config.conf").write_text("[Unit]\nWants=rumahl-network-config.service\nAfter=rumahl-network-config.service\n")

# Core OS services keep a minimum protected memory and a negative OOM score
# adjustment. App containers run under explicit cgroup limits and a positive
# OOM score adjustment, so host memory pressure hits apps first.
def write_memory_guard(unit, memory_min="16M", memory_low="32M"):
    target = root / f"etc/systemd/system/{unit}.d/10-rumahl-memory-guard.conf"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(
        "[Service]\n"
        "OOMScoreAdjust=-900\n"
        f"MemoryMin={memory_min}\n"
        f"MemoryLow={memory_low}\n"
    )

for unit, memory_min, memory_low in [
    ("nginx.service", "16M", "32M"),
    ("systemd-networkd.service", "16M", "32M"),
    ("systemd-resolved.service", "16M", "32M"),
    ("systemd-journald.service", "16M", "32M"),
]:
    write_memory_guard(unit, memory_min, memory_low)
# No Linux console login prompt before web setup has created an account. The
# first boot shows the setup URL banner instead; after setup the marker exists
# and getty runs normally.
for unit in ["getty@.service", "serial-getty@.service"]:
    getty_dropin = root / f"etc/systemd/system/{unit}.d"
    getty_dropin.mkdir(parents=True, exist_ok=True)
    (getty_dropin / "10-rumahl-provisioned.conf").write_text(
        "[Unit]\nConditionPathExists=/var/lib/rumahl/.provisioned\n"
    )
# In the boot Recovery Environment tty1 is owned by the dedicated root console
# instead of the regular login prompt.
(root / "etc/systemd/system/getty@.service.d/20-rumahl-recovery-boot.conf").write_text(
    "[Unit]\nConditionKernelCommandLine=!rumahl.recovery=1\n"
)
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

# The dedicated "rumahl RE" boot entry passes rumahl.recovery=1. Normal
# application writers and the update confirmation watchdog stay out of that
# mode; the platform gateway redirects browsers to the Recovery Environment.
for unit in [
    "rumahl-shell.service",
    "rumahl-runtime-supervisor.service",
    "rumahl-update-boot.service",
    "rumahl-update-watchdog.service",
    "rumahl-update-watchdog.timer",
    "rumahl-setup-screen.service",
    "docker.service",
    "docker.socket",
]:
    target = root / f"usr/lib/systemd/system/{unit}.d/10-rumahl-recovery-boot.conf"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("[Unit]\nConditionKernelCommandLine=!rumahl.recovery=1\n")

print("Staged", build["shellBuildId"], "into", root)
