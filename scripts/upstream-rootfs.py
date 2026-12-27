#!/usr/bin/python3
"""Materialize a vendor package into a per-installation rootfs without apt/dpkg.

The signed package manifest supplies only data: an apt repository, package
name, vendor signing key and its pinned fingerprint, and the relative binary to
run. This helper fetches the signed repository metadata over HTTPS, verifies the
key fingerprint and repository signature with gpg, verifies the package digest,
and extracts the .deb payload with Python's standard library. It works on small
Buildroot images without apt, dpkg or ar.
"""
import bz2
import gzip
import hashlib
import io
import lzma
import os
from pathlib import Path, PurePosixPath
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.parse
import urllib.request

MAX_METADATA_BYTES = 32 * 1024 * 1024
MAX_DEB_BYTES = 2 * 1024 * 1024 * 1024
MAX_KEY_BYTES = 1024 * 1024


def fail(message, code=1):
    print(f"upstream-rootfs: {message}", file=sys.stderr)
    raise SystemExit(code)


def parse_args(argv):
    options = {}
    index = 0
    while index < len(argv):
        name = argv[index]
        if name not in ("--source", "--package", "--key", "--fingerprint", "--executable", "--rootfs"):
            fail(f"unknown argument {name}", 2)
        if index + 1 >= len(argv):
            fail(f"missing value for {name}", 2)
        options[name[2:]] = argv[index + 1]
        index += 2
    for name in ("source", "package", "key", "fingerprint", "executable", "rootfs"):
        if not options.get(name):
            fail(f"missing required argument {name}", 2)
    source = options["source"]
    if not source.startswith("https://"):
        fail("repository must be HTTPS", 2)
    if not source.endswith("/"):
        source += "/"
    options["source"] = source
    executable = options["executable"]
    if executable.startswith("/") or ".." in executable.split("/"):
        fail("executable must stay inside the rootfs", 2)
    return options


def https_url(url):
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme != "https" or not parsed.netloc or parsed.username or parsed.password or parsed.fragment:
        fail("only HTTPS URLs without credentials or fragments are allowed", 3)
    return url


def fetch(url, maximum, destination=None):
    https_url(url)
    request = urllib.request.Request(url, headers={"User-Agent": "rumahl-upstream/1"})
    try:
        with urllib.request.urlopen(request, timeout=30) as response, tempfile.SpooledTemporaryFile(max_size=1024 * 1024) as spool:
            total = 0
            while True:
                chunk = response.read(64 * 1024)
                if not chunk:
                    break
                total += len(chunk)
                if total > maximum:
                    fail("remote file exceeds the size limit", 3)
                spool.write(chunk)
            spool.seek(0)
            if destination is not None:
                with open(destination, "wb") as stream:
                    shutil.copyfileobj(spool, stream)
                return total
            return spool.read()
    except SystemExit:
        raise
    except Exception as error:
        fail(f"download failed: {error}", 3)


def gpg_binary():
    for candidate in ("/usr/bin/gpg", "/usr/bin/gpg2", "/usr/local/bin/gpg"):
        if os.path.isfile(candidate) and os.access(candidate, os.X_OK):
            return candidate
    found = shutil.which("gpg") or shutil.which("gpg2")
    if not found:
        fail("gpg is required", 3)
    return found


def run_gpg(arguments, timeout=60):
    environment = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "LC_ALL": "C",
        "HOME": "/nonexistent",
    }
    try:
        return subprocess.run(
            [gpg_binary(), "--batch", "--no-tty", "--no-options"] + arguments,
            check=False, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            timeout=timeout, env=environment,
        )
    except subprocess.TimeoutExpired:
        fail("gpg timed out", 4)


def key_fingerprint(key_path, work, homedir):
    result = run_gpg(["--homedir", str(homedir), "--with-colons", "--import-options", "show-only", "--import", str(key_path)])
    if result.returncode != 0:
        fail("vendor key could not be read", 4)
    for line in result.stdout.decode("utf-8", "replace").splitlines():
        fields = line.split(":")
        if fields and fields[0] == "fpr" and len(fields) > 9:
            return fields[9]
    fail("vendor key contains no fingerprint", 4)


def import_keyring(key_path, keyring, homedir):
    raw = key_path.read_bytes()
    if raw.lstrip().startswith(b"-----BEGIN"):
        result = run_gpg(["--homedir", str(homedir), "--yes", "--dearmor", "--output", str(keyring), str(key_path)])
        if result.returncode != 0:
            fail("vendor key could not be dearmored", 4)
    else:
        keyring.write_bytes(raw)
    os.chmod(keyring, 0o600)


def verify_clearsigned(path, keyring, homedir):
    result = run_gpg([
        "--homedir", str(homedir), "--no-default-keyring", "--keyring", str(keyring),
        "--trust-model", "always", "--status-fd", "1", "--verify", str(path),
    ])
    status = result.stdout.decode("utf-8", "replace")
    if result.returncode != 0 or "GOODSIG" not in status or "VALIDSIG" not in status:
        fail("repository signature is invalid", 4)


