#!/usr/bin/env python3
"""Privileged RRE broker. No paths or commands are accepted from browser clients."""
import base64
import hashlib
import fcntl
import hmac
import json
import os
from pathlib import Path, PurePosixPath
import pwd
import re
import shutil
import socket
import socketserver
import sqlite3
from contextlib import closing
import stat
import struct
import sys
import subprocess
import tarfile
import tempfile
import threading
import time
import uuid

ROOTS = {
    'state': Path('/var/lib/rumahl'), 'user': Path('/user'), 'apps': Path('/apps'),
    'docker': Path('/var/lib/docker'), 'images': Path('/var/lib/rumahl-runtime-images'),
}
STORE = Path('/var/lib/rumahl-recovery')
CONFIG = Path('/etc/rumahl/recovery.json')
AUTH_FILE = Path(os.environ.get('RUMAHL_RECOVERY_AUTH_FILE', '/var/lib/rumahl/recovery-auth.json'))
UNITS = ['rumahl-platform.service', 'rumahl-shell.service', 'rumahl-runtime-supervisor.service', 'docker.service', 'docker.socket']
CORE_SERVICES = {'platform', 'renderer', 'apps'}
SERVICE_UNITS = {
    'renderer': ['rumahl-shell.service'],
    'apps': ['rumahl-runtime-supervisor.service'],
    'docker': ['docker.socket', 'docker.service'],
    'network': ['systemd-networkd.service', 'iwd.service'],
    'platform': ['rumahl-platform.service'],
}
SYSTEMCTL = shutil.which('systemctl') or '/usr/bin/systemctl'
ID = re.compile(r'[0-9a-f]{32}')
LOCK = threading.Lock()
MAX_SETTINGS_BYTES = 256 * 1024


def command(args, timeout=300):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout).stdout


def verify_rre_token(token):
    """Validate the independent recovery-session cookie token issued by the
    platform gateway. The shared session secret lives in the dedicated recovery auth
    file on the persistent data volume, outside the account store."""
    if not isinstance(token, str) or not 0 < len(token) <= 256:
        return False
    try:
        raw = AUTH_FILE.read_bytes()
        if len(raw) > 8192:
            return False
        document = json.loads(raw)
        if not isinstance(document, dict) or document.get('version') != 1:
            return False
        encoded_secret = document.get('sessionSecret')
        if not isinstance(encoded_secret, str) or not encoded_secret:
            return False
        secret = base64.urlsafe_b64decode(encoded_secret + '=' * (-len(encoded_secret) % 4))
        parts = token.split('.')
        if len(parts) != 4 or parts[0] != 'v1':
            return False
        expires_at = int(parts[1])
        now = int(time.time())
        if expires_at <= now or expires_at > now + 12 * 3600 + 60:
            return False
        if not parts[2] or len(parts[2]) > 64:
            return False
        payload = '.'.join(parts[:3]).encode('utf-8')
        expected = hmac.new(secret, payload, hashlib.sha256).digest()
        encoded_signature = parts[3]
        provided = base64.urlsafe_b64decode(encoded_signature + '=' * (-len(encoded_signature) % 4))
        return hmac.compare_digest(expected, provided)
    except Exception:
        return False


def unit_loaded(unit):
    try:
        output = subprocess.run(
            [SYSTEMCTL, 'show', '--property=LoadState', '--value', unit],
            check=False, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=5,
        ).stdout.decode().strip()
        return output == 'loaded'
    except Exception:
        return False


def unit_active_state(unit):
    try:
        return subprocess.run(
            [SYSTEMCTL, 'show', '--property=ActiveState', '--value', unit],
            check=False, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=5,
        ).stdout.decode().strip()
    except Exception:
        return 'unknown'


def service_state(service):
    states = []
    for unit in SERVICE_UNITS.get(service, []):
        if not unit_loaded(unit):
            continue
        active = unit_active_state(unit)
        if active in ('active', 'reloading'):
            states.append('running')
        elif active in ('failed', 'deactivating'):
            states.append('failed')
        elif active in ('inactive', 'dead'):
            states.append('stopped')
        else:
            states.append('unknown')
    if 'failed' in states:
        return 'failed'
    if 'running' in states:
        return 'running'
    if 'stopped' in states:
        return 'stopped'
    return 'unknown' if 'unknown' in states else 'stopped'


def service_units(service):
    return list(SERVICE_UNITS.get(service, []))


