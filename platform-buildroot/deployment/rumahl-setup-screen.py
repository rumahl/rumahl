#!/usr/bin/env python3
"""Full-screen web-setup screen for the local console and serial console.

The image has no console login before web setup completes. This helper owns
tty1 (and an optional serial console) until /var/lib/rumahl/.provisioned
exists, renders the rumahl ASCII logo, all current global IP addresses and the
browser instruction, and redraws when DHCP leases appear.
"""

from __future__ import annotations

import argparse
import fcntl
import os
import re
import shutil
import struct
import subprocess
import sys
import termios
import time
from pathlib import Path

MARKER = Path("/var/lib/rumahl/.provisioned")
PLATFORM_ENV = Path("/etc/rumahl/platform.env")
DEFAULT_TTYS = "/dev/tty1,/dev/ttyS0"
ORIGIN_RE = re.compile(r"^https?://(\[[^\]]+\]|[^/:]+)(?::(\d+))?(?:/|$)")
IP_RE = re.compile(r"\binet6?\s+([0-9a-fA-F:.]+)/\d+")
IFACE_RE = re.compile(r"^\d+:\s+([^\s:]+)")
CONTAINER_IFACE_RE = re.compile(r"^(docker|br-|veth|virbr|podman|cni|flannel|cali|weave|kube)")

LOGO = r"""
                                     _       _
  _ __   _   _   _ __ ___     __ _  | |__   | |
 | '__| | | | | | '_ ` _ \   / _` | | '_ \  | |
 | |    | |_| | | | | | | | | (_| | | | | | | |
 |_|     \__,_| |_| |_| |_|  \__,_| |_| |_| |_|
""".strip("\n")

STYLES = {
    "logo": "\x1b[1;36m",
    "title": "\x1b[1m",
    "skip": "",
    "text": "",
    "url": "\x1b[1;32m",
    "wait": "\x1b[1;33m",
    "muted": "\x1b[2m",
}
RESET = "\x1b[0m"
FRAME = "\x1b[36m"


def port_suffix() -> str:
    try:
        lines = PLATFORM_ENV.read_text(encoding="utf-8").splitlines()
    except OSError:
        return ""
    for raw in lines:
        if not raw.startswith("RUMAHL_PUBLIC_ORIGIN="):
            continue
        value = raw.split("=", 1)[1].strip().strip('"').strip("'")
        match = ORIGIN_RE.match(value)
        if match and match.group(2):
            return f":{match.group(2)}"
    return ""


def global_addresses() -> list[str]:
    ip = shutil.which("ip") or "/usr/sbin/ip"
    found: list[tuple[str, str]] = []
    for family in ("-4", "-6"):
        try:
            result = subprocess.run(
                [ip, "-o", family, "addr", "show", "scope", "global"],
                capture_output=True,
                text=True,
                timeout=2,
                check=False,
            )
        except (OSError, subprocess.SubprocessError):
            continue
        for line in result.stdout.splitlines():
            if "scope global" not in line:
                continue
            iface = IFACE_RE.match(line)
            if iface and CONTAINER_IFACE_RE.match(iface.group(1)):
                continue
            match = IP_RE.search(line)
            if not match:
                continue
            address = match.group(1)
            if address not in {existing for _, existing in found}:
                found.append((family, address))
    # Keep all IPv4 addresses first, then all IPv6 addresses, preserving order.
    addresses: list[str] = []
    for family in ("-4", "-6"):
        for candidate_family, address in found:
            if candidate_family == family:
                addresses.append(address)
    return addresses


def build_content(addresses: list[str], suffix: str) -> list[tuple[str, str]]:
    logo_lines = LOGO.splitlines()
    logo_width = max(len(line) for line in logo_lines)
    lines: list[tuple[str, str]] = [
        ("logo", line.ljust(logo_width)) for line in logo_lines
    ]
    lines.extend([
        ("skip", ""),
        ("title", "Set up rumahl OS"),
        ("skip", ""),
        ("text", "Open one of these addresses in a browser to finish setting up rumahl OS:"),
        ("skip", ""),
    ])
    if addresses:
        for address in addresses:
            host = f"[{address}]" if ":" in address else address
            lines.append(("url", f"https://{host}{suffix}"))
    else:
        lines.append(("wait", "Waiting for a network address ..."))
        lines.append(("wait", "Please wait ..."))
    lines.extend([
        ("skip", ""),
        ("muted", "The device restarts automatically after setup."),
    ])
    return lines


