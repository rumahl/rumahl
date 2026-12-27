#!/usr/bin/env python3
"""Keep the rumahl OS web entry point available even when nginx is down.

The guard owns port 80/443 failover: it watches nginx's listener, restarts
nginx after crashes, and if nginx still cannot serve it takes the ports over
with a small built-in reverse proxy. That fallback forwards requests to the
platform gateway on its private Unix socket and serves static assets itself,
so login, setup, Recovery Environment and the core OS APIs stay reachable.
Every few seconds the guard briefly yields the ports and retries nginx; when
nginx is healthy again the fallback steps aside.
"""

import base64
import email.utils
import hashlib
import hmac
import http.client
import http.server
import json
import mimetypes
import os
from pathlib import Path
import re
import select
import signal
import socket
import ssl
import stat
import subprocess
import sys
import threading
import time
from urllib.parse import parse_qs, unquote, urlsplit

NGINX_UNIT = "nginx.service"
PLATFORM_UNIT = "rumahl-platform.service"
NGINX_PID_FILE = Path(os.environ.get("RUMAHL_WEB_GUARD_NGINX_PID", "/run/nginx.pid"))
NGINX_BINARY = os.environ.get("RUMAHL_WEB_GUARD_NGINX", "/usr/sbin/nginx")
PLATFORM_BINARY = os.environ.get(
    "RUMAHL_WEB_GUARD_PLATFORM_BINARY", "/usr/bin/rumahl-platform-service"
)
GATEWAY_SOCKET = Path(
    os.environ.get("RUMAHL_GATEWAY_SOCKET", "/run/rumahl-platform/gateway.sock")
)
TLS_CERT = Path(
    os.environ.get("RUMAHL_WEB_GUARD_TLS_CERT", "/var/lib/rumahl-tls/fullchain.pem")
)
TLS_KEY = Path(
    os.environ.get("RUMAHL_WEB_GUARD_TLS_KEY", "/var/lib/rumahl-tls/key.pem")
)
STATIC_ROOT = Path(
    os.environ.get(
        "RUMAHL_WEB_GUARD_STATIC_ROOT",
        "/usr/share/rumahl/frontend/packages/shell/dist",
    )
)
BOOT_PAGE = Path(
    os.environ.get("RUMAHL_WEB_GUARD_BOOT_PAGE", "/usr/share/rumahl/boot.html")
)
RECOVERY_PAGE = Path(
    os.environ.get("RUMAHL_WEB_GUARD_RECOVERY_PAGE", "/usr/share/rumahl/recovery.html")
)
RECOVERY_SCRIPT = Path(
    os.environ.get("RUMAHL_WEB_GUARD_RECOVERY_SCRIPT", "/usr/share/rumahl/recovery.js")
)
RECOVERY_I18N = Path(
    os.environ.get("RUMAHL_WEB_GUARD_RECOVERY_I18N", "/usr/share/rumahl/rre-i18n.json")
)
RECOVERY_WALLPAPER = Path(
    os.environ.get("RUMAHL_WEB_GUARD_RECOVERY_WALLPAPER", "/usr/share/rumahl/wallpaper.jpg")
)
RECOVERY_ICON_SVG = Path(
    os.environ.get("RUMAHL_WEB_GUARD_RECOVERY_ICON_SVG", "/usr/share/rumahl/icon.svg")
)
RECOVERY_ICON_PNG = Path(
    os.environ.get("RUMAHL_WEB_GUARD_RECOVERY_ICON_PNG", "/usr/share/rumahl/icon-512.png")
)
RECOVERY_ASSET_ROOT = Path(
    os.environ.get("RUMAHL_WEB_GUARD_RECOVERY_ASSET_ROOT", "/usr/share/rumahl/recovery")
)
RECOVERY_AUTH_FILE = Path(
    os.environ.get("RUMAHL_RECOVERY_AUTH_FILE", "/var/lib/rumahl/recovery-auth.json")
)
RECOVERY_SETTINGS_FILE = Path(
    os.environ.get(
        "RUMAHL_WEB_GUARD_RECOVERY_SETTINGS", "/var/lib/rumahl/recovery-settings.json"
    )
)
RECOVERY_BROKER_SOCKET = Path(
    os.environ.get("RUMAHL_WEB_GUARD_RECOVERY_SOCKET", "/run/rumahl-recovery/control.sock")
)
RECOVERY_CMDLINE = Path(
    os.environ.get("RUMAHL_WEB_GUARD_CMDLINE", "/proc/cmdline")
)
DEVICE_HOSTS_FILE = Path(
    os.environ.get("RUMAHL_DEVICE_HOSTS_FILE", "/run/rumahl/hosts")
)
LIFECYCLE_FILE = Path(
    os.environ.get("RUMAHL_WEB_GUARD_LIFECYCLE", "/run/nginx/rumahl-lifecycle.json")
)
STATUS_FILE = Path(
    os.environ.get("RUMAHL_WEB_GUARD_STATUS", "/run/rumahl-web-guard/status.json")
)
HTTP_PORT = int(os.environ.get("RUMAHL_WEB_GUARD_HTTP_PORT", "80"))
HTTPS_PORT = int(os.environ.get("RUMAHL_WEB_GUARD_HTTPS_PORT", "443"))
HTTP_PROBE_PORT = int(os.environ.get("RUMAHL_WEB_GUARD_PROBE_PORT", str(HTTP_PORT)))
NGINX_RETRY_SECONDS = float(os.environ.get("RUMAHL_WEB_GUARD_RETRY_SECONDS", "15"))
SYSTEMCTL = "/usr/bin/systemctl"
RECOVERY_SESSION_SECONDS = 12 * 60 * 60
RECOVERY_COOKIE = "__Host-rumahl_rre"
RECOVERY_COOKIE_HTTP = "rumahl_rre"

STOP = threading.Event()
LAST_ERROR = ""
EMERGENCY_ACTIVE = False
PLATFORM_STATE = "unknown"
AUTH_LOCK = threading.Lock()
AUTH_FAILURES = 0
AUTH_LOCKED_UNTIL = 0.0
CONNECTION_HEADERS = {
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "upgrade",
}
STRIPPED_REQUEST_HEADERS = {
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "x-user-id",
    "x-session-id",
    "x-forwarded-user",
    "x-forwarded-proto",
    "x-real-ip",
    "expect",
}
STRIPPED_RESPONSE_HEADERS = {
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
}


def log(message):
    print(f"rumahl web guard: {message}", flush=True)


def client_ip(address):
    host = str(address[0])
    if host.startswith("::ffff:") and "." in host:
        return host[7:]
    return host


def write_status(
    mode,
    nginx_healthy,
    reason="",
    ports=None,
    platform_healthy=None,
    platform_state=None,
    emergency=None,
):
    if platform_state is None:
        platform_state = PLATFORM_STATE
    if emergency is None:
        emergency = mode == "emergency"
    document = {
        "version": 1,
        "mode": mode,
        "nginxHealthy": bool(nginx_healthy),
        "platformHealthy": platform_healthy,
        "platformState": platform_state,
        "emergency": bool(emergency),
        "fallbackActive": mode in ("fallback", "emergency", "degraded"),
        "fallbackPorts": list(ports or []),
        "reason": reason[:500],
        "updatedAt": int(time.time()),
    }
    try:
        STATUS_FILE.parent.mkdir(parents=True, exist_ok=True)
        temporary = STATUS_FILE.with_name(f".{STATUS_FILE.name}.{os.getpid()}.tmp")
        temporary.write_text(json.dumps(document) + "\n", encoding="utf-8")
        temporary.chmod(0o644)
        os.replace(temporary, STATUS_FILE)
    except OSError:
        pass


def command(arguments, timeout=15):
    try:
        return subprocess.run(
            arguments,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=timeout,
        )
    except (OSError, subprocess.SubprocessError) as error:
        return subprocess.CompletedProcess(arguments, 1, "", str(error))


def systemctl(*arguments, timeout=20):
    return command([SYSTEMCTL, *arguments], timeout=timeout)


def nginx_pid():
    try:
        value = int(NGINX_PID_FILE.read_text(encoding="utf-8").strip())
    except (OSError, ValueError):
        return None
    if value <= 1:
        return None
    try:
        comm = Path(f"/proc/{value}/comm").read_text(encoding="utf-8").strip()
    except OSError:
        return None
    return value if comm == "nginx" else None