def atomic_write(path, data, mode=0o600, owner=None):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(data)
            stream.flush()
            if owner is not None:
                os.fchown(stream.fileno(), owner.st_uid, owner.st_gid)
            os.fchmod(stream.fileno(), mode)
            os.fsync(stream.fileno())
            os.replace(temporary, path)
        except BaseException:
            temporary.unlink(missing_ok=True)
            raise
    descriptor = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(descriptor)
    finally:
        os.close(descriptor)


def atomic_json(path, value):
    atomic_write(path, json.dumps(value).encode('utf-8'))


def write_lifecycle(intent):
    """Record why writers are being stopped so the platform can tell every
    client whether the whole system restarts or powers off."""
    atomic_write(ROOTS['state'] / 'lifecycle', intent.encode('utf-8'), mode=0o644)
    if intent in ('restarting', 'shutting-down'):
        try:
            directory = Path('/run/nginx')
            if directory.is_dir():
                atomic_write(
                    directory / 'rumahl-lifecycle.json',
                    json.dumps({'state': intent}).encode('utf-8') + b'\n',
                    mode=0o644,
                )
        except OSError:
            pass


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def binding():
    # Same appliance and binary only: TPM keys and schema migrations are not portable.
    result = {name: digest(Path(path)) for name, path in {
        'device': '/etc/machine-id', 'binary': '/usr/bin/rumahl-platform-service',
        'configuration': '/etc/rumahl/platform.env',
    }.items()}
    # An external TPM sealed object must still be the same after restoration.
    for line in Path('/etc/rumahl/platform.env').read_text().splitlines():
        if line.startswith('RUMAHL_SECRET_KEY_OBJECT='):
            value = line.split('=', 1)[1].strip().strip('\"').strip("'")
            if value:
                result['sealedKey'] = digest(Path(value))
    return result


def check_submounts(root):
    prefix = str(root.resolve()) + '/'
    for line in Path('/proc/self/mountinfo').read_text().splitlines():
        fields = line.split()
        mount = re.sub(r'\\([0-7]{3})', lambda match: chr(int(match[1], 8)), fields[4])
        if mount.startswith(prefix):
            raise ValueError('nested mounts require separate backup support')


def snapshot_path(identifier):
    if not isinstance(identifier, str) or not ID.fullmatch(identifier):
        raise ValueError('invalid backup ID')
    result = STORE / 'backups' / identifier
    if result.is_symlink() or not result.is_dir():
        raise ValueError('backup unavailable')
    return result


def check_archive(path):
    """Reject traversal, special files and link-parent writes before any extraction."""
    with tarfile.open(path, 'r:') as archive:
        members = archive.getmembers()
        links = set()
        seen = set()
        for member in members:
            name = PurePosixPath(member.name)
            if name.is_absolute() or '..' in name.parts or any(part in ('.rre-stage', '.rre-previous') for part in name.parts) or str(name) in seen:
                raise ValueError('unsafe archive path')
            seen.add(str(name))
            whiteout = path.name == 'docker.tar' and member.ischr() and member.devmajor == 0 and member.devminor == 0
            if not (member.isfile() or member.isdir() or member.issym() or member.islnk() or whiteout):
                raise ValueError('unsupported archive entry')
            if member.issym() or member.islnk():
                target = PurePosixPath(member.linkname)
                # Absolute symlinks are legitimate in installed images, but no archive
                # member may write through a link. Hard links must stay in the archive.
                if member.islnk() and (target.is_absolute() or '..' in target.parts):
                    raise ValueError('unsafe hard link')
                links.add(str(name))
        for member in members:
            if any(str(parent) in links for parent in PurePosixPath(member.name).parents):
                raise ValueError('archive writes through link')


def verify(identifier, current_binding):
    directory = snapshot_path(identifier)
    manifest = json.loads((directory / 'manifest.json').read_text())
    if manifest.get('version') != 1 or manifest.get('binding') != current_binding:
        raise ValueError('backup belongs to a different device, configuration or build')
    if set(manifest.get('volumes', {})) != set(ROOTS):
        raise ValueError('incomplete backup')
    for name, expected in manifest['volumes'].items():
        archive = directory / f'{name}.tar'
        if archive.is_symlink() or not archive.is_file() or digest(archive) != expected:
            raise ValueError('backup checksum mismatch')
        check_archive(archive)
    return directory, manifest


