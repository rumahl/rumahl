#!/usr/bin/python3
"""Privileged terminal session helper started by rumahl-host-config.

The broker validates the requested Linux login account and starts this helper
with a private Unix socket path. The helper drops to that account for both the
login shell and the forwarding process, so the browser terminal behaves like
the local console login: same account, same home, same shell and permissions.
"""
from __future__ import annotations

import errno
import fcntl
import os
import pty
import pwd
import re
import select
import signal
import socket
import stat
import struct
import sys
import termios
import time

USERNAME = re.compile(r"^[a-z0-9][a-z0-9._-]{0,31}$")
ALLOWED_SHELLS = ("/bin/sh", "/bin/bash")
MAX_FRAME = 65536


def drop_privileges(entry: pwd.struct_passwd, username: str) -> None:
    if entry.pw_uid == 0:
        return
    os.initgroups(username, entry.pw_gid)
    os.setgid(entry.pw_gid)
    os.setuid(entry.pw_uid)


def recovery_boot_requested() -> bool:
    try:
        cmdline = Path("/proc/cmdline").read_text(encoding="utf-8")
    except OSError:
        return False
    return "rumahl.recovery=1" in cmdline.split()


def bridge(connection: socket.socket, master: int) -> None:
    os.set_blocking(master, False)
    connection.setblocking(False)
    pending = bytearray()
    to_shell = bytearray()
    to_client = bytearray()
    while True:
        readable = []
        if len(pending) < 131072:
            readable.append(connection)
        if len(to_client) < 131072:
            readable.append(master)
        writable = []
        if to_shell:
            writable.append(master)
        if to_client:
            writable.append(connection)
        if not readable and not writable:
            return
        try:
            ready, can_write, _ = select.select(readable, writable, [])
        except InterruptedError:
            continue
        if connection in can_write:
            try:
                sent = connection.send(to_client)
                del to_client[:sent]
            except BlockingIOError:
                pass
            except OSError:
                return
        if master in can_write:
            try:
                sent = os.write(master, to_shell)
                del to_shell[:sent]
            except BlockingIOError:
                pass
            except OSError as error:
                if error.errno == errno.EIO:
                    return
                raise
        if master in ready:
            try:
                data = os.read(master, 16384)
            except BlockingIOError:
                data = None
            except OSError as error:
                if error.errno == errno.EIO:
                    return
                raise
            if data == b"":
                return
            if data:
                to_client.extend(data)
        if connection in ready:
            try:
                data = connection.recv(16384)
            except BlockingIOError:
                data = None
            except OSError:
                return
            if data == b"":
                return
            if not data:
                continue
            pending.extend(data)
            while len(pending) >= 5:
                kind, length = struct.unpack_from(">BI", pending)
                if length > MAX_FRAME:
                    return
                if len(pending) < length + 5:
                    break
                payload = bytes(pending[5 : 5 + length])
                del pending[: 5 + length]
                if kind == 1 and length == 4:
                    rows, cols = struct.unpack(">HH", payload)
                    fcntl.ioctl(
                        master,
                        termios.TIOCSWINSZ,
                        struct.pack("HHHH", rows, cols, 0, 0),
                    )
                elif kind == 0:
                    to_shell.extend(payload)


def main() -> int:
    if len(sys.argv) != 3:
        return 2
    socket_path, username = sys.argv[1], sys.argv[2]
    if not USERNAME.fullmatch(username):
        return 2
    root_shell = username == "root"
    home = ""
    if root_shell:
        if os.geteuid() != 0 or not recovery_boot_requested():
            return 1
        try:
            entry = pwd.getpwnam("root")
        except KeyError:
            return 1
        home = "/system/root" if os.path.isdir("/system/root") else "/"
        if entry.pw_shell not in ALLOWED_SHELLS:
            entry = pwd.struct_passwd((
                entry.pw_name, entry.pw_passwd, entry.pw_uid, entry.pw_gid,
                entry.pw_gecos, home, "/bin/sh",
            ))
    else:
        try:
            entry = pwd.getpwnam(username)
        except KeyError:
            return 1
        if (
            entry.pw_uid < 1000
            or entry.pw_gid < 1000
            or entry.pw_dir != f"/user/{username}"
            or entry.pw_shell not in ALLOWED_SHELLS
        ):
            return 1
        try:
            metadata = os.lstat(entry.pw_dir)
        except OSError:
            return 1
        if not stat.S_ISDIR(metadata.st_mode):
            return 1
        home = entry.pw_dir

    os.umask(0o177)
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        listener.bind(socket_path)
        listener.listen(1)
        listener.settimeout(30.0)
        try:
            connection, _ = listener.accept()
        except socket.timeout:
            return 0
    finally:
        listener.close()
        try:
            os.unlink(socket_path)
        except OSError:
            pass

    hostname = socket.gethostname().strip() or "rumahl"
    shell = entry.pw_shell
    pid, master = pty.fork()
    if pid == 0:
        try:
            try:
                os.fchown(0, entry.pw_uid, entry.pw_gid)
                os.fchmod(0, 0o620)
            except OSError:
                pass
            os.chdir(home)
            drop_privileges(entry, username)
        except Exception:
            os._exit(126)
        environment = {
            "HOME": home,
            "USER": username,
            "LOGNAME": username,
            "SHELL": shell,
            "TERM": "xterm-256color",
            "COLORTERM": "truecolor",
            "CLICOLOR": "1",
            "LANG": "C.UTF-8",
            "PATH": ("/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
                     if root_shell else "/usr/local/bin:/usr/bin:/bin"),
            "RUMAHL_USER": username,
            "RUMAHL_MACHINE": hostname,
            "RUMAHL_OS_VERSION": "1.0",
        }
        try:
            # A leading '-' makes BusyBox ash and Bash start as login shells,
            # matching a direct console login (profiles and prompt included).
            os.execve(shell, ["-" + os.path.basename(shell)], environment)
        except Exception:
            os._exit(127)

    try:
        drop_privileges(entry, username)
    except Exception:
        pass
    try:
        bridge(connection, master)
    finally:
        try:
            connection.close()
        except OSError:
            pass
        try:
            os.close(master)
        except OSError:
            pass
        try:
            os.killpg(pid, signal.SIGHUP)
        except ProcessLookupError:
            pass
        deadline = time.monotonic() + 1.0
        while time.monotonic() < deadline:
            try:
                finished, _ = os.waitpid(pid, os.WNOHANG)
            except ChildProcessError:
                break
            if finished:
                break
            time.sleep(0.02)
        else:
            try:
                os.killpg(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            try:
                os.waitpid(pid, 0)
            except ChildProcessError:
                pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