def clearsigned_text(path):
    data = Path(path).read_bytes().decode("utf-8", "replace")
    lines = data.splitlines()
    try:
        start = next(index for index, line in enumerate(lines) if line.strip() == "-----BEGIN PGP SIGNED MESSAGE-----")
    except StopIteration:
        return None
    index = start + 1
    while index < len(lines) and lines[index].strip():
        index += 1
    index += 1
    body = []
    while index < len(lines) and lines[index].strip() != "-----BEGIN PGP SIGNATURE-----":
        line = lines[index]
        body.append(line[2:] if line.startswith("- ") else line)
        index += 1
    return "\n".join(body) + "\n"


def release_digests(text):
    digests = {}
    in_sha256 = False
    for line in text.splitlines():
        if line and not line[0].isspace() and ":" in line:
            in_sha256 = line.split(":", 1)[0].strip() == "SHA256"
            continue
        if not in_sha256 or not line.startswith(" "):
            continue
        fields = line.split()
        if len(fields) == 3:
            digest, size, path = fields
            if len(digest) == 64 and size.isdigit() and ".." not in PurePosixPath(path).parts and not path.startswith("/"):
                digests[path] = (digest.lower(), int(size))
    return digests


def verify_digest(path, expected_digest, expected_size):
    actual_size = Path(path).stat().st_size
    if actual_size != expected_size:
        fail("downloaded file size does not match the repository metadata", 5)
    digest = hashlib.sha256()
    with open(path, "rb") as stream:
        while True:
            chunk = stream.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    if digest.hexdigest() != expected_digest:
        fail("downloaded file digest does not match the repository metadata", 5)


def package_index(data, path):
    if path.endswith(".xz"):
        return lzma.decompress(data).decode("utf-8", "replace")
    if path.endswith(".gz"):
        return gzip.decompress(data).decode("utf-8", "replace")
    if path.endswith(".bz2"):
        return bz2.decompress(data).decode("utf-8", "replace")
    return data.decode("utf-8", "replace")


def find_package(index_text, package):
    best = None
    for paragraph in index_text.replace("\r\n", "\n").split("\n\n"):
        fields = {}
        current = None
        for line in paragraph.splitlines():
            if line.startswith((" ", "\t")) and current:
                fields[current] += "\n" + line
            elif ":" in line:
                key, value = line.split(":", 1)
                current = key
                fields[key] = value.strip()
        if fields.get("Package") != package:
            continue
        filename = fields.get("Filename", "")
        sha = fields.get("SHA256", "").lower()
        size = fields.get("Size", "")
        if not filename or len(sha) != 64 or not size.isdigit():
            continue
        parts = PurePosixPath(filename)
        if parts.is_absolute() or ".." in parts.parts:
            fail("repository package path is unsafe", 5)
        # The last entry in a Packages file is usually the newest version.
        best = (filename, sha, int(size))
    if best is None:
        fail(f"package {package} not found in the repository", 5)
    return best


def ar_entries(path):
    with open(path, "rb") as stream:
        magic = stream.read(8)
        if magic != b"!<arch>\n":
            fail("downloaded package is not a Debian archive", 5)
        while True:
            header = stream.read(60)
            if not header:
                return
            if len(header) != 60 or header[58:60] != b"`\n":
                fail("corrupt Debian archive", 5)
            raw_name = header[:16].decode("ascii", "replace").strip()
            name = raw_name.rstrip("/")
            try:
                size = int(header[48:58].decode("ascii", "replace").strip())
            except ValueError:
                fail("corrupt Debian archive member size", 5)
            start = stream.tell()
            yield name, start, size
            stream.seek(start + size + (size & 1))


def ensure_parent(root, target):
    root = os.path.abspath(root)
    parent = os.path.abspath(os.path.dirname(target))
    if os.path.commonpath([root, parent]) != root:
        fail("archive member escapes the rootfs", 5)
    relative = os.path.relpath(parent, root)
    current = root
    for part in relative.split(os.sep):
        if part in ("", "."):
            continue
        current = os.path.join(current, part)
        if os.path.islink(current):
            fail("archive writes through a symlink", 5)
        if not os.path.exists(current):
            os.mkdir(current, 0o755)