def create_snapshot(current_binding):
    identifier = uuid.uuid4().hex
    parent = STORE / 'backups'
    parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    directory = parent / (identifier + '.partial')
    directory.mkdir(mode=0o700)
    manifest = {'version': 1, 'id': identifier, 'at': int(time.time()), 'binding': current_binding, 'volumes': {}}
    for name, root in ROOTS.items():
        if root.is_symlink() or not root.is_dir():
            raise ValueError(f'required volume unavailable: {name}')
        check_submounts(root)
        archive = directory / f'{name}.tar'
        command(['/bin/tar', '--create', '--file', str(archive), '--xattrs', '--xattrs-include=*', '--acls', '--numeric-owner', '--sparse', '--one-file-system', '--directory', str(root), '.'], timeout=86400)
        check_archive(archive)
        manifest['volumes'][name] = digest(archive)
        with archive.open('rb') as stream:
            os.fsync(stream.fileno())
    atomic_json(directory / 'manifest.json', manifest)
    os.rename(directory, parent / identifier)
    os.sync()
    return identifier


def invalidate_sessions(state):
    # Token and account tables currently share accounts.sqlite. Other databases
    # are inspected too so moving the token store cannot silently resurrect tokens.
    tables = ['session_credential', 'account_session', 'oidc_access_token', 'oidc_refresh_spent', 'oidc_token_family', 'oidc_authorization_code', 'oidc_authorization_transaction']
    if not all((state / name).is_file() for name in ['accounts.sqlite', 'platform.sqlite']):
        raise ValueError('required state database missing')
    for path in state.glob('*.sqlite'):
        if not path.is_file() or path.is_symlink():
            raise ValueError('required state database missing')
        with closing(sqlite3.connect(path)) as connection:
            if connection.execute('PRAGMA integrity_check').fetchone()[0] != 'ok':
                raise ValueError('database integrity check failed')
            existing = {row[0] for row in connection.execute("SELECT name FROM sqlite_master WHERE type='table'")}
            for table in tables:
                if table in existing:
                    connection.execute(f'DELETE FROM {table}')
            connection.commit()
            connection.execute('PRAGMA wal_checkpoint(TRUNCATE)')


def restore_snapshot(identifier, current_binding):
    directory, _ = verify(identifier, current_binding)
    # Stage on each destination filesystem. Original volume contents remain intact
    # until every archive has extracted and state integrity has been checked.
    atomic_json(STORE / 'restore-pending.json', {'backupId': identifier, 'at': int(time.time())})
    stages = {}
    for name, root in ROOTS.items():
        if not root.is_dir() or root.is_symlink():
            raise ValueError('destination volume unavailable')
        stage = root / '.rre-stage'
        if stage.exists() or stage.is_symlink():
            raise ValueError('unfinished staging directory')
        stage.mkdir(mode=0o700)
        command(['/bin/tar', '--extract', '--file', str(directory / f'{name}.tar'), '--xattrs', '--xattrs-include=*', '--acls', '--numeric-owner', '--same-owner', '--directory', str(stage)], timeout=86400)
        stages[name] = stage
    invalidate_sessions(stages['state'])
    write_mode(stages['state'], True, restoring=True)
    # Pending marker gates all writers across reboot. Never restart after a partial
    # replacement. The pre-restore snapshot and old data remain for operator recovery.
    atomic_json(STORE / 'restore-pending.json', {'backupId': identifier, 'at': int(time.time())})
    for name, root in ROOTS.items():
        previous = root / '.rre-previous'
        if previous.exists() or previous.is_symlink():
            raise ValueError('previous restore needs operator review')
        previous.mkdir(mode=0o700)
        for child in list(root.iterdir()):
            if child.name not in ('.rre-stage', '.rre-previous'):
                os.rename(child, previous / child.name)
        for child in list(stages[name].iterdir()):
            os.rename(child, root / child.name)
        stages[name].rmdir()
    os.sync()
    # A complete pre-restore snapshot is retained outside these volumes.
    for root in ROOTS.values():
        shutil.rmtree(root / '.rre-previous')
    atomic_json(STORE / 'last-restore.json', {'backupId': identifier, 'at': int(time.time())})
    atomic_json(STORE / 'safe-mode', {'enabled': True})
    (STORE / 'restore-pending.json').unlink()
    os.sync()