def probe_nginx():
    try:
        with socket.create_connection(("127.0.0.1", HTTP_PROBE_PORT), timeout=1.0) as stream:
            stream.settimeout(1.0)
            stream.sendall(
                b"GET /boot.html HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            )
            data = stream.recv(64)
            return data.startswith(b"HTTP/")
    except OSError:
        return False


def nginx_healthy():
    return nginx_pid() is not None and probe_nginx()


def nginx_test_error():
    result = command([NGINX_BINARY, "-t", "-q"], timeout=5)
    text = (result.stderr or result.stdout or "").strip()
    if result.returncode == 0:
        return ""
    return " ".join(text.split())[:300]


def stop_nginx():
    result = systemctl("stop", NGINX_UNIT, timeout=20)
    if result.returncode != 0:
        log(f"nginx stop returned {result.returncode}")
    deadline = time.monotonic() + 5.0
    while nginx_pid() is not None and time.monotonic() < deadline and not STOP.is_set():
        time.sleep(0.1)
    pid = nginx_pid()
    if pid is not None:
        try:
            os.kill(pid, signal.SIGTERM)
        except OSError:
            pass
        deadline = time.monotonic() + 2.0
        while nginx_pid() is not None and time.monotonic() < deadline:
            time.sleep(0.1)
        pid = nginx_pid()
        if pid is not None:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass


def attempt_nginx_recovery():
    global LAST_ERROR
    log("nginx is unavailable; attempting restart")
    result = systemctl("restart", NGINX_UNIT, timeout=25)
    if result.returncode != 0:
        detail = " ".join((result.stderr or result.stdout or "").split())[:300]
        LAST_ERROR = detail or f"systemctl restart returned {result.returncode}"
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline and not STOP.is_set():
        if nginx_healthy():
            LAST_ERROR = ""
            log("nginx recovered")
            return True
        if result.returncode != 0:
            break
        STOP.wait(0.25)
    test_detail = nginx_test_error()
    if test_detail:
        LAST_ERROR = test_detail
    if not LAST_ERROR:
        LAST_ERROR = "nginx did not answer after restart"
    log(f"nginx recovery failed: {LAST_ERROR}")
    return False


def recovery_boot_mode():
    try:
        text = RECOVERY_CMDLINE.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False
    return "rumahl.recovery=1" in text.split()


def _b64url_encode(data):
    return base64.urlsafe_b64encode(data).decode("ascii").rstrip("=")


def _b64url_decode(value):
    return base64.urlsafe_b64decode(value + "=" * (-len(value) % 4))


def load_recovery_auth_document():
    try:
        metadata = RECOVERY_AUTH_FILE.lstat()
        if not stat.S_ISREG(metadata.st_mode) or metadata.st_size > 8192:
            return None
        document = json.loads(RECOVERY_AUTH_FILE.read_text(encoding="utf-8"))
        if not isinstance(document, dict) or document.get("version") != 1:
            return None
        if not isinstance(document.get("passwordHash"), str):
            return None
        secret = _b64url_decode(document.get("sessionSecret", ""))
        if len(secret) != 32:
            return None
        document["_secret"] = secret
        return document
    except Exception:
        return None


def recovery_auth_configured():
    return load_recovery_auth_document() is not None


def verify_password_through_platform(password):
    if not recovery_auth_configured():
        return "not-configured"
    environment = dict(os.environ)
    environment["RUMAHL_RECOVERY_AUTH_FILE"] = str(RECOVERY_AUTH_FILE)
    try:
        result = subprocess.run(
            [PLATFORM_BINARY, "verify-recovery-password"],
            input=password,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            timeout=25,
            env=environment,
        )
        lines = [line for line in (result.stdout or "").splitlines() if line.strip()]
        if not lines:
            return "unavailable"
        payload = json.loads(lines[-1])
        if payload.get("ok") is True:
            return "ok"
        if payload.get("error") == "invalid-recovery-password":
            return "invalid"
        if payload.get("error") == "recovery-password-not-configured":
            return "not-configured"
        return "unavailable"
    except Exception:
        return "unavailable"


def issue_recovery_session_token():
    document = load_recovery_auth_document()
    if document is None:
        return None
    secret = document["_secret"]
    expires_at = int(time.time()) + RECOVERY_SESSION_SECONDS
    payload = f"v1.{expires_at}.{_b64url_encode(os.urandom(16))}"
    signature = hmac.new(secret, payload.encode("utf-8"), hashlib.sha256).digest()
    return f"{payload}.{_b64url_encode(signature)}"


def verify_recovery_session_token(token):
    if not isinstance(token, str) or not 0 < len(token) <= 256:
        return False
    document = load_recovery_auth_document()
    if document is None:
        return False
    parts = token.split(".")
    if len(parts) != 4 or parts[0] != "v1":
        return False
    try:
        expires_at = int(parts[1])
    except ValueError:
        return False
    now = int(time.time())
    if expires_at <= now or expires_at > now + RECOVERY_SESSION_SECONDS + 60:
        return False
    if not parts[2] or len(parts[2]) > 64:
        return False
    try:
        provided = _b64url_decode(parts[3])
    except Exception:
        return False
    payload = ".".join(parts[:3]).encode("utf-8")
    expected = hmac.new(document["_secret"], payload, hashlib.sha256).digest()
    return hmac.compare_digest(expected, provided)


def auth_lockout_remaining():
    with AUTH_LOCK:
        remaining = max(0.0, AUTH_LOCKED_UNTIL - time.time())
        return int(remaining + 0.999) if remaining > 0 else 0


def record_auth_success():
    global AUTH_FAILURES, AUTH_LOCKED_UNTIL
    with AUTH_LOCK:
        AUTH_FAILURES = 0
        AUTH_LOCKED_UNTIL = 0.0


def record_auth_failure():
    global AUTH_FAILURES, AUTH_LOCKED_UNTIL
    with AUTH_LOCK:
        AUTH_FAILURES += 1
        if AUTH_FAILURES >= 5:
            AUTH_FAILURES = 0
            AUTH_LOCKED_UNTIL = time.time() + 30
            return 30
        return 0


def unit_active_state(unit):
    result = systemctl(
        "show", f"--property=ActiveState", "--value", unit, timeout=5
    )
    if result.returncode != 0:
        return "unknown"
    value = (result.stdout or "").strip()
    return value or "unknown"


def service_state(name):
    units = {
        "platform": ["rumahl-platform.service"],
        "renderer": ["rumahl-shell.service"],
        "apps": ["rumahl-runtime-supervisor.service"],
        "docker": ["docker.socket", "docker.service"],
        "network": ["systemd-networkd.service", "iwd.service"],
    }.get(name, [])
    states = []
    for unit in units:
        active = unit_active_state(unit)
        if active in ("active", "reloading"):
            states.append("running")
        elif active in ("failed", "deactivating"):
            states.append("failed")
        elif active in ("inactive", "dead"):
            states.append("stopped")
        else:
            states.append("unknown")
    if "failed" in states:
        return "failed"
    if "running" in states:
        return "running"
    if "stopped" in states:
        return "stopped"
    return "unknown" if "unknown" in states else "stopped"


def gateway_probe_host():
    try:
        for line in DEVICE_HOSTS_FILE.read_text(encoding="utf-8").splitlines():
            host = line.strip()
            if host:
                return host
    except OSError:
        pass
    try:
        for line in Path("/etc/rumahl/platform.env").read_text(encoding="utf-8").splitlines():
            if line.startswith("RUMAHL_PUBLIC_ORIGIN="):
                value = line.split("=", 1)[1].strip().strip('"').strip("'")
                authority = value.split("://", 1)[-1].split("/", 1)[0]
                if authority:
                    return authority
    except OSError:
        pass
    return "localhost"


def probe_gateway_healthy():
    try:
        connection = UnixHTTPConnection(GATEWAY_SOCKET, timeout=2)
        try:
            connection.request(
                "GET",
                "/api/v1/ready",
                headers={
                    "Host": gateway_probe_host(),
                    "Connection": "close",
                },
            )
            response = connection.getresponse()
            response.read(256)
            # Any live gateway response below 500 proves the platform service
            # is running. A 421 from an unknown probe Host must never tear the
            # running OS or first-run setup down into emergency recovery.
            return 100 <= response.status < 500
        finally:
            connection.close()
    except Exception:
        return False


def read_text_file(path):
    try:
        return Path(path).read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""


def storage_level(percent):
    if percent >= 95:
        return "error"
    if percent >= 90:
        return "warning"
    return "information"


def read_storage_data():
    mount = None
    try:
        for line in read_text_file("/proc/mounts").splitlines():
            fields = line.split()
            if len(fields) >= 3 and fields[1] == "/var":
                mount = "/var"
                break
    except Exception:
        pass
    path = "/var" if os.path.isdir("/var") else "/"
    try:
        info = os.statvfs(path)
        total = info.f_blocks * info.f_frsize
        used = (info.f_blocks - info.f_bfree) * info.f_frsize
        available = info.f_bavail * info.f_frsize
        percent = (used / total * 100.0) if total > 0 else 0.0
        return {
            "recoveryVersion": 1,
            "mount": mount or path,
            "total": total,
            "used": used,
            "available": available,
            "percent": round(percent, 1),
            "level": storage_level(percent),
        }
    except Exception:
        return {
            "recoveryVersion": 1,
            "mount": mount or path,
            "total": None,
            "used": None,
            "available": None,
            "percent": None,
            "level": "information",
        }


def read_sensors_data():
    cores = os.cpu_count() or 1
    metrics = []
    level = "information"
    meminfo = read_text_file("/proc/meminfo")
    total_kb = available_kb = None
    for line in meminfo.splitlines():
        fields = line.split()
        if len(fields) >= 2 and fields[0] == "MemTotal:":
            total_kb = float(fields[1])
        elif len(fields) >= 2 and fields[0] == "MemAvailable:":
            available_kb = float(fields[1])
    if total_kb and available_kb is not None and total_kb > 0:
        used = (total_kb - available_kb) / total_kb * 100.0
        metric_level = "error" if used >= 90 else "warning" if used >= 75 else "information"
        metrics.append({
            "id": "memory", "label": "Memory", "value": round(used, 1),
            "unit": "%", "level": metric_level,
        })
        if metric_level == "error" or (metric_level == "warning" and level != "error"):
            level = metric_level if metric_level == "error" else ("warning" if level == "information" else level)
    try:
        load = float(read_text_file("/proc/loadavg").split()[0])
        percent = min(100.0, load / cores * 100.0)
        metric_level = "error" if percent >= 95 else "warning" if percent >= 80 else "information"
        metrics.append({
            "id": "cpu", "label": "CPU load", "value": round(percent, 1),
            "unit": "%", "level": metric_level,
        })
        if metric_level == "error":
            level = "error"
        elif metric_level == "warning" and level == "information":
            level = "warning"
    except Exception:
        pass
    for zone in range(8):
        raw = read_text_file(f"/sys/class/thermal/thermal_zone{zone}/temp").strip()
        if raw:
            try:
                value = float(raw) / 1000.0
                metric_level = "error" if value >= 85 else "warning" if value >= 70 else "information"
                metrics.append({
                    "id": "temperature", "label": "Temperature",
                    "value": round(value, 1), "unit": "°C", "level": metric_level,
                })
                if metric_level == "error":
                    level = "error"
                elif metric_level == "warning" and level == "information":
                    level = "warning"
                break
            except ValueError:
                pass
    uptime = None
    try:
        uptime = float(read_text_file("/proc/uptime").split()[0])
    except Exception:
        pass
    return {
        "sensorsVersion": 1,
        "host": read_text_file("/proc/sys/kernel/hostname").strip() or None,
        "uptime": uptime,
        "cores": cores,
        "level": level,
        "at": int(time.time()),
        "metrics": metrics,
        "coreUsage": [],
        "network": None,
        "disk": None,
    }


def read_network_data():
    interfaces = []
    result = command(["ip", "-j", "addr", "show"], timeout=5)
    if result.returncode == 0:
        try:
            items = json.loads(result.stdout or "[]")
            for item in items:
                name = item.get("ifname", "")
                if not name or name == "lo":
                    continue
                addresses = []
                for entry in item.get("addr_info", []) or []:
                    local = entry.get("local")
                    if not local:
                        continue
                    prefix = entry.get("prefixlen")
                    addresses.append(f"{local}/{prefix}" if prefix is not None else str(local))
                interfaces.append({
                    "name": name,
                    "state": item.get("operstate", "unknown"),
                    "mac": item.get("address") if item.get("address") not in (None, "", "00:00:00:00:00:00") else None,
                    "addresses": addresses,
                })
        except Exception:
            pass
    if not interfaces:
        root = Path("/sys/class/net")
        if root.is_dir():
            for entry in sorted(root.iterdir()):
                name = entry.name
                if name == "lo":
                    continue
                mac = read_text_file(entry / "address").strip()
                interfaces.append({
                    "name": name,
                    "state": read_text_file(entry / "operstate").strip() or "unknown",
                    "mac": mac if mac != "00:00:00:00:00:00" else None,
                    "addresses": [],
                })
    gateway = None
    for line in read_text_file("/proc/net/route").splitlines()[1:]:
        fields = line.split()
        if len(fields) >= 3 and fields[1] == "00000000" and fields[2] != "00000000":
            hex_value = fields[2]
            if len(hex_value) == 8:
                try:
                    octets = [int(hex_value[i:i + 2], 16) for i in (6, 4, 2, 0)]
                    gateway = ".".join(str(value) for value in octets)
                    break
                except ValueError:
                    pass
    dns = []
    for line in read_text_file("/etc/resolv.conf").splitlines():
        line = line.strip()
        if line.startswith("nameserver"):
            address = line.split("nameserver", 1)[1].strip().split("#")[0].split()[0]
            if address and address not in dns:
                dns.append(address)
    up = any(interface["state"] == "up" for interface in interfaces)
    level = "information" if up else "error" if interfaces else "warning"
    return {
        "recoveryVersion": 1,
        "hostname": read_text_file("/proc/sys/kernel/hostname").strip() or None,
        "interfaces": interfaces,
        "gateway": gateway,
        "dns": dns,
        "level": level,
    }


def tcp_reachable(host, port, timeout=2.0):
    try:
        with socket.create_connection((host, port), timeout=timeout):
            return True
    except OSError:
        return False


def network_test_data():
    network = read_network_data()
    checks = []
    gateway = network.get("gateway")
    if gateway:
        checks.append({
            "id": "gateway", "target": gateway,
            "ok": any(tcp_reachable(gateway, port) for port in (443, 80, 53)),
        })
    else:
        checks.append({"id": "gateway", "target": None, "ok": False})
    dns = network.get("dns") or []
    if dns:
        server = dns[0]
        checks.append({"id": "dns-server", "target": server, "ok": tcp_reachable(server, 53)})
    else:
        checks.append({"id": "dns-server", "target": None, "ok": False})
    try:
        socket.getaddrinfo("one.one.one.one", 443)
        lookup_ok = True
    except OSError:
        lookup_ok = False
    checks.append({"id": "resolver", "target": "one.one.one.one", "ok": lookup_ok})
    checks.append({
        "id": "internet", "target": "1.1.1.1:53",
        "ok": tcp_reachable("1.1.1.1", 53) or tcp_reachable("8.8.8.8", 53),
    })
    return {
        "recoveryVersion": 1,
        "ok": all(check["ok"] for check in checks),
        "at": int(time.time()),
        "checks": checks,
    }


def read_boot_data():
    failed = []
    result = command(
        ["systemctl", "--failed", "--no-legend", "--plain", "--no-pager"], timeout=10
    )
    if result.returncode == 0:
        for line in (result.stdout or "").splitlines():
            fields = line.split()
            if len(fields) >= 3:
                failed.append({"unit": fields[0], "load": fields[1], "active": fields[2]})
    errors = []
    result = command(
        ["journalctl", "--no-pager", "-b", "-p", "err", "-n", "100", "-o", "cat"],
        timeout=15,
    )
    if result.returncode == 0:
        errors = [line for line in (result.stdout or "").splitlines() if line.strip()]
    uptime = None
    try:
        uptime = float(read_text_file("/proc/uptime").split()[0])
    except Exception:
        pass
    return {
        "recoveryVersion": 1,
        "at": int(time.time()),
        "uptime": uptime,
        "kernel": read_text_file("/proc/sys/kernel/osrelease").strip() or None,
        "failedUnits": failed,
        "errors": errors,
    }


def read_logs_data(source, level, limit, offset):
    args = ["journalctl", "--no-pager", "--no-hostname", "-o", "short-iso"]
    if source != "system":
        args.extend(["-u", "rumahl-platform.service"])
    if level:
        args.extend(["-p", level])
    args.extend(["-n", str(max(1, min(1000, limit + offset)))])
    result = command(args, timeout=15)
    if result.returncode != 0:
        return {"recoveryVersion": 1, "available": False, "source": source, "entries": []}
    lines = [line for line in (result.stdout or "").splitlines() if line.strip()]
    lines.reverse()
    entries = []
    for line in lines[offset:offset + limit]:
        if " " in line:
            at, message = line.split(" ", 1)
        else:
            at, message = "", line.strip()
        entries.append({"at": at, "message": message.strip()})
    return {"recoveryVersion": 1, "available": True, "source": source, "entries": entries}


def read_system_data():
    release = {}
    for line in read_text_file("/etc/os-release").splitlines():
        if "=" in line:
            key, value = line.split("=", 1)
            if key in ("NAME", "VERSION", "VERSION_ID", "PRETTY_NAME", "BUILD_ID"):
                release[key] = value.strip().strip('"')
    build = read_text_file("/etc/rumahl/build").strip() or read_text_file("/usr/lib/rumahl/build").strip() or None
    return {
        "recoveryVersion": 1,
        "at": int(time.time()),
        "osRelease": release,
        "build": build,
        "kernel": read_text_file("/proc/sys/kernel/osrelease").strip() or None,
        "machineId": read_text_file("/etc/machine-id").strip() or None,
        "hostname": read_text_file("/proc/sys/kernel/hostname").strip() or None,
    }


def _flatten_disks(node, parent, output):
    def string(key):
        value = node.get(key)
        return value if isinstance(value, str) else None

    percent = None
    raw = string("fsuse%")
    if raw:
        try:
            percent = float(raw.strip().rstrip("%"))
        except ValueError:
            percent = None
    name = string("name") or ""
    output.append({
        "name": name,
        "parent": parent,
        "kind": string("type") or "",
        "size": node.get("size") if isinstance(node.get("size"), int) else 0,
        "mount": string("mountpoint") or None,
        "fstype": string("fstype") or None,
        "model": (string("model") or "").strip() or None,
        "percent": percent,
        "level": storage_level(percent or 0.0),
    })
    for child in node.get("children", []) or []:
        _flatten_disks(child, name, output)


def read_disks_data():
    devices = []
    result = command(
        ["lsblk", "-J", "-b", "-o", "NAME,TYPE,SIZE,MOUNTPOINT,FSTYPE,MODEL,FSUSE%"],
        timeout=5,
    )
    if result.returncode == 0:
        try:
            payload = json.loads(result.stdout or "{}")
            for item in payload.get("blockdevices", []) or []:
                _flatten_disks(item, None, devices)
        except Exception:
            pass
    if not devices:
        root = Path("/sys/class/block")
        if root.is_dir():
            for entry in sorted(root.iterdir()):
                name = entry.name
                if name.startswith(("loop", "ram", "zram", "fd")):
                    continue
                size = 0
                try:
                    size = int(read_text_file(entry / "size").strip() or "0") * 512
                except ValueError:
                    pass
                devices.append({
                    "name": name,
                    "parent": None,
                    "kind": "disk",
                    "size": size,
                    "mount": None,
                    "fstype": None,
                    "model": None,
                    "percent": None,
                    "level": "information",
                })
    return {"devices": devices}


def load_recovery_settings():
    defaults = {"autoRepair": True, "safeMode": False, "disabledApps": []}
    try:
        metadata = RECOVERY_SETTINGS_FILE.lstat()
        if not stat.S_ISREG(metadata.st_mode) or metadata.st_size > 256 * 1024:
            raise ValueError
        value = json.loads(RECOVERY_SETTINGS_FILE.read_text(encoding="utf-8"))
        if not isinstance(value, dict):
            raise ValueError
        if set(value) - {"safeMode", "autoRepair", "disabledApps"}:
            raise ValueError
        if type(value.get("safeMode", False)) is not bool or type(value.get("autoRepair", True)) is not bool:
            raise ValueError
        disabled = value.get("disabledApps", [])
        if not isinstance(disabled, list) or not all(isinstance(item, str) for item in disabled):
            raise ValueError
        return {
            "autoRepair": value.get("autoRepair", True),
            "safeMode": value.get("safeMode", False),
            "disabledApps": disabled,
        }
    except FileNotFoundError:
        return defaults
    except Exception:
        return {"autoRepair": False, "safeMode": True, "disabledApps": []}


def save_recovery_settings(settings):
    data = json.dumps(settings, separators=(",", ":")).encode("utf-8")
    parent = RECOVERY_SETTINGS_FILE.parent
    parent.mkdir(parents=True, exist_ok=True)
    owner = None
    try:
        info = parent.stat()
        owner = (info.st_uid, info.st_gid)
    except OSError:
        pass
    temporary = parent / f".{RECOVERY_SETTINGS_FILE.name}.{os.getpid()}.tmp"
    try:
        with temporary.open("wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        os.chmod(temporary, 0o600)
        if owner is not None and os.geteuid() == 0:
            try:
                os.chown(temporary, owner[0], owner[1])
            except OSError:
                pass
        os.replace(temporary, RECOVERY_SETTINGS_FILE)
    except BaseException:
        try:
            temporary.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def recovery_broker_request(request):
    try:
        stream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        stream.settimeout(12)
        stream.connect(str(RECOVERY_BROKER_SOCKET))
        try:
            stream.sendall(json.dumps(request).encode("utf-8") + b"\n")
            frame = b""
            while b"\n" not in frame:
                chunk = stream.recv(65536)
                if not chunk:
                    break
                frame += chunk
                if len(frame) > 131072:
                    return None
            if not frame.strip():
                return None
            return json.loads(frame.decode("utf-8"))
        finally:
            stream.close()
    except Exception:
        return None


def root_cause_line():
    result = command(
        ["journalctl", "-u", "rumahl-platform.service", "-b", "-p", "err", "-n", "1", "-o", "cat"],
        timeout=8,
    )
    lines = [line.strip() for line in (result.stdout or "").splitlines() if line.strip()]
    return lines[-1][:240] if lines else ""


class UnixHTTPConnection(http.client.HTTPConnection):
    def __init__(self, socket_path, timeout=60):
        super().__init__("localhost", timeout=timeout)
        self.socket_path = str(socket_path)

    def connect(self):
        stream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        stream.settimeout(self.timeout)
        stream.connect(self.socket_path)
        self.sock = stream


class GuardHTTPServer(http.server.ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True
    request_queue_size = 128

    def server_bind(self):
        if self.address_family == socket.AF_INET6:
            try:
                self.socket.setsockopt(socket.IPPROTO_IPV6, socket.IPV6_V6ONLY, 0)
            except OSError:
                pass
        super().server_bind()

    def handle_error(self, request, client_address):
        log(f"request handler error: {sys.exc_info()[0].__name__}")


class GuardTLSServer(GuardHTTPServer):
    ssl_context = None

    def get_request(self):
        client, address = self.socket.accept()
        try:
            wrapped = self.ssl_context.wrap_socket(
                client, server_side=True, do_handshake_on_connect=False
            )
            return wrapped, address
        except Exception:
            try:
                client.close()
            except OSError:
                pass
            raise


class GuardHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "rumahl-web-guard"
    sys_version = ""

    def log_message(self, format, *args):
        # Match nginx's access_log off behavior; only guard transitions matter.
        return

    def _scheme(self):
        return "https" if isinstance(self.connection, ssl.SSLSocket) else "http"

    def _send_common_headers(self, length=None, close=True):
        if length is not None:
            self.send_header("Content-Length", str(length))
        if close:
            self.send_header("Connection", "close")
            self.close_connection = True
        self.send_header("X-Rumahl-Web-Fallback", "1")
        self.send_header("X-Content-Type-Options", "nosniff")

    def send_bytes(self, status, content_type, body, cache="no-store", headers=None):
        if isinstance(body, str):
            body = body.encode("utf-8")
        self.send_response_only(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Cache-Control", cache)
        for name, value in headers or []:
            self.send_header(name, value)
        self._send_common_headers(len(body))
        self.end_headers()
        if self.command != "HEAD":
            try:
                self.wfile.write(body)
                self.wfile.flush()
            except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
                pass

    def send_json(self, status, document, headers=None):
        self.send_bytes(
            status,
            "application/json; charset=utf-8",
            (json.dumps(document) + "\n").encode("utf-8"),
            headers=headers,
        )

    def send_boot_page(self, status):
        try:
            body = BOOT_PAGE.read_bytes()
        except OSError:
            body = (
                b"<!doctype html><html><head><meta charset=utf-8>"
                b"<title>rumahl OS</title></head><body><main><h1>rumahl OS</h1>"
                b"<p>The web service is restarting. This page refreshes automatically.</p>"
                b"<script>setTimeout(function(){location.reload()},2000)</script>"
                b"</main></body></html>"
            )
        self.send_bytes(status, "text/html; charset=utf-8", body)

    def send_not_found(self):
        self.send_bytes(404, "text/plain; charset=utf-8", b"Not found\n")

    def _serve_file(self, path, content_type=None, cache="public, max-age=300"):
        try:
            metadata = path.stat()
        except OSError:
            self.send_not_found()
            return
        if not path.is_file():
            self.send_not_found()
            return
        mime = content_type or mimetypes.guess_type(str(path))[0] or "application/octet-stream"
        self.send_response_only(200)
        self.send_header("Content-Type", mime)
        self.send_header("Cache-Control", cache)
        self._send_common_headers(metadata.st_size)
        self.end_headers()
        if self.command == "HEAD":
            return
        try:
            with path.open("rb") as source:
                while True:
                    chunk = source.read(65536)
                    if not chunk:
                        break
                    self.wfile.write(chunk)
            self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError, ssl.SSLError):
            pass

    def _serve_asset(self, path):
        if self.command not in ("GET", "HEAD"):
            self.send_not_found()
            return
        relative = unquote(path.lstrip("/"))
        root = STATIC_ROOT.resolve()
        try:
            target = (root / relative).resolve()
        except OSError:
            self.send_not_found()
            return
        if not target.is_relative_to(root) or not target.is_file():
            self.send_not_found()
            return
        self._serve_file(target, cache="public, max-age=31536000, immutable")

    def _serve_guard_status(self):
        if self.command not in ("GET", "HEAD"):
            self.send_not_found()
            return
        try:
            body = STATUS_FILE.read_bytes()
        except OSError:
            body = b'{"version":1,"mode":"fallback","fallbackActive":true}\n'
        self.send_bytes(200, "application/json; charset=utf-8", body)

    def _serve_lifecycle(self):
        if self.command not in ("GET", "HEAD"):
            self.send_not_found()
            return
        try:
            body = LIFECYCLE_FILE.read_bytes()
        except OSError:
            body = b'{"state":"starting"}\n'
        self.send_bytes(200, "application/json; charset=utf-8", body)

    def _forward_headers(self, chunked):
        headers = []
        host_seen = False
        for name, value in self.headers.items():
            lower = name.lower()
            if lower == "host":
                host_seen = True
            if lower in STRIPPED_REQUEST_HEADERS:
                continue
            if lower == "transfer-encoding" and not chunked:
                continue
            headers.append((name, value))
        if not host_seen:
            headers.append(("Host", "localhost"))
        headers.append(("X-Forwarded-Proto", self._scheme()))
        headers.append(("X-Real-IP", client_ip(self.client_address)))
        headers.append(("Connection", "close"))
        return headers

    def _stream_chunked_request(self, connection):
        while True:
            line = self.rfile.readline(8192)
            if not line:
                return
            connection.send(line)
            try:
                size = int(line.split(b";", 1)[0].strip(), 16)
            except ValueError:
                return
            if size == 0:
                while True:
                    trailer = self.rfile.readline(8192)
                    connection.send(trailer)
                    if trailer in (b"\r\n", b"\n", b""):
                        return
            remaining = size + 2
            while remaining > 0:
                chunk = self.rfile.read(min(65536, remaining))
                if not chunk:
                    return
                connection.send(chunk)
                remaining -= len(chunk)

    def _proxy(self):
        if not self.path.startswith("/"):
            self.send_bytes(400, "text/plain; charset=utf-8", b"Bad request\n")
            return
        chunked = any(
            "chunked" in value.lower()
            for value in self.headers.get_all("Transfer-Encoding", [])
        )
        length = None
        if not chunked:
            raw_length = self.headers.get("Content-Length")
            if raw_length is not None:
                try:
                    length = int(raw_length)
                except ValueError:
                    self.send_bytes(400, "text/plain; charset=utf-8", b"Bad request\n")
                    return
                if length < 0:
                    self.send_bytes(400, "text/plain; charset=utf-8", b"Bad request\n")
                    return
        connection = UnixHTTPConnection(GATEWAY_SOCKET, timeout=120)
        try:
            connection.putrequest(
                self.command,
                self.path,
                skip_host=True,
                skip_accept_encoding=True,
            )
            for name, value in self._forward_headers(chunked):
                connection.putheader(name, value)
            connection.endheaders()
            if chunked:
                self._stream_chunked_request(connection)
            elif length:
                remaining = length
                while remaining > 0:
                    chunk = self.rfile.read(min(65536, remaining))
                    if not chunk:
                        break
                    connection.send(chunk)
                    remaining -= len(chunk)
            response = connection.getresponse()
        except (OSError, http.client.HTTPException, ssl.SSLError):
            connection.close()
            if urlsplit(self.path).path.startswith("/api/"):
                self.send_json(503, {"error": "service-unavailable"})
            else:
                self.send_boot_page(503)
            return
        try:
            self.send_response_only(response.status, response.reason)
            for name, value in response.getheaders():
                if name.lower() in STRIPPED_RESPONSE_HEADERS:
                    continue
                self.send_header(name, value)
            self.send_header("Connection", "close")
            self.send_header("X-Rumahl-Web-Fallback", "1")
            self.close_connection = True
            self.end_headers()
            if self.command != "HEAD":
                while True:
                    chunk = response.read(65536)
                    if not chunk:
                        break
                    self.wfile.write(chunk)
                self.wfile.flush()
        except (OSError, http.client.HTTPException, ssl.SSLError, BrokenPipeError):
            pass
        finally:
            try:
                connection.close()
            except OSError:
                pass

    def _tunnel(self):
        if not self.path.startswith("/"):
            self.send_bytes(400, "text/plain; charset=utf-8", b"Bad request\n")
            return
        upstream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        upstream.settimeout(30)
        try:
            upstream.connect(str(GATEWAY_SOCKET))
            lines = [f"{self.command} {self.path} {self.request_version}\r\n"]
            host_seen = False
            for name, value in self.headers.items():
                lower = name.lower()
                if lower == "host":
                    host_seen = True
                if lower in {
                    "x-user-id",
                    "x-session-id",
                    "x-forwarded-user",
                    "x-forwarded-proto",
                    "x-real-ip",
                }:
                    continue
                lines.append(f"{name}: {value}\r\n")
            if not host_seen:
                lines.append("Host: localhost\r\n")
            lines.append(f"X-Forwarded-Proto: {self._scheme()}\r\n")
            lines.append(f"X-Real-IP: {client_ip(self.client_address)}\r\n")
            lines.append("\r\n")
            upstream.sendall("".join(lines).encode("latin-1", "replace"))
        except OSError:
            upstream.close()
            self.send_boot_page(503)
            return
        client = self.connection
        last_activity = time.monotonic()
        try:
            while not STOP.is_set():
                readable, _, _ = select.select([client, upstream], [], [], 1.0)
                if not readable:
                    if time.monotonic() - last_activity > 600:
                        break
                    continue
                for source in readable:
                    try:
                        data = source.recv(65536)
                    except (OSError, ssl.SSLError):
                        data = b""
                    if not data:
                        return
                    last_activity = time.monotonic()
                    destination = upstream if source is client else client
                    try:
                        destination.sendall(data)
                    except OSError:
                        return
        finally:
            self.close_connection = True
            try:
                upstream.close()
            except OSError:
                pass

    def _recovery_cookie_token(self):
        values = self.headers.get_all("Cookie") or []
        if len(values) != 1:
            return None
        header = values[0]
        preferred = (
            RECOVERY_COOKIE_HTTP if self._scheme() == "http" else RECOVERY_COOKIE
        )
        preferred_value = None
        fallback_value = None
        for pair in header.split(";"):
            pair = pair.strip()
            if "=" not in pair:
                continue
            name, value = pair.split("=", 1)
            if name not in (RECOVERY_COOKIE, RECOVERY_COOKIE_HTTP):
                continue
            if (
                not value
                or len(value) > 256
                or any(
                    not (character.isalnum() or character in ".-_")
                    for character in value
                )
            ):
                return None
            slot = preferred_value if name == preferred else fallback_value
            if slot is not None:
                return None
            if name == preferred:
                preferred_value = value
            else:
                fallback_value = value
        return preferred_value or fallback_value

    def _origin_ok(self):
        origin = self.headers.get("Origin")
        host = self.headers.get("Host")
        if not origin or not host:
            return False
        expected = f"{self._scheme()}://{host}".lower().rstrip("/")
        return origin.strip().lower().rstrip("/") == expected

    def _read_body(self, limit):
        if any(
            "chunked" in value.lower()
            for value in self.headers.get_all("Transfer-Encoding", [])
        ):
            return None, 400
        raw_length = self.headers.get("Content-Length")
        if raw_length is None:
            return b"", 200
        try:
            length = int(raw_length)
        except ValueError:
            return None, 400
        if length < 0:
            return None, 400
        if length > limit:
            return None, 413
        data = self.rfile.read(length)
        if len(data) != length:
            return None, 400
        return data, 200

    def _recovery_json_error(self, status, code, headers=None):
        self.send_json(status, {"error": code}, headers=headers)

    def _cookie_headers(self, token=None, lifetime=0, clear=False):
        scheme = self._scheme()
        headers = []
        if clear or token is None:
            if scheme == "http":
                headers.append(
                    (
                        "Set-Cookie",
                        f"{RECOVERY_COOKIE_HTTP}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
                    )
                )
                headers.append(
                    (
                        "Set-Cookie",
                        f"{RECOVERY_COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0",
                    )
                )
            else:
                headers.append(
                    (
                        "Set-Cookie",
                        f"{RECOVERY_COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0",
                    )
                )
                headers.append(
                    (
                        "Set-Cookie",
                        f"{RECOVERY_COOKIE_HTTP}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
                    )
                )
            return headers
        if scheme == "http":
            headers.append(
                (
                    "Set-Cookie",
                    f"{RECOVERY_COOKIE_HTTP}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={lifetime}",
                )
            )
            headers.append(
                (
                    "Set-Cookie",
                    f"{RECOVERY_COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0",
                )
            )
        else:
            headers.append(
                (
                    "Set-Cookie",
                    f"{RECOVERY_COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={lifetime}",
                )
            )
            headers.append(
                (
                    "Set-Cookie",
                    f"{RECOVERY_COOKIE_HTTP}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
                )
            )
        return headers

    def _serve_recovery_page(self):
        try:
            body = RECOVERY_PAGE.read_bytes()
        except OSError:
            body = (
                b"<!doctype html><html><head><meta charset=utf-8><title>rumahl Recovery Environment</title></head>"
                b"<body><main><h1>rumahl Recovery Environment</h1>"
                b"<p>The web guard is serving recovery, but the Recovery Environment files are missing.</p>"
                b"</main></body></html>"
            )
        languages = (self.headers.get("Accept-Language") or "").strip().lower()
        lang = "de" if languages.startswith("de") else "en"
        body = body.replace(b"{{lang}}", lang.encode("ascii"))
        self.send_bytes(
            200,
            "text/html; charset=utf-8",
            body,
            headers=[
                (
                    "Content-Security-Policy",
                    "default-src 'none'; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; img-src 'self' data:; font-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
                ),
                ("X-Rumahl-Recovery-Fallback", "1"),
            ],
        )

    def _serve_recovery_file(self, kind):
        if self.command not in ("GET", "HEAD"):
            self.send_not_found()
            return
        if kind == "script":
            try:
                body = RECOVERY_SCRIPT.read_bytes()
            except OSError:
                self.send_not_found()
                return
            self.send_bytes(
                200,
                "application/javascript; charset=utf-8",
                body,
                headers=[("Content-Security-Policy", "default-src 'none'; base-uri 'none'")],
            )
            return
        if kind == "i18n":
            try:
                raw = RECOVERY_I18N.read_text(encoding="utf-8").strip()
            except OSError:
                raw = '{"primary":"en","locales":{}}'
            self.send_bytes(
                200,
                "application/javascript; charset=utf-8",
                f"window.RRE_I18N={raw};",
            )
            return
        assets = {
            "xterm.js": (RECOVERY_ASSET_ROOT / "xterm.js", "application/javascript; charset=utf-8"),
            "xterm-fit.js": (RECOVERY_ASSET_ROOT / "xterm-fit.js", "application/javascript; charset=utf-8"),
            "xterm.css": (RECOVERY_ASSET_ROOT / "xterm.css", "text/css; charset=utf-8"),
            "wallpaper": (RECOVERY_WALLPAPER, "image/jpeg"),
            "icon.svg": (RECOVERY_ICON_SVG, "image/svg+xml"),
            "icon.png": (RECOVERY_ICON_PNG, "image/png"),
        }
        path, content_type = assets[kind]
        try:
            body = path.read_bytes()
        except OSError:
            self.send_not_found()
            return
        self.send_bytes(200, content_type, body, cache="public, max-age=300")

    def _handle_recovery_auth(self, token):
        configured = recovery_auth_configured()
        if self.command == "GET":
            authenticated = bool(
                token and verify_recovery_session_token(token)
            )
            boot = recovery_boot_mode()
            self.send_json(
                200,
                {
                    "recoveryVersion": 1,
                    "configured": configured,
                    "authenticated": authenticated,
                    "lockedSeconds": auth_lockout_remaining(),
                    "legacy": False,
                    "mode": "boot" if boot else "live",
                    "bootRecovery": boot,
                    "fullAccess": boot,
                    "rootTerminal": False,
                    "emergency": True,
                },
            )
            return
        if self.command != "POST":
            self._recovery_json_error(405, "method-not-allowed")
            return
        if not self._origin_ok():
            self._recovery_json_error(403, "forbidden")
            return
        raw, status = self._read_body(4096)
        if raw is None:
            self._recovery_json_error(status, "invalid-request")
            return
        if (self.headers.get("Content-Type") or "").split(";")[0].strip().lower() != "application/json":
            self._recovery_json_error(415, "unsupported-media-type")
            return
        try:
            body = json.loads(raw.decode("utf-8"))
        except Exception:
            self._recovery_json_error(400, "invalid-request")
            return
        if (
            not isinstance(body, dict)
            or set(body) != {"password"}
            or not isinstance(body.get("password"), str)
            or not body["password"]
            or len(body["password"]) > 4096
        ):
            self._recovery_json_error(400, "invalid-request")
            return
        if not configured:
            self._recovery_json_error(503, "recovery-password-not-configured")
            return
        remaining = auth_lockout_remaining()
        if remaining > 0:
            self._recovery_json_error(
                429, "too-many-attempts", headers=[("Retry-After", str(remaining))]
            )
            return
        outcome = verify_password_through_platform(body["password"])
        if outcome == "ok":
            record_auth_success()
            token_value = issue_recovery_session_token()
            if token_value is None:
                self._recovery_json_error(503, "recovery-auth-unavailable")
                return
            self.send_bytes(
                204,
                "application/json; charset=utf-8",
                b"",
                headers=self._cookie_headers(
                    token_value, RECOVERY_SESSION_SECONDS
                ),
            )
            return
        if outcome == "invalid":
            retry_after = record_auth_failure()
            if retry_after:
                self._recovery_json_error(
                    429, "too-many-attempts", headers=[("Retry-After", str(retry_after))]
                )
            else:
                self._recovery_json_error(401, "invalid-recovery-password")
            return
        if outcome == "not-configured":
            self._recovery_json_error(503, "recovery-password-not-configured")
            return
        self._recovery_json_error(503, "recovery-auth-unavailable")

    def _handle_recovery_lock(self):
        if self.command != "POST":
            self._recovery_json_error(405, "method-not-allowed")
            return
        if not self._origin_ok():
            self._recovery_json_error(403, "forbidden")
            return
        self.send_bytes(
            204,
            "application/json; charset=utf-8",
            b"",
            headers=self._cookie_headers(clear=True),
        )

    def _emergency_status(self):
        sensors = read_sensors_data()
        platform_state = service_state("platform")
        renderer_state = service_state("renderer")
        platform_check = "ok" if probe_gateway_healthy() else "error"
        renderer_check = "ok" if renderer_state == "running" else "error"
        audit_check = "ok" if Path("/var/lib/rumahl/audit.sqlite").is_file() else "disabled"
        apps_check = (
            "ok"
            if Path("/run/rumahl-runtime-supervisor/control.sock").exists()
            else "warning"
        )
        checks = [
            {"id": "platform", "state": platform_check},
            {"id": "renderer", "state": renderer_check},
            {"id": "audit", "state": audit_check},
            {"id": "apps", "state": apps_check},
            {"id": "sensors", "state": sensors["level"]},
        ]
        level = "error" if platform_check == "error" or renderer_check == "error" or sensors["level"] == "error" else "warning" if sensors["level"] == "warning" or apps_check != "ok" or audit_check != "ok" else "information"
        boot = recovery_boot_mode()
        return {
            "recoveryVersion": 1,
            "ok": level == "information",
            "level": level,
            "now": int(time.time()),
            "lastAuditSequence": 0,
            "checks": checks,
            "mode": "boot" if boot else "live",
            "bootRecovery": boot,
            "emergency": True,
        }

    def _emergency_components(self):
        def mapped(unit):
            active = unit_active_state(unit)
            if active in ("active", "reloading"):
                return "running"
            if active in ("failed", "deactivating"):
                return "failed"
            if active in ("inactive", "dead"):
                return "stopped"
            return "unknown"

        return {
            "recoveryVersion": 1,
            "components": [
                {"id": "shell", "kind": "client", "state": "running", "restartable": False, "core": True},
                {"id": "platform", "kind": "service", "state": mapped("rumahl-platform.service"), "restartable": False, "core": True},
                {"id": "renderer", "kind": "service", "state": mapped("rumahl-shell.service"), "restartable": False, "core": True},
                {"id": "audit", "kind": "store", "state": "running" if Path("/var/lib/rumahl/audit.sqlite").is_file() else "disabled", "restartable": False, "core": True},
                {"id": "apps", "kind": "supervisor", "state": "running" if Path("/run/rumahl-runtime-supervisor/control.sock").exists() else "stopped", "restartable": False, "core": True},
                {"id": "monitor", "kind": "monitor", "state": "running", "restartable": False, "core": True},
                {"id": "diagnostics", "kind": "diagnostics", "state": "running", "restartable": False, "core": True},
                {"id": "accounts", "kind": "service", "state": "running" if Path("/run/rumahl-host-config/control.sock").exists() else "disabled", "restartable": False, "core": True},
                {"id": "updates", "kind": "service", "state": "running" if Path("/usr/lib/rumahl/system-update").is_file() else "disabled", "restartable": False, "core": False},
            ],
        }

    def _emergency_diagnostics(self):
        problems = []
        if not probe_gateway_healthy():
            platform_state = unit_active_state("rumahl-platform.service")
            detail = "The normal rumahl OS web interface is unavailable until the platform service starts again."
            if platform_state and platform_state != "unknown":
                detail += f" Service state: {platform_state}."
            cause = root_cause_line()
            if cause:
                detail += f" Last error: {cause}"
            problems.append({
                "id": "platform",
                "severity": "error",
                "title": "The platform service is not running",
                "detail": detail,
                "fix": "repair-platform",
            })
        if unit_active_state("rumahl-shell.service") == "failed":
            problems.append({
                "id": "renderer",
                "severity": "warning",
                "title": "The desktop renderer is not running",
                "detail": "The shell renderer service is in a failed state. Starting or restarting the platform service may help.",
                "fix": None,
            })
        sensors = read_sensors_data()
        if sensors["level"] == "error":
            problems.append({
                "id": "sensors", "severity": "error",
                "title": "Critical resource pressure",
                "detail": "CPU load, memory or temperature is at a critical level.",
                "fix": None,
            })
        elif sensors["level"] == "warning":
            problems.append({
                "id": "sensors", "severity": "warning",
                "title": "High resource pressure",
                "detail": "A resource is running high and should be watched.",
                "fix": None,
            })
        storage = read_storage_data()
        if storage["level"] in ("warning", "error") and storage["percent"] is not None:
            problems.append({
                "id": "storage",
                "severity": storage["level"],
                "title": "The disk is almost full" if storage["level"] == "error" else "The disk is filling up",
                "detail": f"The root filesystem is {storage['percent']:.0f}% full.",
                "fix": "open-storage",
            })
        return {"problems": problems}

    def _emergency_api(self, path, query):
        token = self._recovery_cookie_token()
        if path == "/api/v1/recovery/auth":
            self._handle_recovery_auth(token)
            return
        if path == "/api/v1/recovery/lock":
            self._handle_recovery_lock()
            return
        if not token or not verify_recovery_session_token(token):
            self._recovery_json_error(401, "unauthorized")
            return

        def method_is(value):
            return self.command == value

        if path == "/api/v1/recovery/status" and method_is("GET"):
            self.send_json(200, self._emergency_status())
            return
        if path == "/api/v1/recovery/components" and method_is("GET"):
            self.send_json(200, self._emergency_components())
            return
        if path == "/api/v1/recovery/diagnostics" and method_is("GET"):
            self.send_json(200, self._emergency_diagnostics())
            return
        if path == "/api/v1/recovery/sensors" and method_is("GET"):
            self.send_json(200, read_sensors_data())
            return
        if path == "/api/v1/recovery/storage" and method_is("GET"):
            self.send_json(200, read_storage_data())
            return
        if path == "/api/v1/recovery/boot" and method_is("GET"):
            self.send_json(200, read_boot_data())
            return
        if path == "/api/v1/recovery/system" and method_is("GET"):
            self.send_json(200, read_system_data())
            return
        if path == "/api/v1/recovery/network" and method_is("GET"):
            self.send_json(200, read_network_data())
            return
        if path == "/api/v1/recovery/network-test":
            if not method_is("POST"):
                self._recovery_json_error(405, "method-not-allowed")
                return
            if not self._origin_ok():
                self._recovery_json_error(403, "forbidden")
                return
            self.send_json(200, network_test_data())
            return
        if path == "/api/v1/recovery/logs" and method_is("GET"):
            source = (query.get("source") or ["platform"])[0]
            if source not in ("platform", "system"):
                self._recovery_json_error(400, "invalid-request")
                return
            level_raw = (query.get("level") or [""])[0]
            level_map = {"": None, "all": None, "error": "err", "warning": "warning", "critical": "crit"}
            if level_raw not in level_map:
                self._recovery_json_error(400, "invalid-request")
                return
            try:
                limit = max(1, min(500, int((query.get("limit") or ["150"])[0])))
                offset = max(0, min(5000, int((query.get("offset") or ["0"])[0])))
            except ValueError:
                self._recovery_json_error(400, "invalid-request")
                return
            self.send_json(200, read_logs_data(source, level_map[level_raw], limit, offset))
            return
        if path == "/api/v1/recovery/disks" and method_is("GET"):
            self.send_json(200, read_disks_data())
            return
        if path == "/api/v1/recovery/disk-test":
            if not method_is("POST"):
                self._recovery_json_error(405, "method-not-allowed")
                return
            if not self._origin_ok():
                self._recovery_json_error(403, "forbidden")
                return
            raw, status = self._read_body(1024)
            if raw is None:
                self._recovery_json_error(status, "invalid-request")
                return
            try:
                body = json.loads(raw.decode("utf-8"))
            except Exception:
                self._recovery_json_error(400, "invalid-request")
                return
            name = body.get("name") if isinstance(body, dict) else None
            test = body.get("test", "short") if isinstance(body, dict) else "short"
            if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z0-9/_.-]{1,128}", name):
                self._recovery_json_error(400, "invalid-request")
                return
            test = "long" if test == "long" else "short"
            result = command(["smartctl", "-t", test, f"/dev/{name}"], timeout=30)
            if result.returncode == 0:
                self.send_bytes(204, "application/json; charset=utf-8", b"")
            else:
                self._recovery_json_error(503, "service-unavailable")
            return
        if path == "/api/v1/recovery/settings":
            if method_is("GET"):
                self.send_json(200, load_recovery_settings())
                return
            if method_is("PUT"):
                if not self._origin_ok():
                    self._recovery_json_error(403, "forbidden")
                    return
                raw, status = self._read_body(1024)
                if raw is None:
                    self._recovery_json_error(status, "invalid-request")
                    return
                try:
                    body = json.loads(raw.decode("utf-8"))
                except Exception:
                    self._recovery_json_error(400, "invalid-request")
                    return
                if not isinstance(body, dict) or type(body.get("autoRepair")) is not bool:
                    self._recovery_json_error(400, "invalid-request")
                    return
                if set(body) - {"autoRepair", "safeMode", "disabledApps"}:
                    self._recovery_json_error(400, "invalid-request")
                    return
                settings = load_recovery_settings()
                settings["autoRepair"] = body["autoRepair"]
                try:
                    save_recovery_settings(settings)
                except OSError:
                    self._recovery_json_error(503, "service-unavailable")
                    return
                self.send_bytes(204, "application/json; charset=utf-8", b"")
                return
            self._recovery_json_error(405, "method-not-allowed")
            return
        if path == "/api/v1/recovery/host":
            if method_is("GET"):
                response = recovery_broker_request({"action": "status", "rreToken": token})
            elif method_is("POST"):
                if not self._origin_ok():
                    self._recovery_json_error(403, "forbidden")
                    return
                raw, status = self._read_body(1024)
                if raw is None:
                    self._recovery_json_error(status, "invalid-request")
                    return
                try:
                    body = json.loads(raw.decode("utf-8"))
                except Exception:
                    self._recovery_json_error(400, "invalid-request")
                    return
                if not isinstance(body, dict):
                    self._recovery_json_error(400, "invalid-request")
                    return
                body = dict(body)
                body["rreToken"] = token
                response = recovery_broker_request(body)
            else:
                self._recovery_json_error(405, "method-not-allowed")
                return
            if response is None:
                self._recovery_json_error(503, "service-unavailable")
                return
            status = response.get("status") if isinstance(response.get("status"), int) else 503
            if status not in (200, 202, 400, 403, 409):
                status = 503
            self.send_json(status, response)
            return
        if path == "/api/v1/recovery/apps" and method_is("GET"):
            self._recovery_json_error(503, "service-unavailable")
            return
        if path == "/api/v1/recovery/crashes" and method_is("GET"):
            self.send_json(200, {"recoveryVersion": 1, "apps": [], "disabled": []})
            return
        if path.startswith("/api/v1/recovery/apps/") and method_is("GET"):
            self._recovery_json_error(503, "service-unavailable")
            return
        if path in ("/api/v1/recovery/restart", "/api/v1/recovery/self-heal", "/api/v1/recovery/quarantine"):
            if not method_is("POST"):
                self._recovery_json_error(405, "method-not-allowed")
                return
            if not self._origin_ok():
                self._recovery_json_error(403, "forbidden")
                return
            self._recovery_json_error(503, "service-unavailable")
            return
        if path == "/api/v1/recovery/audit" and method_is("GET"):
            self._recovery_json_error(503, "service-unavailable")
            return
        self._recovery_json_error(404, "not-found")

    def _emergency_redirect(self):
        if self.command in ("GET", "HEAD"):
            self.send_response_only(302)
            self.send_header("Location", "/recovery")
            self.send_header("Cache-Control", "no-store")
            self._send_common_headers(0)
            self.end_headers()
        else:
            self.send_bytes(503, "application/json; charset=utf-8", b'{"error":"service-unavailable","emergency":true}\n')

    def _dispatch(self):
        path = urlsplit(self.path).path
        if path == "/rumahl-web-guard.json":
            self._serve_guard_status()
            return
        if path.startswith("/assets/"):
            self._serve_asset(path)
            return
        if EMERGENCY_ACTIVE and path == "/boot.html":
            self._emergency_redirect()
            return
        if path == "/boot.html":
            self.send_boot_page(200)
            return
        if path == "/rumahl-lifecycle.json":
            self._serve_lifecycle()
            return
        if EMERGENCY_ACTIVE:
            if path == "/recovery":
                self._serve_recovery_page()
                return
            if path == "/recovery.js":
                self._serve_recovery_file("script")
                return
            if path == "/rre-i18n.js":
                self._serve_recovery_file("i18n")
                return
            if path == "/recovery/xterm.js":
                self._serve_recovery_file("xterm.js")
                return
            if path == "/recovery/xterm-fit.js":
                self._serve_recovery_file("xterm-fit.js")
                return
            if path == "/recovery/xterm.css":
                self._serve_recovery_file("xterm.css")
                return
            if path == "/offline/wallpaper.jpg":
                self._serve_recovery_file("wallpaper")
                return
            if path == "/icon.svg":
                self._serve_recovery_file("icon.svg")
                return
            if path == "/icon-512.png":
                self._serve_recovery_file("icon.png")
                return
            if path.startswith("/api/v1/recovery/"):
                self._emergency_api(path, parse_qs(urlsplit(self.path).query))
                return
            if path == "/api/v1/ready":
                self.send_json(200, {"ready": False, "emergency": True})
                return
            if path.startswith("/api/"):
                self.send_json(503, {"error": "service-unavailable", "emergency": True})
                return
            self._emergency_redirect()
            return
        if self.headers.get("Upgrade"):
            self._tunnel()
            return
        self._proxy()

    def do_GET(self):
        self._dispatch()

    def do_HEAD(self):
        self._dispatch()

    def do_POST(self):
        self._dispatch()

    def do_PUT(self):
        self._dispatch()

    def do_PATCH(self):
        self._dispatch()

    def do_DELETE(self):
        self._dispatch()

    def do_OPTIONS(self):
        self._dispatch()


class FallbackController:
    def __init__(self):
        self.servers = []
        self.threads = []

    def add(self, server, port):
        thread = threading.Thread(
            target=server.serve_forever,
            kwargs={"poll_interval": 0.25},
            name=f"web-guard-{port}",
            daemon=True,
        )
        thread.start()
        self.servers.append(server)
        self.threads.append(thread)
        log(f"fallback web server listening on port {port}")
        return port

    def stop(self):
        for server in self.servers:
            try:
                server.shutdown()
            except Exception:
                pass
        for server in self.servers:
            try:
                server.server_close()
            except Exception:
                pass
        for thread in self.threads:
            thread.join(timeout=2.0)
        self.servers = []
        self.threads = []


def create_server(port, tls_context=None):
    last_error = None
    for family, address in ((socket.AF_INET6, "::"), (socket.AF_INET, "0.0.0.0")):
        try:
            if tls_context is None:
                server_class = GuardHTTPServer
            else:
                server_class = type(
                    "ConfiguredGuardTLSServer",
                    (GuardTLSServer,),
                    {"ssl_context": tls_context},
                )
            server_class.address_family = family
            return server_class((address, port), GuardHandler)
        except OSError as error:
            last_error = error
    raise last_error or OSError(f"could not bind port {port}")


def start_fallback():
    controller = FallbackController()
    try:
        port = controller.add(create_server(HTTP_PORT), HTTP_PORT)
    except OSError as error:
        log(f"fallback HTTP port {HTTP_PORT} unavailable: {error}")
        port = None
    context = None
    try:
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.minimum_version = ssl.TLSVersion.TLSv1_2
        context.load_cert_chain(str(TLS_CERT), str(TLS_KEY))
    except (OSError, ssl.SSLError, ValueError) as error:
        log(f"fallback TLS unavailable: {error}")
        context = None
    if context is not None:
        try:
            controller.add(create_server(HTTPS_PORT, context), HTTPS_PORT)
        except OSError as error:
            log(f"fallback HTTPS port {HTTPS_PORT} unavailable: {error}")
    if not controller.servers:
        return None
    return controller


def handle_signal(signum, frame):
    STOP.set()


def platform_takeover_due(platform_state, healthy, unavailable_since, now):
    if healthy or unavailable_since is None:
        return False
    elapsed = now - unavailable_since
    if platform_state == "failed":
        return elapsed >= 1.0
    if platform_state in ("activating", "reloading", "auto-restart"):
        return elapsed >= 25.0
    return elapsed >= 8.0


def run_guard():
    global LAST_ERROR, EMERGENCY_ACTIVE, PLATFORM_STATE
    mode = "starting"
    fallback = None
    last_retry = 0.0
    failures = 0
    emergency = False
    unavailable_since = None
    platform_healthy = False
    platform_state = "unknown"
    write_status(mode, False, "starting", platform_healthy=False, platform_state=platform_state, emergency=False)
    while not STOP.is_set():
        now = time.monotonic()
        platform_state = unit_active_state(PLATFORM_UNIT)
        PLATFORM_STATE = platform_state
        platform_healthy = probe_gateway_healthy()
        if platform_healthy:
            unavailable_since = None
        elif unavailable_since is None:
            unavailable_since = now
        takeover = platform_takeover_due(
            platform_state, platform_healthy, unavailable_since, now
        )
        if takeover:
            if not emergency:
                log(
                    f"platform unavailable ({platform_state}); Live Recovery Environment takes over"
                )
                emergency = True
                EMERGENCY_ACTIVE = True
                if fallback is not None:
                    fallback.stop()
                    fallback = None
                stop_nginx()
                fallback = start_fallback()
                last_retry = time.monotonic()
                if fallback is not None:
                    mode = "emergency"
                    write_status(
                        mode, False, LAST_ERROR or f"platform {platform_state}",
                        platform_healthy=False, platform_state=platform_state, emergency=True,
                    )
                else:
                    mode = "degraded"
                    write_status(
                        mode, False, LAST_ERROR or "fallback bind failed",
                        platform_healthy=False, platform_state=platform_state, emergency=True,
                    )
            elif fallback is None:
                fallback = start_fallback()
                if fallback is not None:
                    mode = "emergency"
                    write_status(
                        mode, False, LAST_ERROR or f"platform {platform_state}",
                        platform_healthy=False, platform_state=platform_state, emergency=True,
                    )
            STOP.wait(1.0)
            continue
        if emergency and platform_healthy:
            log("platform recovered; returning to normal web service")
            emergency = False
            EMERGENCY_ACTIVE = False
            unavailable_since = None
            if fallback is not None:
                fallback.stop()
                fallback = None
            STOP.wait(0.2)
            if STOP.is_set():
                break
            if nginx_healthy():
                mode = "nginx"
                failures = 0
                write_status(mode, True, platform_healthy=True, platform_state=platform_state, emergency=False)
            elif attempt_nginx_recovery():
                LAST_ERROR = ""
                mode = "nginx"
                failures = 0
                write_status(mode, True, platform_healthy=True, platform_state=platform_state, emergency=False)
            else:
                stop_nginx()
                fallback = start_fallback()
                last_retry = time.monotonic()
                if fallback is not None:
                    mode = "fallback"
                    write_status(mode, False, LAST_ERROR, platform_healthy=True, platform_state=platform_state, emergency=False)
                else:
                    mode = "degraded"
                    write_status(mode, False, LAST_ERROR or "fallback bind failed", platform_healthy=True, platform_state=platform_state, emergency=False)
            STOP.wait(1.0)
            continue
        if fallback is None:
            if nginx_healthy():
                failures = 0
                if mode != "nginx":
                    log("nginx is healthy")
                    mode = "nginx"
                    write_status(
                        mode, True, platform_healthy=platform_healthy,
                        platform_state=platform_state, emergency=False,
                    )
            else:
                failures += 1
                if failures >= 2:
                    failures = 0
                    if attempt_nginx_recovery():
                        LAST_ERROR = ""
                        mode = "nginx"
                        write_status(
                            mode, True, platform_healthy=platform_healthy,
                            platform_state=platform_state, emergency=False,
                        )
                    else:
                        stop_nginx()
                        fallback = start_fallback()
                        last_retry = time.monotonic()
                        if fallback is not None:
                            mode = "fallback"
                            write_status(
                                mode, False, LAST_ERROR, platform_healthy=platform_healthy,
                                platform_state=platform_state, emergency=False,
                            )
                        else:
                            mode = "degraded"
                            write_status(
                                mode, False, LAST_ERROR or "fallback bind failed",
                                platform_healthy=platform_healthy, platform_state=platform_state,
                                emergency=False,
                            )
        elif now - last_retry >= NGINX_RETRY_SECONDS and not STOP.is_set():
            last_retry = now
            log("retrying nginx while fallback is active")
            fallback.stop()
            fallback = None
            STOP.wait(0.2)
            if STOP.is_set():
                break
            if attempt_nginx_recovery():
                LAST_ERROR = ""
                mode = "nginx"
                write_status(
                    mode, True, platform_healthy=platform_healthy,
                    platform_state=platform_state, emergency=False,
                )
            else:
                stop_nginx()
                fallback = start_fallback()
                if fallback is not None:
                    mode = "fallback"
                    write_status(
                        mode, False, LAST_ERROR, platform_healthy=platform_healthy,
                        platform_state=platform_state, emergency=False,
                    )
                else:
                    mode = "degraded"
                    write_status(
                        mode, False, LAST_ERROR or "fallback bind failed",
                        platform_healthy=platform_healthy, platform_state=platform_state,
                        emergency=False,
                    )
        STOP.wait(1.0)
    EMERGENCY_ACTIVE = False
    if fallback is not None:
        fallback.stop()
    write_status("stopped", False, "", platform_healthy=False, platform_state=platform_state, emergency=False)


def main():
    signal.signal(signal.SIGTERM, handle_signal)
    signal.signal(signal.SIGINT, handle_signal)
    run_guard()
    return 0


if __name__ == "__main__":
    sys.exit(main())
