#!/usr/bin/env python3
"""Package a theme source directory into an installable ZIP.

A theme package is a ZIP whose root contains `theme.json` plus the files it
references (`styles.css`, `code.js`, optional preview image).

Usage:
    scripts/package-theme.py <source-dir> <out.zip>
"""

from __future__ import annotations

import sys
import zipfile
from pathlib import Path

def main() -> int:
    if len(sys.argv) != 3:
        print("usage: scripts/package-theme.py <source-dir> <out.zip>", file=sys.stderr)
        return 2
    source = Path(sys.argv[1]).expanduser().resolve()
    output = Path(sys.argv[2]).expanduser().resolve()
    if not (source / "theme.json").is_file():
        print(f"no theme.json in {source}", file=sys.stderr)
        return 1
    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for path in sorted(source.rglob("*")):
            if not path.is_file() or path.name.startswith(".") or path.suffix == ".zip":
                continue
            archive.write(path, path.relative_to(source).as_posix())
    print(f"packed {source} -> {output} ({output.stat().st_size / 1024:.0f} KB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