def write_mode(directory, safe, restoring=False):
    """Keep quarantine across reboots and restores while writers are stopped."""
    path = directory / 'recovery-settings.json'
    try:
        descriptor = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
    except FileNotFoundError:
        previous = {}
    else:
        with os.fdopen(descriptor, 'rb') as stream:
            if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
                raise ValueError('invalid recovery settings file')
            raw = stream.read(MAX_SETTINGS_BYTES + 1)
        if len(raw) > MAX_SETTINGS_BYTES:
            raise ValueError('recovery settings too large')
        previous = json.loads(raw.decode('utf-8'))
        if (not isinstance(previous, dict)
                or set(previous) - {'safeMode', 'autoRepair', 'disabledApps'}
                or type(previous.get('safeMode', False)) is not bool
                or type(previous.get('autoRepair', False)) is not bool
                or not isinstance(previous.get('disabledApps', []), list)
                or not all(isinstance(app, str) for app in previous.get('disabledApps', []))):
            raise ValueError('invalid recovery settings')
    previous['safeMode'] = safe
    previous['autoRepair'] = not restoring and previous.get('autoRepair', False)
    data = json.dumps(previous, ensure_ascii=False, separators=(',', ':')).encode('utf-8')
    if len(data) > MAX_SETTINGS_BYTES:
        raise ValueError('recovery settings too large')
    atomic_write(path, data, owner=ROOTS['state'].stat())


def persist_mode(safe):
    try:
        write_mode(ROOTS['state'], safe)
    except (ValueError, RecursionError):
        # The gateway treats damaged settings as safe mode. Keep the original
        # file for recovery and permit only an explicit protected reboot.
        if not safe:
            raise
    marker = STORE / 'safe-mode'
    if safe:
        atomic_json(marker, {'enabled': True})
    else:
        marker.unlink(missing_ok=True)
    os.sync()


def stop_writers():
    # Stop activation first, then all containers, then the engine and its socket.
    loaded = [unit for unit in UNITS if subprocess.run(['/usr/bin/systemctl', 'show', '--property=LoadState', '--value', unit], check=False, stdout=subprocess.PIPE, stderr=subprocess.PIPE).stdout.strip() == b'loaded']
    front = [unit for unit in loaded if unit in UNITS[:3]]
    if front:
        command(['/usr/bin/systemctl', 'stop', *front])
    docker_active = subprocess.run(['/usr/bin/systemctl', 'is-active', '--quiet', 'docker.service'], check=False).returncode == 0
    running = command(['/usr/bin/docker', 'ps', '--quiet']).decode().split() if docker_active else []
    for container in running:
        if not re.fullmatch(r'[0-9a-f]+', container):
            raise ValueError('invalid container ID')
        command(['/usr/bin/docker', 'stop', '--time', '30', container])
    engine = [unit for unit in loaded if unit in UNITS[3:]]
    if engine:
        command(['/usr/bin/systemctl', 'stop', *engine])
    os.sync()


def mounted_devices():
    """Block devices currently mounted, mapped to their mount points."""
    result = {}
    for line in Path('/proc/self/mountinfo').read_text().splitlines():
        fields = line.split()
        if len(fields) < 5:
            continue
        device = fields[2]
        mount = re.sub(r'\\([0-7]{3})', lambda match: chr(int(match[1], 8)), fields[4])
        if device.startswith('/dev/'):
            result.setdefault(device, []).append(mount)
    return result


def swapped_devices():
    """Block devices currently used as swap."""
    result = set()
    try:
        lines = Path('/proc/swaps').read_text().splitlines()
    except OSError:
        return result
    for line in lines[1:]:
        fields = line.split()
        if fields and fields[0].startswith('/dev/'):
            result.add(fields[0])
    return result


def block_devices():
    """Leaf block devices from sysfs, excluding loop/ram/zram devices and whole
    disks that only carry partitions. Works without util-linux lsblk."""
    root = Path('/sys/class/block')
    if not root.is_dir():
        return []
    result = []
    for entry in sorted(root.iterdir()):
        name = entry.name
        if name.startswith(('loop', 'ram', 'zram', 'fd')):
            continue
        try:
            children = list(entry.iterdir())
        except OSError:
            continue
        # Whole disks with partition children are not filesystem containers
        # themselves; check each partition instead.
        if any(child.is_dir() and (child / 'partition').exists() for child in children):
            continue
        device = Path('/dev') / name
        if device.exists() or (entry / 'partition').exists() or (entry / 'dev').exists():
            result.append(str(device))
    return result


def fsck_command():
    for candidate in (
        '/sbin/fsck.ext4', '/usr/sbin/fsck.ext4',
        '/sbin/e2fsck', '/usr/sbin/e2fsck',
        '/sbin/fsck', '/usr/sbin/fsck',
    ):
        if os.path.isfile(candidate) and os.access(candidate, os.X_OK):
            return candidate
    return shutil.which('fsck.ext4') or shutil.which('e2fsck') or shutil.which('fsck')


