#!/usr/bin/env python3
"""Persist the Linux console-login account database on the data volume.

The system root filesystem is read-only. This boot-time helper keeps copies of
/etc/passwd, /etc/shadow and /etc/group on /var, merges the account created by
the web setup (or unattended first boot) from linux-login.tsv and bind-mounts
the persistent files over the read-only /etc files before logins start.

Only the username, display name and SHA-512 crypt verifier are read from
linux-login.tsv; plaintext passwords never reach this script.
"""

from __future__ import annotations

import os
import pwd
import shutil
import subprocess
from pathlib import Path
import re
import secrets
import shutil
import stat
import subprocess
import sys
import tempfile
import time

STATE = Path(os.environ.get("RUMAHL_LINUX_AUTH_STATE", "/var/lib/rumahl/linux-auth"))
ETC_LOWER = Path("/run/rumahl-etc-lower")
LOGIN_FILE = Path(os.environ.get("RUMAHL_LINUX_LOGIN_FILE", "/var/lib/rumahl/linux-login.tsv"))
ETC = Path(os.environ.get("RUMAHL_LINUX_AUTH_ETC", "/etc"))
USER_ROOT = Path(os.environ.get("RUMAHL_LINUX_USER_ROOT", "/var/user"))

USERNAME = re.compile(r"^[a-z0-9][a-z0-9._-]{0,31}$")
HASH = re.compile(r"^\$6\$[A-Za-z0-9./]{1,16}\$[A-Za-z0-9./]{86}$")
RESERVED = {
    "root", "daemon", "bin", "sys", "sync", "nobody", "www-data", "mail",
    "news", "uucp", "operator", "man", "postmaster", "sshd", "messagebus",
    "avahi", "iwd", "polkitd", "dbus", "nginx", "docker", "rumahl-platform",
    "rumahl-shell", "rumahl-runtime",
}
MIN_UID = 1000


def atomic_write(path: Path, text: str, mode: int) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary = tempfile.mkstemp(prefix=f".{path.name}.", dir=path.parent)
    temporary_path = Path(temporary)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as stream:
            stream.write(text)
            stream.flush()
            os.fsync(stream.fileno())
        if os.geteuid() == 0:
            os.chown(temporary_path, 0, 0)
        os.chmod(temporary_path, mode)
        os.replace(temporary_path, path)
    except BaseException:
        temporary_path.unlink(missing_ok=True)
        raise


def ensure_state_file(name: str, mode: int) -> Path:
    target = STATE / name
    if not target.is_file() or target.stat().st_size == 0:
        template = ETC / name
        data = template.read_text(encoding="utf-8") if template.is_file() else ""
        if not data.endswith("\n") and data:
            data += "\n"
        atomic_write(target, data, mode)
    else:
        if os.geteuid() == 0:
            os.chown(target, 0, 0)
        os.chmod(target, mode)
    return target


def load_login_records(path: Path) -> list[tuple[str, str, str, bool]]:
    if not path.is_file():
        return []
    records: list[tuple[str, str, str, bool]] = []
    for raw in path.read_text(encoding="utf-8").splitlines():
        if not raw.strip():
            continue
        parts = raw.split("\t")
        if len(parts) not in (3, 4):
            continue
        username, display, password_hash = parts[:3]
        active_raw = parts[3].strip().lower() if len(parts) == 4 else "1"
        if active_raw in ("1", "true", "yes"):
            active = True
        elif active_raw in ("0", "false", "no"):
            active = False
        else:
            raise ValueError("invalid Linux login active flag")
        username = username.strip().lower()
        display = "".join(
            " " if character == ":" or ord(character) < 32 else character
            for character in display.strip()
        ).strip()
        if not display:
            display = username
        if username in RESERVED or not USERNAME.fullmatch(username):
            raise ValueError("reserved or invalid Linux username")
        if not HASH.fullmatch(password_hash):
            raise ValueError("invalid Linux password verifier")
        records.append((username, display, password_hash, active))
    return records


def remove_account(lines: list[str], name: str) -> list[str]:
    return [line for line in lines if not line or line.split(":", 1)[0] != name]


def field_index(lines: list[str], name: str) -> int | None:
    for index, line in enumerate(lines):
        if line and line.split(":", 1)[0] == name:
            return index
    return None


def used_ids(lines: list[str], field: int) -> set[int]:
    values: set[int] = set()
    for line in lines:
        parts = line.split(":")
        if len(parts) > field:
            try:
                values.add(int(parts[field]))
            except ValueError:
                pass
    return values


