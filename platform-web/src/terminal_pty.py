"""Bridge a real PTY to framed stdin and raw stdout."""
import errno
import fcntl
import os
import pty
import select
import shutil
import signal
import socket
import struct
import sys
import tempfile
import termios

try:
    RUMAHL_CLI_SOURCE
except NameError:
    RUMAHL_CLI_SOURCE = ""


def safe_label(value, fallback):
    if value and len(value) <= 64 and all(
        (character.isascii() and character.isalnum()) or character in "._-"
        for character in value
    ):
        return value
    return fallback


def cli_directory():
    preferred = os.environ.get("RUMAHL_CLI_ROOT", "").strip()
    candidates = []
    if preferred and os.path.isdir(preferred) and os.access(preferred, os.W_OK):
        candidates.append((preferred, "session-"))
    candidates.append((None, "rumahl-cli-"))
    home = os.environ.get("HOME", "")
    if home and os.path.isdir(home) and os.access(home, os.W_OK):
        candidates.append((home, ".rumahl-cli-"))
    directory = None
    for base, prefix in candidates:
        try:
            flags = os.statvfs(base or tempfile.gettempdir()).f_flag
            if flags & getattr(os, "ST_NOEXEC", 0):
                continue
            directory = tempfile.mkdtemp(prefix=prefix, dir=base)
            break
        except OSError:
            continue
    if directory is None:
        directory = tempfile.mkdtemp(prefix="rumahl-cli-", dir=preferred or None)
    if not RUMAHL_CLI_SOURCE:
        return directory
    executable = os.path.join(directory, "rumahl")
    with open(executable, "w", encoding="utf-8", newline="\n") as handle:
        handle.write("#!/usr/bin/python3\n")
        handle.write(RUMAHL_CLI_SOURCE)
    os.chmod(executable, 0o755)
    for alias in ("rml", "rsh"):
        os.symlink("rumahl", os.path.join(directory, alias))
    return directory


account = safe_label(os.environ.get("RUMAHL_USER", "").strip(), "rumahl")
machine = safe_label(
    os.environ.get("RUMAHL_MACHINE", "").strip() or socket.gethostname(),
    "rumahl",
)
bin_directory = cli_directory()
child_environment = dict(os.environ)
child_environment["RUMAHL_USER"] = account
child_environment["RUMAHL_MACHINE"] = machine
child_environment["RUMAHL_SHELL"] = "bash"
child_environment.setdefault("RUMAHL_OS_VERSION", "1.0")
child_environment["COLORTERM"] = "truecolor"
child_environment["TERM"] = "xterm-256color"
child_environment["CLICOLOR"] = "1"
child_environment["TERM_PROGRAM"] = "rumahl-terminal"
child_environment.setdefault(
    "LS_COLORS",
    "di=1;34:ln=1;36:so=1;35:pi=33:ex=1;32:bd=1;33:cd=1;33:*.tar=1;31:*.gz=1;31:*.zip=1;31:*.png=1;35:*.jpg=1;35:",
)
child_environment["PATH"] = (
    bin_directory
    + os.pathsep
    + child_environment.get("PATH", "/usr/local/bin:/usr/bin:/bin")
)
child_environment["PS1"] = (
    f"\\[\\033[1;32m\\]{account}@{machine}\\[\\033[0m\\]:"
    "\\[\\033[1;34m\\]\\w\\[\\033[0m\\]\\$ "
)

pid, master = pty.fork()
if pid == 0:
    try:
        os.chdir(os.environ.get("HOME") or "/tmp")
    except OSError:
        # The service account home may not exist on a minimal appliance image;
        # never let the shell child die before it can start.
        try:
            os.chdir("/tmp")
        except OSError:
            os.chdir("/")
    shell = "/bin/bash"
    if os.access(shell, os.X_OK):
        os.execve(shell, ["bash", "--noprofile", "--norc", "-i"], child_environment)
    if RUMAHL_CLI_SOURCE:
        # Minimal rumahl OS images may not ship Bash. Rumahl Shell provides the
        # same prompt and its own built-in commands instead of relying on them.
        os.execve(
            "/usr/bin/python3",
            ["/usr/bin/python3", os.path.join(bin_directory, "rsh")],
            child_environment,
        )
    os.execve("/bin/sh", ["/bin/sh", "-i"], child_environment)

pending = bytearray()
outgoing = bytearray()
os.set_blocking(master, False)
try:
    while True:
        inputs = [master, 0] if len(outgoing) < 131072 else [master]
        ready, writable, _ = select.select(inputs, [master] if outgoing else [], [])
        if writable:
            try:
                del outgoing[:os.write(master, outgoing)]
            except BlockingIOError:
                pass
            except OSError as error:
                if error.errno == errno.EIO:
                    break
                raise
        if master in ready:
            try:
                data = os.read(master, 16384)
            except BlockingIOError:
                continue
            except OSError as error:
                if error.errno == errno.EIO:
                    break
                raise
            if not data:
                break
            sys.stdout.buffer.write(data)
            sys.stdout.buffer.flush()
        if 0 in ready:
            data = os.read(0, 16384)
            if not data:
                break
            pending.extend(data)
            while len(pending) >= 5:
                kind, length = struct.unpack_from(">BI", pending)
                if length > 65536:
                    raise ValueError("terminal frame too large")
                if len(pending) < length + 5:
                    break
                payload = bytes(pending[5:5 + length])
                del pending[:5 + length]
                if kind == 1 and length == 4:
                    rows, cols = struct.unpack(">HH", payload)
                    fcntl.ioctl(master, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
                elif kind == 0:
                    outgoing.extend(payload)
finally:
    try:
        os.killpg(pid, signal.SIGHUP)
    except ProcessLookupError:
        pass
    os.close(master)
    shutil.rmtree(bin_directory, ignore_errors=True)