def fsck_report(repair=False):
    """Filesystem check (or explicit in-place repair when requested for
    unmounted devices). Mounted or busy filesystems are reported as needing a
    maintenance reboot rather than being modified live."""
    mounted = mounted_devices()
    swapped = swapped_devices()
    devices = sorted(set(mounted) | swapped | set(block_devices()))
    tool = fsck_command()
    results = []
    for device in devices:
        mounts = mounted.get(device, [])
        if device in swapped:
            results.append({'device': device, 'state': 'mounted', 'ok': None, 'detail': 'swap'})
            continue
        if mounts and any(mount not in ('none', '') for mount in mounts):
            results.append({'device': device, 'state': 'mounted', 'ok': None, 'detail': ', '.join(sorted(set(mounts)))})
            continue
        if not tool:
            results.append({'device': device, 'state': 'unavailable', 'ok': None, 'detail': None})
            continue
        try:
            output = command([tool, '-y' if repair else '-n', '-f', device], timeout=1800)
            results.append({'device': device, 'state': 'checked', 'ok': True, 'detail': output.decode(errors='replace')[-2000:]})
        except subprocess.CalledProcessError as error:
            detail = (error.stdout or error.stderr or b'').decode(errors='replace')[-2000:]
            results.append({'device': device, 'state': 'checked', 'ok': False, 'detail': detail})
        except Exception:
            results.append({'device': device, 'state': 'unavailable', 'ok': None, 'detail': None})
    return results


def newest_backup(current_binding):
    parent = STORE / 'backups'
    newest = None
    if parent.exists():
        for directory in parent.iterdir():
            if not ID.fullmatch(directory.name) or directory.is_symlink():
                continue
            try:
                manifest = json.loads((directory / 'manifest.json').read_text())
            except (OSError, ValueError, KeyError):
                continue
            if manifest.get('binding') != current_binding:
                continue
            if newest is None or manifest['at'] > newest[1]:
                newest = (directory.name, manifest['at'])
    return newest[0] if newest else None


def prune_backups(keep):
    parent = STORE / 'backups'
    if not parent.exists():
        return
    entries = []
    for directory in parent.iterdir():
        if not ID.fullmatch(directory.name) or directory.is_symlink():
            continue
        try:
            entries.append((json.loads((directory / 'manifest.json').read_text())['at'], directory))
        except (OSError, ValueError, KeyError):
            continue
    entries.sort(key=lambda item: item[0], reverse=True)
    for _, directory in entries[max(0, keep):]:
        shutil.rmtree(directory, ignore_errors=True)


def reset_volumes():
    """Erase user content from every managed volume, keeping the recovery store
    (outside these roots) and the volume directories themselves."""
    for root in ROOTS.values():
        if root.is_symlink() or not root.is_dir():
            raise ValueError('volume unavailable')
        for child in list(root.iterdir()):
            if child.name in ('.rre-stage', '.rre-previous'):
                continue
            if child.is_dir() and not child.is_symlink():
                shutil.rmtree(child)
            else:
                child.unlink()


def load_schedule():
    try:
        with (STORE / 'schedule.json').open('rb') as stream:
            data = stream.read(4097)
        if len(data) > 4096:
            raise ValueError('schedule too large')
        config = json.loads(data)
        if (not isinstance(config, dict) or type(config.get('enabled')) is not bool
                or type(config.get('intervalHours')) is not int or not 1 <= config['intervalHours'] <= 720
                or type(config.get('keep')) is not int or not 1 <= config['keep'] <= 30
                or type(config.get('lastRun', 0)) is not int or config.get('lastRun', 0) < 0):
            raise ValueError('invalid schedule')
        return config
    except (OSError, ValueError, RecursionError):
        return {'enabled': False, 'intervalHours': 24, 'keep': 3, 'lastRun': 0}


def save_schedule(value):
    atomic_json(STORE / 'schedule.json', value)


