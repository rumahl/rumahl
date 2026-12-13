"""Offline tests only. Never invoke systemctl, docker, reboot or real host paths."""
import importlib.util
import io
import json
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
        (self.roots['home'] / 'document.txt').write_text('original personal data')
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
        (self.roots['home'] / 'document.txt').write_text('changed')
        (self.roots['apps'] / 'new.txt').write_text('new app')
        host.restore_snapshot(identifier, self.binding)
        self.assertEqual((self.roots['home'] / 'document.txt').read_text(), 'original personal data')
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
        archive = host.snapshot_path(identifier) / 'home.tar'
        archive.write_bytes(b'corrupt')
        with self.assertRaises(ValueError):
            host.restore_snapshot(identifier, self.binding)
        self.assertEqual((self.roots['home'] / 'document.txt').read_text(), 'original personal data')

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
        self.assertEqual((self.roots['home'] / 'document.txt').read_text(), 'original personal data')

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

    def test_missing_permission_and_unknown_actions_fail_closed(self):
        with patch.object(host, 'job') as job:
            self.assertEqual(host.handle({'action': 'reboot', 'userId': 'user', 'safeMode': False}, [])['status'], 403)
            self.assertEqual(host.handle({'action': 'shell', 'userId': 'user'}, ['user'])['status'], 400)
            self.assertEqual(host.handle({'action': 'reboot', 'userId': 'user', 'safeMode': 'yes'}, ['user'])['status'], 400)
            self.assertEqual(host.handle({'action': 'backup', 'userId': 'user', 'path': '/'}, ['user'])['status'], 400)
            job.assert_not_called()


if __name__ == '__main__':
    unittest.main()
