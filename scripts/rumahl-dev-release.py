#!/usr/bin/env python3
"""Create the next signed development update bundle from the current image.

The script copies the built rootfs, patches /etc/rumahl/os-version to the next
version, signs a bundle with the development update key and writes the dev
update-server sidecar. It does not rebuild the source tree; run
platform-buildroot/image/build.sh first when source files changed.

Examples:
  scripts/rumahl-dev-release.py --output-dir /home/kaimdt/rumahl-update-dev/bundles \
      --keystore /home/kaimdt/rumahl-update-dev/key.json
  scripts/rumahl-dev-release.py --version 1.0.3 --min-installed-version 1.0.2 \
      --title "rumahl OS 1.0.3 (Dev-Test)" --body "..." \
      --rootfs buildroot/uefi-output/images/rootfs.ext2 \
      --kernel buildroot/uefi-output/images/bzImage-a \
      --keystore /home/kaimdt/rumahl-update-dev/key.json \
      --output-dir /home/kaimdt/rumahl-update-dev/bundles
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

VERSION_RE = re.compile(r"^(\d+)\.(\d+)\.(\d+)$")
BUNDLE_RE = re.compile(r"^rumahl-update-(\d+\.\d+\.\d+)\.tar\.zst$")


def parse_version(value: str) -> tuple[int, int, int]:
    match = VERSION_RE.fullmatch(value.strip().lstrip("vV"))
    if not match:
        raise SystemExit(f"invalid version {value!r}; expected major.minor.patch")
    return tuple(int(part) for part in match.groups())  # type: ignore[return-value]


def format_version(parts: tuple[int, int, int]) -> str:
    return ".".join(str(part) for part in parts)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def existing_versions(directory: Path) -> list[tuple[int, int, int, str]]:
    found: list[tuple[int, int, int, str]] = []
    if not directory.is_dir():
        return found
    for entry in directory.iterdir():
        match = BUNDLE_RE.fullmatch(entry.name)
        if entry.is_file() and match:
            found.append((*parse_version(match.group(1)), match.group(1)))
    found.sort()
    return found


def run(command: list[str], **kwargs: object) -> subprocess.CompletedProcess[bytes]:
    result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE, **kwargs)
    if result.returncode != 0:
        detail = result.stderr.decode("utf-8", "replace").strip()
        raise SystemExit(f"command failed: {' '.join(command)}\n{detail}")
    return result


def patch_os_version(rootfs: Path, version: str) -> None:
    work = rootfs.parent
    version_file = work / "os-version.tmp"
    version_file.write_text(version + "\n", encoding="utf-8")
    debugfs = shutil.which("debugfs") or "/usr/sbin/debugfs"
    if not Path(debugfs).exists() and not shutil.which("debugfs"):
        raise SystemExit("debugfs is required to patch /etc/rumahl/os-version")
    # debugfs returns non-zero when removing a missing file; ignore that case.
    subprocess.run(
        [debugfs, "-w", "-R", "rm /etc/rumahl/os-version", str(rootfs)],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False,
    )
    run([debugfs, "-w", "-R", f"write {version_file} /etc/rumahl/os-version", str(rootfs)])
    run([debugfs, "-w", "-R", "set_inode_field /etc/rumahl/os-version mode 0100644", str(rootfs)])
    version_file.unlink(missing_ok=True)
    result = run([debugfs, "-R", "cat /etc/rumahl/os-version", str(rootfs)])
    if result.stdout.decode("utf-8", "replace").strip() != version:
        raise SystemExit("failed to patch /etc/rumahl/os-version")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--version", help="version to create (default: next patch after highest existing bundle)")
    parser.add_argument("--min-installed-version", help="minimum installed version (default: previous highest bundle version)")
    parser.add_argument("--channel", choices=("stable", "beta"), default="stable")
    parser.add_argument("--rootfs", type=Path, default=Path("buildroot/uefi-output/images/rootfs.ext2"))
    parser.add_argument("--kernel", type=Path, default=Path("buildroot/uefi-output/images/bzImage-a"))
    parser.add_argument("--keystore", type=Path, required=True)
    parser.add_argument("--bundle-builder", type=Path, help="rumahl-update-bundle binary (default: target/debug/rumahl-update-bundle)")
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--schema-version", type=int, default=2)
    parser.add_argument("--min-schema-version", type=int, default=1)
    parser.add_argument("--title")
    parser.add_argument("--body")
    args = parser.parse_args(argv)

    output_dir = args.output_dir.resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    versions = existing_versions(output_dir)
    highest = versions[-1] if versions else None
    if args.version:
        version = format_version(parse_version(args.version))
    elif highest:
        major, minor, patch, _ = highest
        version = format_version((major, minor, patch + 1))
    else:
        version = "1.0.2"
    if args.min_installed_version:
        min_installed = format_version(parse_version(args.min_installed_version))
    elif highest:
        min_installed = highest[3]
    else:
        min_installed = "0.1.0"
    if parse_version(min_installed) >= parse_version(version):
        raise SystemExit("minimum installed version must be lower than the new version")

    rootfs = args.rootfs.resolve()
    kernel = args.kernel.resolve()
    keystore = args.keystore.resolve()
    for path in (rootfs, kernel, keystore):
        if not path.is_file():
            raise SystemExit(f"missing input {path}")
    if args.bundle_builder:
        builder = args.bundle_builder.resolve()
    else:
        builder = Path("target/debug/rumahl-update-bundle").resolve()
        if not builder.is_file():
            run(["cargo", "build", "--locked", "-p", "rumahl-app-packages", "--bin", "rumahl-update-bundle"])
    if not builder.is_file():
        raise SystemExit(f"update bundle builder not found: {builder}")

    output = output_dir / f"rumahl-update-{version}.tar.zst"
    if output.exists():
        raise SystemExit(f"bundle already exists: {output}")

    work = Path(tempfile.mkdtemp(prefix=".rumahl-dev-release-", dir=str(output_dir.parent)))
    try:
        patched_rootfs = work / "rootfs.ext2"
        subprocess.run(["cp", "--sparse=always", str(rootfs), str(patched_rootfs)], check=True)
        patch_os_version(patched_rootfs, version)
        run([
            str(builder),
            "--version", version,
            "--rootfs", str(patched_rootfs),
            "--kernel", str(kernel),
            "--keystore", str(keystore),
            "--output", str(output),
            "--schema-version", str(args.schema_version),
            "--min-schema-version", str(args.min_schema_version),
            "--min-installed-version", min_installed,
            "--channel", args.channel,
        ])
        sidecar = output.with_name(output.name + ".json")
        sidecar.write_text(json.dumps({
            "title": args.title or f"rumahl OS {version} (Dev-Test)",
            "body": args.body or f"Development update {version}.",
            "channel": args.channel,
            "prerelease": args.channel == "beta",
        }, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        digest = sha256_file(output)
    except BaseException:
        output.unlink(missing_ok=True)
        raise
    finally:
        shutil.rmtree(work, ignore_errors=True)
    print(f"Created {output}")
    print(f"Version {version}, minimum installed {min_installed}, channel {args.channel}")
    print(f"Size {output.stat().st_size} bytes, SHA-256 {digest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