def terminal_size(fd: int) -> tuple[int, int]:
    try:
        packed = fcntl.ioctl(fd, termios.TIOCGWINSZ, b"\0" * 8)
        rows, cols, _, _ = struct.unpack("HHHH", packed)
        if rows > 0 and cols > 0:
            return int(rows), int(cols)
    except OSError:
        pass
    return 24, 80


def render_frame(rows: int, cols: int, addresses: list[str], suffix: str) -> str:
    """Build one complete, self-overwriting screen update."""
    rows = max(6, rows)
    cols = max(20, cols)
    content = build_content(addresses, suffix)
    inner_rows = max(1, rows - 2)
    if len(content) > inner_rows:
        # Keep all addresses; drop decorative blank lines before squeezing.
        content = [line for line in content if line[0] != "skip"]
    if len(content) > inner_rows:
        # Extremely small terminal: keep the logo and the address block visible.
        content = [line for line in content if line[0] in ("logo", "url", "wait")][:inner_rows]
    start_row = 2 + max(0, (inner_rows - len(content)) // 2)
    content_rows = {start_row + index: line for index, line in enumerate(content)}

    out: list[str] = []
    top_bottom = "+" + "-" * (cols - 2) + "+"
    for row in range(1, rows + 1):
        out.append(f"\x1b[{row};1H")
        if row in (1, rows):
            out.append(f"{FRAME}{top_bottom}{RESET}")
            continue
        out.append(f"{FRAME}|{RESET}{' ' * (cols - 2)}{FRAME}|{RESET}")
        line = content_rows.get(row)
        if line is None:
            continue
        style, text = line
        available = cols - 4
        if available <= 0:
            continue
        if len(text) > available:
            text = text[:available]
        column = (cols - len(text)) // 2 + 1
        color = STYLES.get(style, "")
        out.append(f"\x1b[{row};{column}H{color}{text}{RESET}")
    return "".join(out)


def write_screen(path: str, data: str) -> None:
    try:
        fd = os.open(path, os.O_WRONLY | os.O_NOCTTY | os.O_NONBLOCK)
    except OSError:
        return
    try:
        os.write(fd, data.encode("utf-8"))
    except OSError:
        pass
    finally:
        os.close(fd)


def restore_cursor(paths: list[str]) -> None:
    data = "\x1b[0m\x1b[?25h"
    for path in paths:
        write_screen(path, data)


def run(paths: list[str], once: bool = False, preview: bool = False) -> int:
    if preview:
        addresses = global_addresses()
        sys.stdout.write("\x1b[0m\x1b[2J\x1b[H\x1b[?25l")
        sys.stdout.write(render_frame(24, 80, addresses, port_suffix()))
        sys.stdout.write("\x1b[0m\x1b[?25h\n")
        return 0
    shown: dict[str, tuple[int, int]] = {}
    try:
        while not MARKER.exists():
            addresses = global_addresses()
            suffix = port_suffix()
            for path in paths:
                try:
                    fd = os.open(path, os.O_WRONLY | os.O_NOCTTY | os.O_NONBLOCK)
                except OSError:
                    continue
                try:
                    rows, cols = terminal_size(fd)
                    screen = render_frame(rows, cols, addresses, suffix)
                    previous = shown.get(path)
                    if previous != (rows, cols):
                        prefix = "\x1b[0m\x1b[2J\x1b[H\x1b[?25l"
                        shown[path] = (rows, cols)
                    else:
                        prefix = ""
                    os.write(fd, (prefix + screen).encode("utf-8"))
                except OSError:
                    pass
                finally:
                    os.close(fd)
            if once:
                break
            time.sleep(1)
    finally:
        restore_cursor(paths)
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--preview", action="store_true", help="render one 80x24 screen to stdout")
    parser.add_argument("--once", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    raw = os.environ.get("RUMAHL_SETUP_SCREEN_TTYS", DEFAULT_TTYS)
    paths = [item.strip() for item in raw.split(",") if item.strip()]
    if not paths and not args.preview:
        paths = DEFAULT_TTYS.split(",")
    return run(paths, once=args.once, preview=args.preview)


if __name__ == "__main__":
    raise SystemExit(main())