def next_id(used: set[int]) -> int:
    value = MIN_UID
    while value in used:
        value += 1
    return value


def existing_home_ids(user_root: Path) -> set[int]:
    """Keep old home UIDs reserved even after an account was deleted."""
    values: set[int] = set()
    try:
        entries = user_root.iterdir()
    except OSError:
        return values
    for entry in entries:
        try:
            metadata = entry.lstat()
        except OSError:
            continue
        if stat.S_ISDIR(metadata.st_mode) and not stat.S_ISLNK(metadata.st_mode):
            values.add(metadata.st_uid)
    return values


def normalized_lines(path: Path) -> list[str]:
    text = path.read_text(encoding="utf-8")
    return text.splitlines()


def write_db(path: Path, lines: list[str], mode: int) -> None:
    atomic_write(path, "\n".join(lines) + ("\n" if lines else ""), mode)


def apply_home_acl(root: Path, uid: int) -> None:
    """Grant the owning Linux account and the platform service equal access.

    The home stays private to those two identities. POSIX ACLs keep ownership
    with the Linux user while allowing the unprivileged browser Files service
    to edit the same files, and default ACLs make files created later by either
    side accessible to both.
    """
    setfacl = shutil.which("setfacl") or "/usr/bin/setfacl"
    if not os.path.exists(setfacl):
        return
    try:
        platform_uid = pwd.getpwnam("rumahl-platform").pw_uid
    except KeyError:
        platform_uid = None
    entries = ["u::rwx"]
    if uid != 0:
        entries.append(f"u:{uid}:rwX")
    if platform_uid is not None and platform_uid != uid:
        entries.append(f"u:{platform_uid}:rwX")
    entries.extend(["g::---", "m::rwX", "o::---"])
    spec = ",".join(entries)
    completed = subprocess.run(
        [setfacl, "-R", "-m", spec, str(root)],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        check=False,
    )
    if completed.returncode != 0:
        print(
            f"rumahl-linux-auth: could not apply home ACL to {root} (setfacl exited {completed.returncode})",
            file=sys.stderr,
        )
    default_entries = ["u::rwx"]
    if uid != 0:
        default_entries.append(f"u:{uid}:rwx")
    if platform_uid is not None and platform_uid != uid:
        default_entries.append(f"u:{platform_uid}:rwx")
    default_entries.extend(["g::---", "m::rwx", "o::---"])
    default_spec = ",".join(default_entries)
    directories = [current for current, _, _ in os.walk(root, followlinks=False)]
    for offset in range(0, len(directories), 128):
        completed = subprocess.run(
            [setfacl, "-d", "-m", default_spec, *directories[offset:offset + 128]],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
        if completed.returncode != 0:
            print(
                f"rumahl-linux-auth: could not apply default home ACL to {root}",
                file=sys.stderr,
            )
            break


def chown_tree(root: Path, uid: int, gid: int) -> None:
    if os.geteuid() != 0:
        return
    try:
        metadata = root.lstat()
    except OSError:
        return
    if not stat.S_ISDIR(metadata.st_mode) or stat.S_ISLNK(metadata.st_mode):
        return
    for current, directories, files in os.walk(root, topdown=True, followlinks=False):
        current_path = Path(current)
        try:
            os.chown(current_path, uid, gid, follow_symlinks=False)
        except OSError:
            pass
        for name in directories + files:
            path = current_path / name
            try:
                os.chown(path, uid, gid, follow_symlinks=False)
            except OSError:
                pass
    apply_home_acl(root, uid)


def update_accounts(
    state: Path,
    login_file: Path,
    user_root: Path,
    managed_path: Path | None = None,
) -> list[tuple[str, int, int]]:
    records = load_login_records(login_file)
    passwd_path = state / "passwd"
    shadow_path = state / "shadow"
    group_path = state / "group"
    passwd = normalized_lines(passwd_path)
    shadow = normalized_lines(shadow_path)
    groups = normalized_lines(group_path)
    managed: list[tuple[str, int, int]] = []
    today = str(int(time.time() // 86400))

    if managed_path is None:
        managed_path = state / "managed-users"
    previous_managed: set[str] = set()
    if managed_path.is_file():
        previous_managed = {
            line.strip().lower()
            for line in managed_path.read_text(encoding="utf-8").splitlines()
            if line.strip()
        }
    current_managed = {record[0] for record in records}
    for username in sorted(previous_managed - current_managed):
        passwd = remove_account(passwd, username)
        shadow = remove_account(shadow, username)
        groups = remove_account(groups, username)

    home_ids = existing_home_ids(user_root)
    for username, display, password_hash, active in records:
        existing_passwd = field_index(passwd, username)
        used_uids = used_ids(passwd, 2) | home_ids
        used_gids = used_ids(groups, 2)
        uid: int
        if existing_passwd is not None:
            fields = passwd[existing_passwd].split(":")
            if len(fields) < 7 or fields[5] != f"/user/{username}":
                raise ValueError("reserved Linux user name")
            try:
                uid = int(fields[2])
            except ValueError as error:
                raise ValueError("invalid existing Linux uid") from error
            if uid < MIN_UID:
                raise ValueError("reserved Linux user id")
        else:
            uid = next_id(used_uids)

        existing_group = field_index(groups, username)
        gid: int
        if existing_group is not None:
            fields = groups[existing_group].split(":")
            if len(fields) < 3:
                raise ValueError("invalid existing Linux group")
            try:
                gid = int(fields[2])
            except ValueError as error:
                raise ValueError("invalid existing Linux gid") from error
            if gid < MIN_UID:
                raise ValueError("reserved Linux group id")
        elif uid not in used_gids:
            gid = uid
        else:
            gid = next_id(used_gids)

        passwd_line = f"{username}:x:{uid}:{gid}:{display}:/user/{username}:/bin/sh"
        if existing_passwd is None:
            passwd.append(passwd_line)
        else:
            passwd[existing_passwd] = passwd_line

        verifier = password_hash if active else f"!{password_hash}"
        shadow_line = f"{username}:{verifier}:{today}:0:99999:7:::"
        existing_shadow = field_index(shadow, username)
        if existing_shadow is None:
            shadow.append(shadow_line)
        else:
            fields = shadow[existing_shadow].split(":")
            while len(fields) < 9:
                fields.append("")
            fields[1] = verifier
            if not fields[2]:
                fields[2] = today
            shadow[existing_shadow] = ":".join(fields[:9])

        group_line = f"{username}:x:{gid}:"
        if existing_group is None:
            groups.append(group_line)
        else:
            fields = groups[existing_group].split(":")
            members = fields[3] if len(fields) > 3 else ""
            groups[existing_group] = f"{username}:x:{gid}:{members}"

        managed.append((username, uid, gid))

    write_db(passwd_path, passwd, 0o644)
    write_db(shadow_path, shadow, 0o600)
    write_db(group_path, groups, 0o644)
    atomic_write(
        managed_path,
        "\n".join(sorted(current_managed)) + ("\n" if current_managed else ""),
        0o600,
    )
    for username, uid, gid in managed:
        chown_tree(user_root / username, uid, gid)
    return managed


def mount_targets() -> set[str]:
    targets: set[str] = set()
    try:
        mountinfo = Path("/proc/self/mountinfo").read_text(encoding="utf-8")
    except OSError:
        return targets
    for line in mountinfo.splitlines():
        fields = line.split()
        if len(fields) > 4:
            targets.add(fields[4])
    return targets


def mount_entries() -> list[tuple[str, str, str]]:
    entries: list[tuple[str, str, str]] = []
    try:
        mountinfo = Path("/proc/self/mountinfo").read_text(encoding="utf-8")
    except OSError:
        return entries
    for line in mountinfo.splitlines():
        left, separator, right = line.partition(" - ")
        if not separator:
            continue
        fields = left.split()
        tail = right.split()
        if len(fields) > 4 and len(tail) > 2:
            entries.append((fields[4], tail[0], tail[2]))
    return entries


def overlay_active(etc: Path, store: Path) -> bool:
    wanted = f"upperdir={store}"
    return any(
        mountpoint == str(etc) and fstype == "overlay" and wanted in options
        for mountpoint, fstype, options in mount_entries()
    )


def valid_machine_id(value: str) -> bool:
    clean = value.strip().lower()
    return len(clean) == 32 and all(character in "0123456789abcdef" for character in clean)


def persist_machine_id(state: Path, etc: Path) -> None:
    """Keep one stable machine identity inside the persistent /etc overlay.

    Early-boot udev and networkd derive persistent network identities from
    /etc/machine-id. The read-only rootfs ships it empty, so the overlay store
    owns the real value (and mirrors it to the network state directory) before
    the overlay is mounted. An existing value always wins so a reboot or setup
    restart cannot change the device identity.
    """
    store = state / "etc"
    host = Path("/var/lib/rumahl-host/machine-id")
    store.mkdir(parents=True, exist_ok=True)
    value = ""
    for candidate in (store / "machine-id", host, Path("/run/machine-id"), etc / "machine-id"):
        try:
            raw = candidate.read_text(encoding="utf-8")
        except OSError:
            continue
        if valid_machine_id(raw):
            value = raw.strip().lower()
            break
    if not value:
        value = secrets.token_hex(16)
    for target in (store / "machine-id", host):
        try:
            existing = target.read_text(encoding="utf-8") if target.is_file() else ""
        except OSError:
            existing = ""
        if valid_machine_id(existing) and existing.strip().lower() == value:
            continue
        try:
            if target == host:
                target.parent.mkdir(parents=True, exist_ok=True)
                try:
                    os.chmod(target.parent, 0o755)
                except OSError:
                    pass
            atomic_write(target, value + "\n", 0o444)
        except OSError:
            pass


def mount_overlay(state: Path, etc: Path) -> bool:
    """Make /etc writable through a persistent overlay on the data volume.

    Buildroot's system partition stays read-only, but Linux tools such as
    passwd must be able to update /etc/passwd, /etc/shadow and /etc/group
    atomically. An overlayfs upper directory under /var gives Linux and rumahl
    OS one shared, persistent account database instead of a black box.
    """
    if os.geteuid() != 0:
        return False
    store = state / "etc"
    work = state / "etc-work"
    lower = ETC_LOWER
    store.mkdir(parents=True, exist_ok=True)
    # Overlayfs uses the upper directory's mode for the merged root. Keep the
    # merged /etc traversable (0755) so unprivileged services can read
    # configuration files; the store itself stays protected by STATE (0700).
    os.chmod(store, 0o755)
    persist_machine_id(state, etc)
    if overlay_active(etc, store):
        os.chmod(etc, 0o755)
        return True
    # Carry accounts forward from the old per-file layout on first boot.
    if not (store / "passwd").exists():
        for name in ("passwd", "shadow", "group", "gshadow"):
            legacy = state / name
            if legacy.is_file():
                shutil.copy2(legacy, store / name)
                os.chown(store / name, 0, 0)
                os.chmod(store / name, 0o600 if name in ("shadow", "gshadow") else 0o644)
    # Seed the base account files from the read-only image on a fresh device.
    for name, mode in (("passwd", 0o644), ("shadow", 0o600), ("group", 0o644)):
        target = store / name
        source = etc / name
        if not target.is_file() and source.is_file():
            shutil.copy2(source, target)
            os.chown(target, 0, 0)
            os.chmod(target, mode)
    if (etc / "gshadow").is_file() and not (store / "gshadow").is_file():
        shutil.copy2(etc / "gshadow", store / "gshadow")
        os.chown(store / "gshadow", 0, 0)
        os.chmod(store / "gshadow", 0o600)
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(mode=0o700, parents=True)
    lower.mkdir(parents=True, exist_ok=True)
    mount = shutil.which("mount") or "/bin/mount"
    if not any(mountpoint == str(lower) for mountpoint, _, _ in mount_entries()):
        completed = subprocess.run(
            [mount, "--bind", str(etc), str(lower)],
            check=False,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        if completed.returncode != 0:
            raise RuntimeError(f"could not prepare /etc lower mount: {completed.stderr.strip()}")
    completed = subprocess.run(
        [
            mount,
            "-t",
            "overlay",
            "overlay",
            "-o",
            f"lowerdir={lower},upperdir={store},workdir={work}",
            str(etc),
        ],
        check=False,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
        text=True,
    )
    if completed.returncode != 0:
        raise RuntimeError(f"could not mount /etc overlay: {completed.stderr.strip()}")
    os.chmod(etc, 0o755)
    return True


def main() -> int:
    os.umask(0o077)
    STATE.mkdir(parents=True, exist_ok=True)
    if os.geteuid() == 0:
        os.chown(STATE, 0, 0)
    os.chmod(STATE, 0o700)

    try:
        if os.geteuid() == 0:
            mount_overlay(STATE, ETC)
            account_dir = ETC
        else:
            account_dir = STATE
        accounts = update_accounts(
            account_dir,
            LOGIN_FILE,
            USER_ROOT,
            managed_path=STATE / "managed-users",
        )
    except (OSError, ValueError, RuntimeError) as error:
        print(f"rumahl-linux-auth: {error}", file=sys.stderr)
        return 1
    print(f"rumahl-linux-auth: {len(accounts)} Linux login account(s) ready")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
