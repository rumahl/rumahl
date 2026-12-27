"""Offline tests only. Never invoke systemctl, docker, reboot or real host paths."""
import base64
import hashlib
import hmac
import importlib.util
import io
import json
import time
from types import SimpleNamespace
from pathlib import Path
import sqlite3
from contextlib import closing
import tarfile
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('recovery_host', Path(__file__).with_name('host.py'))
host = importlib.util.module_from_spec(spec)
spec.loader.exec_module(host)


class RecoveryTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.roots = {name: self.root / name for name in host.ROOTS}
        for root in self.roots.values():
            root.mkdir()
        self.store = self.root / 'store'
        self.store.mkdir()
        self.patches = [patch.object(host, 'ROOTS', self.roots), patch.object(host, 'STORE', self.store), patch.object(host.os, 'sync')]
        for item in self.patches:
            item.start()
        for name in ['accounts.sqlite', 'platform.sqlite']:
            with closing(sqlite3.connect(self.roots['state'] / name)) as conn:
                conn.executescript('CREATE TABLE session_credential (token TEXT); INSERT INTO session_credential VALUES ("old-secret"); CREATE TABLE account_session (id TEXT); INSERT INTO account_session VALUES ("session");')
        (self.roots['user'] / 'document.txt').write_text('original personal data')
        (self.roots['apps'] / 'app.txt').write_text('installed app')
        self.binding = {'device': 'device-a', 'binary': 'build-a', 'configuration': 'config-a'}

    def tearDown(self):
        for item in reversed(self.patches):
            item.stop()
        self.temp.cleanup()

    def test_complete_snapshot_restores_data_and_revokes_sessions(self):
        settings = self.roots['state'] / 'recovery-settings.json'
        host.atomic_json(settings, {'autoRepair': True, 'disabledApps': ['notes']})
        identifier = host.create_snapshot(self.binding)
        (self.roots['user'] / 'document.txt').write_text('changed')
        (self.roots['apps'] / 'new.txt').write_text('new app')
        host.restore_snapshot(identifier, self.binding)
        self.assertEqual((self.roots['user'] / 'document.txt').read_text(), 'original personal data')
        self.assertFalse((self.roots['apps'] / 'new.txt').exists())
        self.assertFalse((self.store / 'restore-pending.json').exists())
        with closing(sqlite3.connect(self.roots['state'] / 'accounts.sqlite')) as conn:
            self.assertEqual(conn.execute('SELECT COUNT(*) FROM session_credential').fetchone()[0], 0)
            self.assertEqual(conn.execute('SELECT COUNT(*) FROM account_session').fetchone()[0], 0)
        self.assertEqual(json.loads(settings.read_text()), {
            'safeMode': True, 'autoRepair': False, 'disabledApps': ['notes'],
        })

    def test_corrupt_archive_rejected_before_replacement(self):
        identifier = host.create_snapshot(self.binding)
        archive = host.snapshot_path(identifier) / 'user.tar'
        archive.write_bytes(b'corrupt')
        with self.assertRaises(ValueError):
            host.restore_snapshot(identifier, self.binding)
        self.assertEqual((self.roots['user'] / 'document.txt').read_text(), 'original personal data')

    def test_wrong_device_and_missing_volume_are_rejected(self):
        identifier = host.create_snapshot(self.binding)
        with self.assertRaises(ValueError):
            host.verify(identifier, {**self.binding, 'device': 'other'})
        manifest_path = host.snapshot_path(identifier) / 'manifest.json'
        manifest = json.loads(manifest_path.read_text())
        del manifest['volumes']['apps']
        host.atomic_json(manifest_path, manifest)
        with self.assertRaises(ValueError):
            host.verify(identifier, self.binding)

    def test_archive_cannot_write_through_symlink(self):
        archive = self.root / 'evil.tar'
        with tarfile.open(archive, 'w') as tar:
            link = tarfile.TarInfo('escape'); link.type = tarfile.SYMTYPE; link.linkname = '/tmp'
            tar.addfile(link)
            item = tarfile.TarInfo('escape/overwrite'); item.size = 1
            tar.addfile(item, io.BytesIO(b'x'))
        with self.assertRaises(ValueError):
            host.check_archive(archive)

    def test_traversal_and_special_files_are_rejected(self):
        for name, kind in [('../escape', tarfile.REGTYPE), ('pipe', tarfile.FIFOTYPE), ('.rre-stage/file', tarfile.REGTYPE)]:
            archive = self.root / 'evil.tar'
            with tarfile.open(archive, 'w') as tar:
                item = tarfile.TarInfo(name); item.type = kind; tar.addfile(item)
            with self.assertRaises(ValueError):
                host.check_archive(archive)

    def test_interrupted_replacement_leaves_writer_guard(self):
        identifier = host.create_snapshot(self.binding)
        with patch.object(host, 'invalidate_sessions', side_effect=RuntimeError('failure')):
            with self.assertRaises(RuntimeError):
                host.restore_snapshot(identifier, self.binding)
        self.assertTrue((self.store / 'restore-pending.json').exists())
        self.assertEqual((self.roots['user'] / 'document.txt').read_text(), 'original personal data')

    def test_pending_restore_blocks_new_maintenance(self):
        host.atomic_json(self.store / 'restore-pending.json', {'backupId': 'interrupted'})
        with patch.object(host.threading, 'Timer') as timer:
            self.assertEqual(host.handle({'action': 'backup', 'userId': 'user'}, ['user'])['status'], 409)
            timer.assert_not_called()

    def test_boot_mode_preserves_repair_preference_and_sets_host_guard(self):
        path = self.roots['state'] / 'recovery-settings.json'
        settings = {'safeMode': False, 'autoRepair': True, 'disabledApps': ['weather']}
        host.atomic_json(path, settings)
        host.persist_mode(True)
        self.assertTrue((self.store / 'safe-mode').exists())
        host.persist_mode(False)
        self.assertFalse((self.store / 'safe-mode').exists())
        self.assertEqual(json.loads(path.read_text()), settings)
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)

    def test_bad_settings_cannot_silently_leave_safe_mode(self):
        path = self.roots['state'] / 'recovery-settings.json'
        host.persist_mode(True)
        for invalid in [b'{', b'{"disabledApps":false}', b'{}' + b' ' * host.MAX_SETTINGS_BYTES]:
            path.write_bytes(invalid)
            with self.assertRaises(ValueError):
                host.persist_mode(False)
            host.persist_mode(True)
            self.assertEqual(path.read_bytes(), invalid)
            self.assertTrue((self.store / 'safe-mode').exists())

    def test_status_disk_full_releases_lock_before_next_job(self):
        self.assertTrue(host.LOCK.acquire(blocking=False))
        with patch.object(host, 'atomic_json', side_effect=OSError(28, 'no space')), \
                patch.object(host, 'stop_writers') as stop, patch.object(host.sys, 'stderr', io.StringIO()):
            host.job({'action': 'backup'})
            stop.assert_not_called()
        self.assertTrue(host.LOCK.acquire(blocking=False))
        with patch.object(host, 'fsck_report', return_value='ok'):
            host.job({'action': 'fsck'})
        self.assertFalse(host.LOCK.locked())
        self.assertEqual(json.loads((self.store / 'job.json').read_text())['state'], 'complete')

    def test_worker_start_failure_does_not_block_maintenance(self):
        with patch.object(host.threading, 'Timer') as timer:
            timer.return_value.start.side_effect = RuntimeError('busy')
            self.assertEqual(host.handle({'action': 'backup', 'userId': 'user'}, ['user'])['status'], 503)
        self.assertFalse(host.LOCK.locked())

    def test_invalid_schedule_is_disabled_until_repaired(self):
        path = self.store / 'schedule.json'
        for invalid in [[], {'enabled': True}, {'enabled': True, 'intervalHours': '12', 'keep': 3}]:
            host.atomic_json(path, invalid)
            self.assertFalse(host.load_schedule()['enabled'])
        config = {'enabled': True, 'intervalHours': 12, 'keep': 3, 'lastRun': 0}
        host.save_schedule(config)
        self.assertEqual(host.load_schedule(), config)

    def test_schedule_write_error_does_not_repeat_backup_or_kill_scheduler(self):
        host.save_schedule({'enabled': True, 'intervalHours': 12, 'keep': 3, 'lastRun': 0})
        with patch.object(host.time, 'sleep', side_effect=[None, None, StopIteration]), \
                patch.object(host, 'run_job') as run, patch.object(host.sys, 'stderr', io.StringIO()), \
                patch.object(host, 'save_schedule', side_effect=OSError('full')):
            with self.assertRaises(StopIteration):
                host.scheduler_loop()
            run.assert_called_once_with({'action': 'backup'})
        self.assertFalse(host.LOCK.locked())

    def test_interrupted_settings_write_keeps_previous_file(self):
        host.persist_mode(True)
        path = self.roots['state'] / 'recovery-settings.json'
        before = path.read_bytes()
        files = set(path.parent.iterdir())
        with patch.object(host.os, 'replace', side_effect=OSError('interrupted')):
            with self.assertRaises(OSError):
                host.persist_mode(False)
        self.assertEqual(path.read_bytes(), before)
        self.assertEqual(set(path.parent.iterdir()), files)

    def test_owner_and_administrator_roles_authorize_when_operator_list_is_empty(self):
        owner = '01a25507-27c2-753c-af22-0a07609320ec'
        admin = '01a25507-27c2-753c-af22-0a07609320ed'
        user = '01a25507-27c2-753c-af22-0a07609320ee'
        with closing(sqlite3.connect(self.roots['state'] / 'accounts.sqlite')) as conn:
            conn.executescript(
                "CREATE TABLE IF NOT EXISTS local_account (user_id TEXT PRIMARY KEY, username TEXT NOT NULL, display_name TEXT NOT NULL, status TEXT NOT NULL);"
                "CREATE TABLE IF NOT EXISTS account_role (user_id TEXT PRIMARY KEY, role TEXT NOT NULL);"
            )
            conn.executemany('INSERT OR REPLACE INTO local_account VALUES (?, ?, ?, ?)', [
                (owner, 'owner', 'Owner', 'active'),
                (admin, 'admin', 'Admin', 'active'),
                (user, 'user', 'User', 'active'),
            ])
            conn.executemany('INSERT OR REPLACE INTO account_role VALUES (?, ?)', [
                (owner, 'owner'), (admin, 'administrator'), (user, 'user'),
            ])
            conn.commit()
        self.assertTrue(host.operator_allowed(owner, []))
        self.assertTrue(host.operator_allowed(admin, []))
        self.assertFalse(host.operator_allowed(user, []))
        self.assertFalse(host.operator_allowed('not-a-uuid', []))
        # An explicit operator list remains an allowlist.
        self.assertTrue(host.operator_allowed(owner, [owner]))
        self.assertFalse(host.operator_allowed(admin, [owner]))

    def test_fsck_checks_unmounted_devices_and_reports_mounted_ones(self):
        calls = []
        with patch.object(host, 'mounted_devices', return_value={'/dev/vda1': ['/']}), \
                patch.object(host, 'swapped_devices', return_value=set()), \
                patch.object(host, 'block_devices', return_value=['/dev/vda1', '/dev/vda2']), \
                patch.object(host, 'fsck_command', return_value='/sbin/fsck.ext4'), \
                patch.object(host, 'command', side_effect=lambda args, timeout=300: calls.append(args) or b'clean'):
            report = host.fsck_report()
        self.assertEqual([entry['device'] for entry in report], ['/dev/vda1', '/dev/vda2'])
        self.assertEqual(report[0]['state'], 'mounted')
        self.assertEqual(report[1], {'device': '/dev/vda2', 'state': 'checked', 'ok': True, 'detail': 'clean'})
        self.assertEqual(calls, [['/sbin/fsck.ext4', '-n', '-f', '/dev/vda2']])

    def test_fsck_reports_unavailable_without_tool(self):
        with patch.object(host, 'mounted_devices', return_value={}), \
                patch.object(host, 'swapped_devices', return_value=set()), \
                patch.object(host, 'block_devices', return_value=['/dev/vda2']), \
                patch.object(host, 'fsck_command', return_value=None):
            report = host.fsck_report()
        self.assertEqual(report, [{'device': '/dev/vda2', 'state': 'unavailable', 'ok': None, 'detail': None}])

    def test_fsck_repair_uses_yes_flag_only_when_requested(self):
        calls = []
        with patch.object(host, 'mounted_devices', return_value={}), \
                patch.object(host, 'swapped_devices', return_value=set()), \
                patch.object(host, 'block_devices', return_value=['/dev/vdb1']), \
                patch.object(host, 'fsck_command', return_value='/sbin/fsck.ext4'), \
                patch.object(host, 'command', side_effect=lambda args, timeout=300: calls.append(args) or b'clean'):
            host.fsck_report(repair=True)
        self.assertEqual(calls, [['/sbin/fsck.ext4', '-y', '-f', '/dev/vdb1']])

    def test_rre_password_session_authorizes_host_without_account_store(self):
        secret = b's' * 32
        auth_file = self.root / 'recovery-auth.json'
        host.atomic_write(auth_file, json.dumps({
            'version': 1,
            'passwordHash': 'not-read-here',
            'sessionSecret': base64.urlsafe_b64encode(secret).decode().rstrip('='),
        }).encode('utf-8'))
        def token(secret_key=secret, lifetime=3600):
            payload = f'v1.{int(time.time()) + lifetime}.nonce'
            signature = base64.urlsafe_b64encode(
                hmac.new(secret_key, payload.encode(), hashlib.sha256).digest()
            ).decode().rstrip('=')
            return f'{payload}.{signature}'
        with patch.object(host, 'AUTH_FILE', auth_file), \
                patch.object(host, 'fsck_report', return_value=[]):
            self.assertEqual(host.handle({'action': 'fsck', 'rreToken': token()}, [])['status'], 200)
            self.assertEqual(host.handle({'action': 'fsck', 'userId': 'recovery-password', 'rreToken': token()}, [])['status'], 200)
            self.assertEqual(host.handle({'action': 'fsck', 'rreToken': token(lifetime=-5)}, [])['status'], 403)
            self.assertEqual(host.handle({'action': 'fsck', 'rreToken': token(b'x' * 32)}, [])['status'], 403)
            self.assertEqual(host.handle({'action': 'fsck', 'rreToken': 'invalid'}, [])['status'], 403)
        auth_file.write_bytes(b'{broken')
        with patch.object(host, 'AUTH_FILE', auth_file):
            self.assertEqual(host.handle({'action': 'fsck', 'rreToken': token()}, [])['status'], 403)

    def test_restart_service_job_and_validation(self):
        self.assertEqual(host.handle({'action': 'restart-service', 'userId': 'user', 'service': 'unknown'}, ['user'])['status'], 400)
        calls = []
        with patch.object(host, 'unit_loaded', return_value=True), \
                patch.object(host, 'SYSTEMCTL', '/usr/bin/systemctl'), \
                patch.object(host, 'command', side_effect=lambda args, timeout=300: calls.append(args) or b''):
            self.assertTrue(host.LOCK.acquire(blocking=False))
            host.job({'action': 'restart-service', 'service': 'network'})
        self.assertFalse(host.LOCK.locked())
        self.assertEqual(calls, [
            ['/usr/bin/systemctl', 'restart', 'systemd-networkd.service'],
            ['/usr/bin/systemctl', 'restart', 'iwd.service'],
        ])
        status = json.loads((self.store / 'job.json').read_text())
        self.assertEqual(status['state'], 'complete')
        self.assertEqual(status['service'], 'network')
        for service in ('platform', 'renderer', 'apps'):
            self.assertEqual(host.handle({'action': 'restart-service', 'userId': 'user', 'service': service}, ['user'])['status'], 403)
        self.assertEqual(host.handle({'action': 'restart-services', 'userId': 'user'}, ['user'])['status'], 403)

    def test_restart_services_is_refused_for_the_core(self):
        self.assertEqual(host.handle({'action': 'restart-services', 'userId': 'user'}, ['user'])['status'], 403)
        with patch.object(host, 'stop_writers') as stop:
            self.assertTrue(host.LOCK.acquire(blocking=False))
            host.job({'action': 'restart-services'})
            self.assertFalse(host.LOCK.locked())
            stop.assert_not_called()
        status = json.loads((self.store / 'job.json').read_text())
        self.assertEqual(status['state'], 'failed')
        self.assertEqual(status['error'], 'ValueError')

    def test_start_platform_only_starts_a_stopped_core_service(self):
        with patch.object(host, 'unit_active_state', return_value='active'):
            self.assertEqual(host.handle({'action': 'start-platform', 'userId': 'user'}, ['user'])['status'], 409)
        self.assertFalse(host.LOCK.locked())
        calls = []
        with patch.object(host, 'unit_active_state', return_value='failed'), \
                patch.object(host, 'SYSTEMCTL', '/usr/bin/systemctl'), \
                patch.object(host, 'command', side_effect=lambda args, timeout=300: calls.append(args) or b''):
            self.assertTrue(host.LOCK.acquire(blocking=False))
            host.job({'action': 'start-platform'})
        self.assertFalse(host.LOCK.locked())
        self.assertEqual(calls, [
            ['/usr/bin/systemctl', 'reset-failed', 'rumahl-platform.service'],
            ['/usr/bin/systemctl', 'start', 'rumahl-platform.service'],
        ])
        status = json.loads((self.store / 'job.json').read_text())
        self.assertEqual(status['state'], 'complete')
        # Healthy core services still cannot be restarted individually.
        self.assertEqual(host.handle({'action': 'restart-service', 'userId': 'user', 'service': 'platform'}, ['user'])['status'], 403)

    def test_status_reports_host_service_states(self):
        with patch.object(host, 'binding', return_value={}), \
                patch.object(host, 'service_state', side_effect=lambda name: 'running'):
            response = host.handle({'action': 'status', 'userId': 'user'}, ['user'])
        self.assertEqual(response['status'], 200)
        self.assertEqual(set(response['services']), set(host.SERVICE_UNITS))
        self.assertEqual(response['services']['docker'], 'running')

    def test_missing_permission_and_unknown_actions_fail_closed(self):
        with patch.object(host, 'job') as job:
            self.assertEqual(host.handle({'action': 'reboot', 'userId': 'user', 'safeMode': False}, [])['status'], 403)
            self.assertEqual(host.handle({'action': 'shell', 'userId': 'user'}, ['user'])['status'], 400)
            self.assertEqual(host.handle({'action': 'reboot', 'userId': 'user', 'safeMode': 'yes'}, ['user'])['status'], 400)
            self.assertEqual(host.handle({'action': 'backup', 'userId': 'user', 'path': '/'}, ['user'])['status'], 400)
            job.assert_not_called()


if __name__ == '__main__':
    unittest.main()