def scheduler_loop():
    """Create automatic backups when due. Runs as a daemon inside the broker."""
    last_attempt = 0
    while True:
        time.sleep(60)
        config = load_schedule()
        if not config.get('enabled'):
            continue
        if time.time() < max(last_attempt, config.get('lastRun', 0)) + config['intervalHours'] * 3600:
            continue
        if (STORE / 'restore-pending.json').exists() or LOCK.locked():
            continue
        if not LOCK.acquire(blocking=False):
            continue
        job({'action': 'backup'})
        last_attempt = int(time.time())
        if load_schedule() != config:
            # An operator may have changed the schedule while the job ran.
            continue
        config['lastRun'] = last_attempt
        try:
            save_schedule(config)
        except OSError:
            print('Failed to persist backup schedule', file=sys.stderr)


def job(request):
    """Always release the maintenance slot, even if status storage fails."""
    try:
        run_job(request)
    except OSError:
        print('Failed to persist maintenance status', file=sys.stderr)
    finally:
        LOCK.release()


def run_job(request):
    status = {'action': request['action'], 'state': 'running', 'at': int(time.time())}
    atomic_json(STORE / 'job.json', status)
    stopped = False
    active = []
    try:
        action = request['action']
        if action == 'fsck':
            # Read-only: no writers are stopped.
            status['report'] = fsck_report()
            status['state'] = 'complete'
            atomic_json(STORE / 'job.json', status)
            return
        if action == 'fsck-repair':
            status['report'] = fsck_report(repair=True)
            status['state'] = 'complete'
            atomic_json(STORE / 'job.json', status)
            return
        if action == 'restart-service':
            service = request.get('service')
            if service in CORE_SERVICES:
                raise ValueError('core-service-protected')
            units = [unit for unit in service_units(service) if unit_loaded(unit)]
            if not units:
                raise ValueError('service unavailable')
            status['service'] = service
            for unit in units:
                command([SYSTEMCTL, 'restart', unit], timeout=120)
            status['state'] = 'complete'
            atomic_json(STORE / 'job.json', status)
            return
        if action == 'restart-services':
            raise ValueError('core-service-protected')
        if action == 'start-platform':
            # Starting a failed platform service is an explicit repair step.
            # Stopping or restarting a healthy core service remains forbidden.
            if unit_active_state('rumahl-platform.service') in ('active', 'activating', 'reloading'):
                raise ValueError('already-running')
            try:
                command([SYSTEMCTL, 'reset-failed', 'rumahl-platform.service'], timeout=30)
            except Exception:
                pass
            command([SYSTEMCTL, 'start', 'rumahl-platform.service'], timeout=120)
            status['state'] = 'complete'
            atomic_json(STORE / 'job.json', status)
            return
        if action == 'restore':
            verify(request['backupId'], binding())
        active = [unit for unit in UNITS if subprocess.run(['/usr/bin/systemctl', 'is-active', '--quiet', unit], check=False).returncode == 0]
        stopped = True
        # Tell the platform (and through it every client) what is happening.
        if action == 'poweroff':
            write_lifecycle('shutting-down')
        elif action in ('reboot', 'restore', 'reset', 'reinstall', 'rollback'):
            write_lifecycle('restarting')
        else:
            write_lifecycle('services')
        stop_writers()
        if action == 'backup':
            status['backupId'] = create_snapshot(binding())
            prune_backups(load_schedule().get('keep', 3))
        elif action == 'restore':
            status['safetyBackupId'] = create_snapshot(binding())
            atomic_json(STORE / 'job.json', status)
            restore_snapshot(request['backupId'], binding())
            persist_mode(True)
        elif action == 'reboot':
            persist_mode(request['safeMode'])
        elif action in ('reset', 'reinstall'):
            reset_volumes()
            persist_mode(True)
        elif action == 'rollback':
            identifier = newest_backup(binding())
            if identifier is None:
                raise ValueError('no backup available')
            status['safetyBackupId'] = create_snapshot(binding())
            status['backupId'] = identifier
            atomic_json(STORE / 'job.json', status)
            restore_snapshot(identifier, binding())
            persist_mode(True)
        status['state'] = 'complete'
        atomic_json(STORE / 'job.json', status)
        if action in ('reboot', 'restore', 'reset', 'reinstall', 'rollback'):
            command(['/usr/bin/systemctl', 'reboot', '--no-block'])
            stopped = False
        elif action == 'poweroff':
            command(['/usr/bin/systemctl', 'poweroff', '--no-block'])
            stopped = False
    except Exception as error:
        # Expose a category, not paths, secrets or command output to the browser.
        status['state'] = 'failed'
        status['error'] = type(error).__name__
        atomic_json(STORE / 'job.json', status)
    finally:
        if stopped and not (STORE / 'restore-pending.json').exists():
            try:
                if active:
                    command(['/usr/bin/systemctl', 'start', *reversed(active)])
            except Exception:
                status['state'] = 'failed'
                status['error'] = 'ServiceStartFailed'
                atomic_json(STORE / 'job.json', status)


