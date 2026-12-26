#!/usr/bin/env python3
"""Tiny private update server for development rumahl OS images.

Place signed `rumahl-update-<version>.tar.zst` bundles (and optional
`rumahl-update-<version>.tar.zst.json` metadata sidecars) in one directory.
The server scans that directory on every request, so a new bundle appears in
Settings -> Updates immediately without restarting the server or reflashing
the device.

Endpoints:
  GET /health          {"ok": true}
  GET /releases.json   GitHub-release-shaped list used by the baked client
  GET /bundles/<name>  the signed bundle itself

The client only accepts a baked private IP URL and enforces that every asset
URL stays on that same origin.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import urllib.parse
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

BUNDLE_PATTERN = re.compile(r"^rumahl-update-(?P<version>.+)\.tar\.zst$")
VERSION_PATTERN = re.compile(r"^(?P<major>\d+)\.(?P<minor>\d+)\.(?P<patch>\d+)(?P<suffix>[-+].+)?$")


def version_key(version: str) -> tuple[int, int, int, str]:
    match = VERSION_PATTERN.match(version)
    if not match:
        return (0, 0, 0, version)
    return (
        int(match.group("major")),
        int(match.group("minor")),
        int(match.group("patch")),
        match.group("suffix") or "",
    )


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def load_metadata(bundle: Path) -> dict:
    sidecar = bundle.with_name(bundle.name + ".json")
    if not sidecar.is_file():
        return {}
    try:
        value = json.loads(sidecar.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        print(f"ignoring invalid metadata sidecar {sidecar}", file=sys.stderr)
        return {}
    return value if isinstance(value, dict) else {}


def releases_for(directory: Path) -> list[dict]:
    releases: list[dict] = []
    for bundle in sorted(directory.iterdir()):
        if not bundle.is_file() or bundle.name.startswith("."):
            continue
        match = BUNDLE_PATTERN.match(bundle.name)
        if not match:
            continue
        version = match.group("version")
        if not VERSION_PATTERN.match(version):
            continue
        metadata = load_metadata(bundle)
        channel = metadata.get("channel") if metadata.get("channel") in ("stable", "beta", "dev") else "stable"
        if "beta" in version or "rc" in version:
            channel = "beta"
        prerelease = bool(metadata.get("prerelease", channel == "beta"))
        title = metadata.get("title") or metadata.get("name") or f"rumahl OS {version} (development)"
        notes = metadata.get("body") or metadata.get("notes") or f"Development update {version}."
        quoted = urllib.parse.quote(bundle.name)
        releases.append(
            {
                "tag_name": f"v{version}",
                "name": str(title),
                "body": str(notes),
                "draft": False,
                "prerelease": prerelease,
                "assets": [
                    {
                        "name": bundle.name,
                        "browser_download_url": f"/bundles/{quoted}",
                        "size": bundle.stat().st_size,
                        "digest": f"sha256:{sha256_file(bundle)}",
                    }
                ],
            }
        )
    releases.sort(key=lambda release: version_key(release["tag_name"].lstrip("v")), reverse=True)
    return releases


class Handler(BaseHTTPRequestHandler):
    server_version = "rumahl-dev-update/1"

    @property
    def directory(self) -> Path:
        return self.server.directory  # type: ignore[attr-defined]

    def log_message(self, format: str, *args: object) -> None:
        print(f"{self.address_string()} {format % args}", file=sys.stderr)

    def send_json(self, status: HTTPStatus, value: object) -> None:
        body = json.dumps(value).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def send_bundle(self, name: str, head_only: bool) -> None:
        if "/" in name or "\\" in name or name.startswith(".") or not BUNDLE_PATTERN.match(name):
            self.send_json(HTTPStatus.NOT_FOUND, {"error": "not-found"})
            return
        path = self.directory / name
        try:
            metadata = path.stat()
        except OSError:
            self.send_json(HTTPStatus.NOT_FOUND, {"error": "not-found"})
            return
        if not path.is_file():
            self.send_json(HTTPStatus.NOT_FOUND, {"error": "not-found"})
            return
        self.send_response(HTTPStatus.OK)
        self.send_header("Content-Type", "application/zstd")
        self.send_header("Content-Disposition", f'attachment; filename="{name}"')
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(metadata.st_size))
        self.end_headers()
        if head_only:
            return
        with path.open("rb") as stream:
            while True:
                chunk = stream.read(1024 * 1024)
                if not chunk:
                    break
                try:
                    self.wfile.write(chunk)
                except (BrokenPipeError, ConnectionResetError):
                    return

    def do_GET(self) -> None:
        self.route(head_only=False)

    def do_HEAD(self) -> None:
        self.route(head_only=True)

    def route(self, head_only: bool) -> None:
        parsed = urllib.parse.urlsplit(self.path)
        if parsed.path == "/health":
            self.send_json(HTTPStatus.OK, {"ok": True})
            return
        if parsed.path in ("/releases.json", "/releases"):
            self.send_json(HTTPStatus.OK, releases_for(self.directory))
            return
        if parsed.path == "/":
            self.send_json(
                HTTPStatus.OK,
                {"service": "rumahl-development-update-server", "releases": "/releases.json"},
            )
            return
        if parsed.path.startswith("/bundles/"):
            name = urllib.parse.unquote(parsed.path[len("/bundles/"):])
            self.send_bundle(name, head_only)
            return
        self.send_json(HTTPStatus.NOT_FOUND, {"error": "not-found"})


class Server(ThreadingHTTPServer):
    daemon_threads = True
    allow_reuse_address = True

    def __init__(self, address: tuple[str, int], directory: Path) -> None:
        super().__init__(address, Handler)
        self.directory = directory  # type: ignore[attr-defined]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", type=Path, default=Path("updates"),
                        help="directory containing rumahl-update-*.tar.zst bundles")
    parser.add_argument("--host", default="0.0.0.0", help="listen address (default: 0.0.0.0)")
    parser.add_argument("--port", type=int, default=3400, help="listen port (default: 3400)")
    args = parser.parse_args(argv)
    directory = args.directory.resolve()
    if not directory.is_dir():
        parser.error(f"bundle directory does not exist: {directory}")
    server = Server((args.host, args.port), directory)
    print(
        f"Serving rumahl development updates from {directory} on http://{args.host}:{args.port}",
        flush=True,
    )
    print(f"Point a dev image at http://<this-host>:{args.port} with --update-server.", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
