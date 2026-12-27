"""Offline checks for the boot-time Linux login account helper."""
import importlib.util
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / "deployment" / "rumahl-linux-auth.py"
spec = importlib.util.spec_from_file_location("rumahl_linux_auth", SCRIPT)
linux_auth = importlib.util.module_from_spec(spec)
spec.loader.exec_module(linux_auth)


class LinuxAuthTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        root = Path(self.temp.name)
        self.state = root / "state"
        self.etc = root / "etc"
        self.user = root / "user"
        self.state.mkdir()
        self.etc.mkdir()
        self.user.mkdir()
        (self.etc / "passwd").write_text(
            "root:x:0:0:root:/root:/bin/sh\n"
            "rumahl-platform:x:999:999::/var/lib/rumahl:/sbin/nologin\n"
        )
        (self.etc / "shadow").write_text("root:!::0:99999:7:::\n")
        (self.etc / "group").write_text("root:x:0:\nrumahl-platform:x:999:\n")
        self.login = root / "linux-login.tsv"

    def tearDown(self):
        self.temp.cleanup()

    def hash_for(self, password):
        return subprocess.run(
            ["/usr/bin/openssl", "passwd", "-6", "-stdin"],
            input=(password + "\n").encode(),
            capture_output=True,
            check=True,
        ).stdout.decode().strip()

    def prepare_state(self):
        linux_auth.STATE = self.state
        linux_auth.ETC = self.etc
        for name, mode in (("passwd", 0o644), ("shadow", 0o600), ("group", 0o644)):
            linux_auth.ensure_state_file(name, mode)

    def test_merges_web_setup_user_idempotently(self):
        password = "correct horse battery staple"
        password_hash = self.hash_for(password)
        self.login.write_text(f"alice\tAlice Example\t{password_hash}\n")
        self.prepare_state()
        first = linux_auth.update_accounts(self.state, self.login, self.user)
        self.assertEqual(first, [("alice", 1000, 1000)])
        passwd = (self.state / "passwd").read_text()
        shadow = (self.state / "shadow").read_text()
        group = (self.state / "group").read_text()
        self.assertIn("alice:x:1000:1000:Alice Example:/user/alice:/bin/sh", passwd)
        self.assertIn(f"alice:{password_hash}:", shadow)
        self.assertIn("alice:x:1000:", group)
        self.assertNotIn(password, shadow)
        second = linux_auth.update_accounts(self.state, self.login, self.user)
        self.assertEqual(second, first)
        self.assertEqual(
            sum(line.startswith("alice:") for line in (self.state / "passwd").read_text().splitlines()),
            1,
        )
        self.assertEqual(
            sum(line.startswith("alice:") for line in (self.state / "shadow").read_text().splitlines()),
            1,
        )

    def test_assigns_next_free_uid_and_gid(self):
        hash_one = self.hash_for("first password long enough")
        hash_two = self.hash_for("second password long enough")
        self.login.write_text(
            f"alice\tAlice\t{hash_one}\n"
            f"bob\tBob\t{hash_two}\n"
        )
        self.prepare_state()
        accounts = linux_auth.update_accounts(self.state, self.login, self.user)
        self.assertEqual(accounts, [("alice", 1000, 1000), ("bob", 1001, 1001)])


    def test_syncs_active_flag_and_removes_managed_accounts(self):
        hash_value = self.hash_for("a long enough password")
        self.prepare_state()
        self.login.write_text(f"alice\tAlice\t{hash_value}\t0\n")
        linux_auth.update_accounts(self.state, self.login, self.user)
        shadow = (self.state / "shadow").read_text()
        self.assertIn(f"alice:!{hash_value}:", shadow)
        self.login.write_text(f"alice\tAlice\t{hash_value}\t1\n")
        linux_auth.update_accounts(self.state, self.login, self.user)
        shadow = (self.state / "shadow").read_text()
        self.assertIn(f"alice:{hash_value}:", shadow)
        self.login.write_text("")
        linux_auth.update_accounts(self.state, self.login, self.user)
        self.assertNotIn("alice:", (self.state / "passwd").read_text())
        self.assertNotIn("alice:", (self.state / "shadow").read_text())
        self.assertNotIn("alice:", (self.state / "group").read_text())
        self.assertEqual((self.state / "managed-users").read_text(), "")

    def test_rejects_reserved_names_and_bad_verifiers(self):
        hash_value = self.hash_for("a long enough password")
        for content in (
            f"root\tRoot\t{hash_value}\n",
            "alice\tAlice\tnot-a-hash\n",
            "alice\tAlice\tplaintext-password\n",
        ):
            self.login.write_text(content)
            with self.assertRaises(ValueError):
                linux_auth.load_login_records(self.login)

    def test_mount_overlay_keeps_etc_traversable(self):
        # Overlayfs takes the merged root mode from the upper directory. If the
        # upper root is 0700, non-root daemons cannot read /etc/dbus-1,
        # /etc/ssl or /etc/resolv.conf. Regression: keep both 0755.
        store = self.state / "etc"
        store.mkdir(mode=0o700)
        lower = self.state / "etc-lower"
        completed = mock.Mock(returncode=0, stderr="")
        with mock.patch.object(linux_auth.os, "geteuid", return_value=0), \
             mock.patch.object(linux_auth.os, "chown"), \
             mock.patch.object(linux_auth, "ETC_LOWER", lower), \
             mock.patch.object(linux_auth, "overlay_active", return_value=False), \
             mock.patch.object(linux_auth, "mount_entries", return_value=[]), \
             mock.patch.object(linux_auth.shutil, "which", return_value="/bin/mount"), \
             mock.patch.object(linux_auth.subprocess, "run", return_value=completed):
            self.assertTrue(linux_auth.mount_overlay(self.state, self.etc))
        self.assertEqual(store.stat().st_mode & 0o777, 0o755)
        self.assertEqual(self.etc.stat().st_mode & 0o777, 0o755)
        self.assertTrue(lower.is_dir())

    def test_kernel_config_enables_ext4_posix_acl_and_security_xattrs(self):
        # The browser Files service accesses the owner's home through POSIX
        # ACLs; ext4 ACLs are a non-default kernel option and must be built in.
        # Docker image layers also store file capabilities as security.* xattrs
        # on the ext4 data partition (AdGuard Home ships CAP_NET_BIND_SERVICE).
        repo = Path(__file__).resolve().parents[2]
        for relative in (
            "platform-buildroot/image/board/x86_64/linux-rumahl.config",
            "platform-buildroot/image/board/qemu/x86_64/linux-rumahl.config",
        ):
            text = (repo / relative).read_text(encoding="utf-8")
            self.assertIn("CONFIG_EXT4_FS_POSIX_ACL=y", text, relative)
            self.assertIn("CONFIG_FS_POSIX_ACL=y", text, relative)
            self.assertIn("CONFIG_EXT4_FS_SECURITY=y", text, relative)

    def test_chowns_existing_home_when_root(self):
        hash_value = self.hash_for("a long enough password")
        self.login.write_text(f"alice\tAlice\t{hash_value}\n")
        self.prepare_state()
        home = self.user / "alice"
        (home / "Documents").mkdir(parents=True)
        (home / "Documents" / "note.txt").write_text("hello")
        linux_auth.update_accounts(self.state, self.login, self.user)
        if linux_auth.os.geteuid() == 0:
            self.assertEqual(home.stat().st_uid, 1000)
            self.assertEqual((home / "Documents" / "note.txt").stat().st_uid, 1000)


if __name__ == "__main__":
    unittest.main()