def operator_allowed(user_id, operators):
    """Explicit operators replace the role fallback. With the shipped empty
    operator list, active device owners and administrators may use RRE host
    maintenance; the role store is root-owned on the data volume."""
    if not isinstance(user_id, str):
        return False
    if operators:
        return user_id in operators
    try:
        uuid.UUID(user_id)
    except (ValueError, AttributeError, TypeError):
        return False
    path = ROOTS['state'] / 'accounts.sqlite'
    query = (
        "SELECT 1 FROM account_role r JOIN local_account a ON a.user_id = r.user_id "
        "WHERE r.user_id = ? AND r.role IN ('owner', 'administrator') AND a.status = 'active' LIMIT 1"
    )
    # A live WAL database may reject a read-only URI connection when the
    # platform service owns the -wal/-shm files. The broker runs as root and
    # uses query_only so it never mutates the account store.
    for connect in (
        lambda: sqlite3.connect(f'file:{path}?mode=ro', uri=True, timeout=2),
        lambda: sqlite3.connect(str(path), timeout=2),
    ):
        try:
            with closing(connect()) as connection:
                connection.execute("PRAGMA query_only = ON")
                row = connection.execute(query, (user_id,)).fetchone()
            return row is not None
        except (sqlite3.Error, OSError):
            continue
    return False


def handle(request, operators):
    if 'rreToken' in request:
        if not verify_rre_token(request.get('rreToken')):
            return {'status': 403, 'error': 'recovery permission required'}
    elif not operator_allowed(request.get('userId'), operators):
        return {'status': 403, 'error': 'operator permission required'}
    action = request.get('action')
    allowed = {
        'status': {'userId', 'action'}, 'backup': {'userId', 'action'},
        'reboot': {'userId', 'action', 'safeMode'}, 'restore': {'userId', 'action', 'backupId'},
        'fsck': {'userId', 'action'}, 'fsck-repair': {'userId', 'action'},
        'restart-service': {'userId', 'action', 'service'},
        'restart-services': {'userId', 'action'},
        'reset': {'userId', 'action'},
        'reinstall': {'userId', 'action'}, 'rollback': {'userId', 'action'},
        'poweroff': {'userId', 'action'},
        'start-platform': {'userId', 'action'},
        'schedule': {'userId', 'action', 'enabled', 'intervalHours', 'keep'},
    }
    keys = set(request)
    if action not in allowed:
        return {'status': 400, 'error': 'invalid action'}
    base = allowed[action] - {'userId'}
    if not base.issubset(keys) or not keys.issubset(allowed[action] | {'rreToken'}) or not (keys & {'userId', 'rreToken'}):
        return {'status': 400, 'error': 'invalid action'}
    if action == 'status':
        backups = []
        current_binding = binding()
        parent = STORE / 'backups'
        if parent.exists():
            for directory in sorted(parent.iterdir(), reverse=True):
                if not ID.fullmatch(directory.name) or directory.is_symlink():
                    continue
                try:
                    manifest = json.loads((directory / 'manifest.json').read_text())
                    backups.append({'id': directory.name, 'at': manifest['at'], 'compatible': manifest['binding'] == current_binding})
                except (OSError, ValueError, KeyError):
                    continue
                if len(backups) >= 100:
                    break
        status = json.loads((STORE / 'job.json').read_text()) if (STORE / 'job.json').exists() else None
        pending = (STORE / 'restore-pending.json').exists()
        return {'status': 200, 'backups': backups, 'job': status, 'busy': LOCK.locked(), 'restorePending': pending, 'safeMode': (STORE / 'safe-mode').exists(), 'schedule': load_schedule(), 'backupAvailable': all(root.is_dir() and not root.is_symlink() for root in ROOTS.values()), 'services': {name: service_state(name) for name in SERVICE_UNITS}}
    if action == 'reboot' and type(request['safeMode']) is not bool:
        return {'status': 400}
    if action == 'restore' and (not isinstance(request['backupId'], str) or not ID.fullmatch(request['backupId'])):
        return {'status': 400}
    if action == 'restart-service' and request.get('service') not in SERVICE_UNITS:
        return {'status': 400}
    if action == 'restart-services' or (action == 'restart-service' and request.get('service') in CORE_SERVICES):
        return {'status': 403, 'error': 'core-service-protected'}
    if action == 'start-platform' and unit_active_state('rumahl-platform.service') in ('active', 'activating', 'reloading'):
        return {'status': 409, 'error': 'already-running'}
    if action == 'schedule':
        enabled, interval, keep = request['enabled'], request['intervalHours'], request['keep']
        if type(enabled) is not bool or type(interval) is not int or type(keep) is not int or not 1 <= interval <= 720 or not 1 <= keep <= 30:
            return {'status': 400}
        value = {'enabled': enabled, 'intervalHours': interval, 'keep': keep, 'lastRun': load_schedule().get('lastRun', 0)}
        save_schedule(value)
        return {'status': 200, 'schedule': value}
    if action == 'fsck':
        # Read-only, does not stop writers, so it can run inline.
        return {'status': 200, 'report': fsck_report()}
    if (STORE / 'restore-pending.json').exists() or not LOCK.acquire(blocking=False):
        return {'status': 409, 'error': 'maintenance in progress or interrupted restore'}
    # Acknowledge before shutting down the gateway. All requests are serialized.
    try:
        timer = threading.Timer(2, job, args=(request,))
        timer.start()
    except (OSError, RuntimeError):
        LOCK.release()
        return {'status': 503, 'error': 'maintenance worker unavailable'}
    return {'status': 202, 'accepted': True}