def extract_tar(tar_path, rootfs):
    os.makedirs(rootfs, mode=0o755, exist_ok=True)
    root = os.path.abspath(rootfs)
    try:
        archive = tarfile.open(tar_path, "r:*")
    except (tarfile.TarError, lzma.LZMAError, OSError) as error:
        fail(f"unsupported package data archive: {error}", 5)
    with archive:
        for member in archive:
            name = member.name
            normalized = PurePosixPath(name.replace("\\", "/"))
            if normalized.is_absolute() or ".." in normalized.parts:
                fail("archive member escapes the rootfs", 5)
            relative = "/".join(part for part in normalized.parts if part not in (".", ""))
            if not relative:
                continue
            target = os.path.join(root, *relative.split("/"))
            if os.path.commonpath([root, os.path.abspath(target)]) != root:
                fail("archive member escapes the rootfs", 5)
            ensure_parent(root, target)
            if member.isdir():
                if os.path.islink(target):
                    fail("archive writes through a symlink", 5)
                os.makedirs(target, mode=0o755, exist_ok=True)
            elif member.isfile():
                if os.path.lexists(target) and os.path.islink(target):
                    fail("archive writes through a symlink", 5)
                source = archive.extractfile(member)
                if source is None:
                    fail("archive member could not be read", 5)
                with open(target, "wb") as destination:
                    shutil.copyfileobj(source, destination)
                os.chmod(target, member.mode & 0o7777)
                os.utime(target, (time.time(), member.mtime))
            elif member.issym():
                if os.path.lexists(target):
                    os.unlink(target)
                os.symlink(member.linkname, target)
            elif member.islnk():
                link = PurePosixPath(member.linkname.replace("\\", "/"))
                if link.is_absolute() or ".." in link.parts:
                    fail("archive hard link escapes the rootfs", 5)
                link_rel = "/".join(part for part in link.parts if part not in (".", ""))
                source_path = os.path.join(root, *link_rel.split("/"))
                if os.path.commonpath([root, os.path.abspath(source_path)]) != root:
                    fail("archive hard link escapes the rootfs", 5)
                if os.path.lexists(target):
                    os.unlink(target)
                os.link(source_path, target)


def extract_deb(deb_path, rootfs, work):
    data = None
    for name, start, size in ar_entries(deb_path):
        if name.startswith("data.tar"):
            data = (name, start, size)
            break
    if data is None:
        fail("Debian package contains no data archive", 5)
    name, start, size = data
    if name.endswith(".zst"):
        fail("zstd-compressed Debian data archives are not supported", 5)
    segment = work / "data.tar"
    with open(deb_path, "rb") as source, open(segment, "wb") as destination:
        source.seek(start)
        remaining = size
        while remaining > 0:
            chunk = source.read(min(1024 * 1024, remaining))
            if not chunk:
                fail("truncated Debian package", 5)
            destination.write(chunk)
            remaining -= len(chunk)
    if os.path.exists(rootfs):
        shutil.rmtree(rootfs)
    extract_tar(segment, rootfs)


def main(argv):
    options = parse_args(argv)
    rootfs = Path(options["rootfs"])
    work = rootfs.parent / ".upstream-work"
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(mode=0o700, parents=True)
    try:
        homedir = work / "gnupg"
        homedir.mkdir(mode=0o700)
        key_path = work / "key.asc"
        fetch(options["key"], MAX_KEY_BYTES, key_path)
        actual = key_fingerprint(key_path, work, homedir).replace(" ", "").replace(":", "").upper()
        expected = "".join(character for character in options["fingerprint"] if character not in " :").upper()
        if not actual or actual != expected:
            fail("vendor key fingerprint does not match", 4)
        keyring = work / "vendor-keyring.gpg"
        import_keyring(key_path, keyring, homedir)

        source = options["source"]
        inrelease_path = work / "InRelease"
        try:
            fetch(source + "dists/stable/InRelease", MAX_METADATA_BYTES, inrelease_path)
        except SystemExit:
            release = work / "Release"
            signature = work / "Release.gpg"
            fetch(source + "dists/stable/Release", MAX_METADATA_BYTES, release)
            fetch(source + "dists/stable/Release.gpg", MAX_KEY_BYTES, signature)
            result = run_gpg([
                "--homedir", str(homedir), "--no-default-keyring", "--keyring", str(keyring),
                "--trust-model", "always", "--verify", str(signature), str(release),
            ])
            if result.returncode != 0:
                fail("repository signature is invalid", 4)
            release_text = release.read_text("utf-8", "replace")
        else:
            verify_clearsigned(inrelease_path, keyring, homedir)
            release_text = clearsigned_text(inrelease_path)
            if release_text is None:
                fail("repository metadata is not clearsigned", 4)

        digests = release_digests(release_text)
        machine = os.uname().machine
        arch = {"x86_64": "amd64", "amd64": "amd64", "aarch64": "arm64", "arm64": "arm64"}.get(machine, machine)
        candidates = [
            f"main/binary-{arch}/Packages.xz",
            f"main/binary-{arch}/Packages.gz",
            f"main/binary-{arch}/Packages.bz2",
            f"main/binary-{arch}/Packages",
        ]
        chosen = next((path for path in candidates if path in digests), None)
        if chosen is None:
            fail("repository has no package index for this architecture", 5)
        index_path = work / "Packages"
        digest, size = digests[chosen]
        fetch(source + "dists/stable/" + chosen, MAX_METADATA_BYTES, index_path)
        verify_digest(index_path, digest, size)
        index_text = package_index(index_path.read_bytes(), chosen)
        filename, expected_digest, expected_size = find_package(index_text, options["package"])

        deb_path = work / "package.deb"
        fetch(source + filename, MAX_DEB_BYTES, deb_path)
        verify_digest(deb_path, expected_digest, expected_size)
        extract_deb(deb_path, rootfs, work)
        executable = rootfs / options["executable"]
        if not executable.is_file():
            fail(f"package does not contain {options['executable']}", 6)
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main(sys.argv[1:])
