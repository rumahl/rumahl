"""Offline tests for the Buildroot-compatible upstream package helper."""
import importlib.util
import io
import tarfile
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("upstream_rootfs", REPO / "scripts" / "upstream-rootfs.py")
helper = importlib.util.module_from_spec(spec)
spec.loader.exec_module(helper)


def make_ar(entries):
    output = bytearray(b"!<arch>\n")
    for name, data in entries:
        header = f"{name:<16}{0:<12}{0:<6}{0:<6}{'100644':<8}{len(data):<10}`\n".encode("ascii")
        output.extend(header)
        output.extend(data)
        if len(data) % 2:
            output.extend(b"\n")
    return bytes(output)


def data_tar(entries):
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w:gz") as archive:
        for item in entries:
            if item["kind"] == "file":
                info = tarfile.TarInfo(item["name"])
                content = item["data"]
                info.size = len(content)
                info.mode = 0o755
                archive.addfile(info, io.BytesIO(content))
            elif item["kind"] == "dir":
                info = tarfile.TarInfo(item["name"])
                info.type = tarfile.DIRTYPE
                info.mode = 0o755
                archive.addfile(info)
    return stream.getvalue()


class UpstreamHelperTests(unittest.TestCase):
    def test_extracts_a_debian_data_archive_without_ar_or_dpkg(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            work = root / "work"
            work.mkdir()
            data = data_tar([
                {"kind": "dir", "name": "opt"},
                {"kind": "file", "name": "opt/browser/run", "data": b"#!/bin/sh\nexit 0\n"},
            ])
            deb = root / "package.deb"
            deb.write_bytes(make_ar([("debian-binary", b"2.0\n"), ("control.tar.gz", b""), ("data.tar.gz", data)]))
            rootfs = root / "rootfs"
            helper.extract_deb(deb, rootfs, work)
            executable = rootfs / "opt/browser/run"
            self.assertTrue(executable.is_file())
            self.assertEqual(executable.read_bytes(), b"#!/bin/sh\nexit 0\n")
            self.assertEqual(executable.stat().st_mode & 0o777, 0o755)

    def test_rejects_traversal_in_extracted_members(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            work = root / "work"
            work.mkdir()
            data = data_tar([{"kind": "file", "name": "../escape", "data": b"x"}])
            deb = root / "package.deb"
            deb.write_bytes(make_ar([("data.tar.gz", data)]))
            with self.assertRaises(SystemExit):
                helper.extract_deb(deb, root / "rootfs", work)
            self.assertFalse((root / "escape").exists())

    def test_parses_release_digests_and_package_index(self):
        release = (
            "SHA256:\n"
            f" {'a' * 64} 123 main/binary-amd64/Packages.gz\n"
            f" {'b' * 64} 456 main/binary-arm64/Packages.gz\n"
            "MD5Sum:\n"
            " c 1 ignored\n"
        )
        digests = helper.release_digests(release)
        self.assertEqual(digests["main/binary-amd64/Packages.gz"], ("a" * 64, 123))
        index = (
            "Package: other\nVersion: 1\nFilename: pool/o.deb\nSize: 1\nSHA256: " + "c" * 64 + "\n\n"
            "Package: browser\nVersion: 1\nFilename: pool/main/browser.deb\nSize: 99\nSHA256: " + "d" * 64 + "\n"
        )
        self.assertEqual(helper.find_package(index, "browser"), ("pool/main/browser.deb", "d" * 64, 99))

    def test_rejects_insecure_repository_and_unsafe_executable(self):
        base = ["--source", "https://vendor.example/repo/", "--package", "p", "--key", "https://vendor.example/key",
                "--fingerprint", "A" * 40, "--rootfs", "/tmp/none"]
        with self.assertRaises(SystemExit):
            helper.parse_args([*base, "--executable", "/etc/passwd"])
        with self.assertRaises(SystemExit):
            helper.parse_args([*[("http://vendor.example/repo/" if item == "https://vendor.example/repo/" else item) for item in base],
                               "--executable", "opt/app"])


if __name__ == "__main__":
    unittest.main()