class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        self.connection.settimeout(5)
        _, uid, _ = struct.unpack('3i', self.connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
        if uid != self.server.platform_uid and uid != 0:
            self.wfile.write(b'{"status":403}\n')
            return
        try:
            raw = self.rfile.readline(4097)
            if len(raw) > 4096 or not raw.endswith(b'\n'):
                raise ValueError('invalid frame')
            request = json.loads(raw)
            if not isinstance(request, dict):
                raise ValueError('invalid request')
            response = handle(request, self.server.operators)
        except Exception:
            response = {'status': 400}
        self.wfile.write(json.dumps(response).encode() + b'\n')


def main():
    os.umask(0o077)
    info = CONFIG.lstat()
    if info.st_uid != 0 or info.st_mode & 0o022 or not stat.S_ISREG(info.st_mode):
        raise ValueError('recovery configuration must be root-owned and not writable by others')
    config = json.loads(CONFIG.read_text())
    operators = config.get('operators', [])
    if not isinstance(operators, list) or not all(isinstance(user, str) and str(uuid.UUID(user)) == user for user in operators):
        raise ValueError('invalid operators')
    STORE.mkdir(mode=0o700, parents=True, exist_ok=True)
    process_lock = (STORE / 'broker.lock').open('a')
    fcntl.flock(process_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    if (STORE / 'job.json').exists():
        previous = json.loads((STORE / 'job.json').read_text())
        if previous.get('state') == 'running':
            previous.update(state='failed', error='Interrupted')
            atomic_json(STORE / 'job.json', previous)
    platform = pwd.getpwnam('rumahl-platform')
    socket_path = '/run/rumahl-recovery/control.sock'
    Path(socket_path).unlink(missing_ok=True)
    with socketserver.UnixStreamServer(socket_path, Handler) as server:
        os.chown(socket_path, platform.pw_uid, platform.pw_gid)
        os.chmod(socket_path, 0o600)
        server.platform_uid = platform.pw_uid
        server.operators = operators
        threading.Thread(target=scheduler_loop, daemon=True).start()
        server.serve_forever()


def offline_restore(identifier):
    if os.geteuid() != 0:
        raise PermissionError('offline restore requires root')
    process_lock = (STORE / 'broker.lock').open('a')
    fcntl.flock(process_lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    current = binding()
    verify(identifier, current)
    stop_writers()
    atomic_json(STORE / 'restore-pending.json', {'backupId': identifier, 'offline': True})
    for root in ROOTS.values():
        for name in ['.rre-stage', '.rre-previous']:
            path = root / name
            if path.is_symlink():
                raise ValueError('unexpected staging link')
            if path.exists():
                shutil.rmtree(path)
    restore_snapshot(identifier, current)
    persist_mode(True)
    print('Restore complete. Services remain stopped; reboot into safe mode.')


if __name__ == '__main__':
    if len(sys.argv) == 3 and sys.argv[1] == '--restore-offline':
        offline_restore(sys.argv[2])
    elif len(sys.argv) == 1:
        main()
    else:
        raise SystemExit('usage: rumahl-recovery.py [--restore-offline BACKUP_ID]')
