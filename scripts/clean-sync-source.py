#!/usr/bin/env python3
"""Remove obsolete files left behind by the rumahl source sync tool.

The source sync tool only creates/overwrites files and intentionally never
deletes anything. When a checkout has older branch files (for example removed
frontend pages or renamed modules), those leftovers are still picked up by
TypeScript/Vite and break the frontend build.

This script mirrors the current source tree by deleting files that are not
listed in ``scripts/source-sync-manifest.txt`` while protecting build outputs,
caches, generated assets, local secrets and the sync tool itself.

It is called automatically by ``platform-buildroot/image/build.sh`` before the
build. Manual use:

    python3 scripts/clean-sync-source.py --dry-run
    python3 scripts/clean-sync-source.py
"""

from __future__ import annotations

import argparse
import fnmatch
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / "scripts" / "source-sync-manifest.txt"

# Keep in sync with platform-buildroot/scripts/source_sync.py on the build host.
PROTECTED_TOP_LEVEL = {
    "target",
    "buildroot",
    ".git",
    ".rumahl-dev",
    ".rufiles",
    ".source-sync-backup",
    ".local-tools",
    ".impeccable",
    ".vscode",
}
PROTECTED_COMPONENTS = {
    "node_modules",
    "dist",
    "dist-demo",
    "dist-demo-widget",
    "build",
    "publish",
    "coverage",
    "__pycache__",
    ".shots",
    ".vite",
}
PROTECTED_PREFIXES = (
    "assets/upstream",
    "frontend/packages/shell/src/assets",
    "backups",
)
# Local helpers that live on the build machine only and are not part of the
# synced source tree.
LOCAL_FILES = {
    "scripts/pack-source.py",
    "scripts/unpack-source.py",
    "scripts/source_sync.py",
    "scripts/rumahl-sync-tui.py",
    "ca.pem",
    ".DS_Store",
}


def is_protected(rel: str) -> bool:
    parts = rel.split("/")
    if parts[0] in PROTECTED_TOP_LEVEL:
        return True
    if any(part in PROTECTED_COMPONENTS for part in parts):
        return True
    if rel in LOCAL_FILES or rel.startswith("scripts/__pycache__/"):
        return True
    # Process core dumps can appear in any directory after a crash and are
    # never part of the synced source tree.
    if len(parts[-1]) > 5 and parts[-1].startswith("core.") and parts[-1][5:].isdigit():
        return True
    if any(rel == prefix or rel.startswith(prefix + "/") for prefix in PROTECTED_PREFIXES):
        return True
    if len(parts) == 1 and (
        fnmatch.fnmatch(parts[0], "rumahl-local-*")
        or fnmatch.fnmatch(parts[0], "rumahl-os-*.zip*")
    ):
        return True
    if rel.startswith(".env") and not rel.endswith((".example", ".sample", ".template")):
        return True
    return False


def load_manifest() -> set[str]:
    if not MANIFEST.is_file():
        raise SystemExit(f"error: manifest not found: {MANIFEST}")
    entries: set[str] = set()
    for raw in MANIFEST.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        entries.add(line)
    if not entries:
        raise SystemExit(f"error: manifest is empty: {MANIFEST}")
    return entries


def iter_files() -> list[tuple[str, Path]]:
    found: list[tuple[str, Path]] = []
    for current, dirs, files in os.walk(ROOT, followlinks=False):
        rel_dir = Path(current).relative_to(ROOT).as_posix()
        rel_dir = "" if rel_dir == "." else rel_dir
        dirs[:] = sorted(
            name
            for name in dirs
            if not os.path.islink(os.path.join(current, name))
            and not is_protected(f"{rel_dir}/{name}".lstrip("/"))
        )
        for name in sorted(files):
            rel = f"{rel_dir}/{name}".lstrip("/")
            if is_protected(rel):
                continue
            path = Path(current) / name
            if path.is_symlink() or not path.is_file():
                continue
            found.append((rel, path))
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dry-run", "-n", action="store_true", help="list obsolete files without deleting them")
    parser.add_argument("--verbose", "-v", action="store_true", help="list every checked file")
    args = parser.parse_args()

    manifest = load_manifest()
    stale: list[str] = []
    for rel, path in iter_files():
        if rel in manifest:
            if args.verbose:
                print(f"  keep     {rel}")
            continue
        stale.append(rel)
        if not args.dry_run:
            try:
                path.unlink()
            except OSError as error:
                print(f"error: could not remove {rel}: {error}", file=sys.stderr)
                return 1

    if stale:
        action = "Would remove" if args.dry_run else "Removed"
        print(f"{action} {len(stale)} obsolete source file(s):")
        for rel in stale:
            print(f"  - {rel}")
    elif args.verbose:
        print("No obsolete source files found.")
    else:
        print("Source tree matches the sync manifest; no obsolete files.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
