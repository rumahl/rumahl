#!/usr/bin/env python3
"""Real HTTPS gateway/SSR/process-restart acceptance test. No container mocks.

Build the Rust service and frontend first. Requires node, nginx and openssl.
Only loopback listeners and ephemeral state/certificates are used.
"""
import base64
import contextlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.parse

REPO = Path(__file__).resolve().parents[3]
BINARY = Path(os.environ.get("RUMAHL_SERVICE_BIN", REPO / "target/debug/rumahl-platform-service")).resolve()
NGINX = os.environ.get("NGINX_BIN", "nginx")
NODE = os.environ.get("NODE_BIN", "node")


def wait_for(check, process):
    for _ in range(150):
        if process.poll() is not None:
            raise RuntimeError("service exited before becoming ready")
        try:
            if check():
                return
        except (OSError, http.client.HTTPException):
            pass
        time.sleep(0.05)
    raise RuntimeError("service did not become ready")


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def run():
    with tempfile.TemporaryDirectory(prefix="rumahl-shell-") as temporary, contextlib.ExitStack() as stack:
        root = Path(temporary)
        root.chmod(0o700)
        for name in ["state", "gateway", "renderer", "nginx", "home"]:
            (root / name).mkdir(mode=0o700)
        log = stack.enter_context((root / "process.log").open("w+"))
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        origin = f"https://localhost:{port}"
        key, cert = root / "key.pem", root / "cert.pem"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost,DNS:*.apps.localhost",
                        "-keyout", str(key), "-out", str(cert)], check=True, stdout=log, stderr=log)
        context = ssl.create_default_context(cafile=str(cert))
        blocklist = root / "blocked.txt"
        blocklist.write_text("this password is forbidden\n")
        env = dict(os.environ, RUMAHL_STATE_DIR=str(root / "state"), RUMAHL_HOME_ROOT=str(root / "home"), RUMAHL_PUBLIC_ORIGIN=origin,
                   RUMAHL_GATEWAY_SOCKET=str(root / "gateway/http.sock"), RUMAHL_GATEWAY_SOCKET_ACCESS="owner",
                   RUMAHL_SSR_SOCKET=str(root / "renderer/ssr.sock"), RUMAHL_SSR_SOCKET_ACCESS="owner",
                   RUMAHL_CLIENT_BUILD=str(REPO / "frontend/packages/shell/dist/build-id.json"),
                   RUMAHL_APP_HOST_SUFFIX="apps.localhost", RUMAHL_PASSWORD_BLOCKLIST=str(blocklist), RUMAHL_LOCALE="en", NODE_ENV="production")
        passwords = {name: secrets.token_urlsafe(30) for name in ["alice", "bob"]}
        for name, password in passwords.items():
            subprocess.run([str(BINARY), "provision-account", name, name.title(), "--password-stdin"],
                           input=password.encode(), env=env, check=True, stdout=log, stderr=log)

        def launch(command, **kwargs):
            process = subprocess.Popen(command, env=env, stdout=log, stderr=log, **kwargs)
            stack.callback(stop, process)
            return process

        # Use a fresh deployment tree with no node_modules to prove SSR is bundled.
        staged = root / "image"
        subprocess.run(["python3", str(REPO / "platform-buildroot/deployment/stage.py"), "--binary", str(BINARY),
                        "--output", str(staged)], check=True, stdout=log, stderr=log)
        renderer = launch([NODE, str(staged / "usr/share/rumahl/frontend/packages/ssr/server.js")])
        wait_for(lambda: (root / "renderer/ssr.sock").exists(), renderer)
        gateway = launch([str(BINARY), "serve"])
        wait_for(lambda: (root / "gateway/http.sock").exists(), gateway)
        # Adapt only deployment paths, hostname and loopback port in the shipped config.
        site = (REPO / "platform-buildroot/nginx/rumahl.conf").read_text()
        replacements = {
            "listen 80;\n": "",
            "listen 443 ssl;": f"listen 127.0.0.1:{port} ssl;",
            "rumahl.home.arpa": "localhost",
            r"rumahl\.home\.arpa": "localhost",
            "/run/rumahl-platform/gateway.sock": str(root / "gateway/http.sock"),
            "/etc/rumahl/tls/fullchain.pem": str(cert),
            "/etc/rumahl/tls/key.pem": str(key),
            "/usr/share/rumahl/frontend/packages/shell/dist": str(staged / "usr/share/rumahl/frontend/packages/shell/dist"),
            "/usr/share/rumahl/boot.html": str(staged / "usr/share/rumahl/boot.html"),
            "/usr/share/rumahl/error.html": str(staged / "usr/share/rumahl/error.html"),
            "/etc/nginx/rumahl-proxy.inc": str(root / "proxy.inc"),
            "/etc/nginx/rumahl-host-check.inc": str(root / "host-check.inc"),
            "/run/nginx/rumahl-http-redirect.inc": str(root / "rumahl-http-redirect.inc"),
        }
        for old, new in replacements.items():
            site = site.replace(old, new)
        (root / "proxy.inc").write_text((REPO / "platform-buildroot/nginx/rumahl-proxy.inc").read_text())
        (root / "host-check.inc").write_text((REPO / "platform-buildroot/nginx/rumahl-host-check.inc").read_text())
        (root / "rumahl-http-redirect.inc").write_text("# HTTP stays available on port 80.\n")
        # The image generates this map at boot (rumahl-hosts.sh) and includes it
        # before rumahl.conf; mirror that so the shipped config validates.
        (root / "rumahl-hosts.inc").write_text(
            "map $host $rumahl_shell_host_ok {\n"
            "    default 0;\n"
            "    localhost 1;\n"
            "    127.0.0.1 1;\n"
            "}\n"
        )
        config = root / "nginx.conf"
        config.write_text(f'''daemon off;
master_process off;
pid {root}/nginx.pid;
error_log {root}/nginx-error.log warn;
events {{ worker_connections 64; }}
http {{
    types {{ text/css css; application/javascript js; }}
    client_body_temp_path {root}/nginx/body;
    proxy_temp_path {root}/nginx/proxy;
    fastcgi_temp_path {root}/nginx/fastcgi;
    uwsgi_temp_path {root}/nginx/uwsgi;
    scgi_temp_path {root}/nginx/scgi;
    include {root}/rumahl-hosts.inc;
    {site}
}}
''')
        subprocess.run([NGINX, "-t", "-p", str(root), "-c", str(config)], check=True, stdout=log, stderr=log)
        edge = launch([NGINX, "-p", str(root), "-c", str(config)])

        def request(path, method="GET", body=None, cookie=None, request_origin=None, json_body=None, binary_body=None, host=None):
            connection = http.client.HTTPSConnection("localhost", port, context=context, timeout=10)
            headers = {}
            if host:
                headers["Host"] = host
            if body is not None:
                headers["Content-Type"] = "application/x-www-form-urlencoded"
                body = urllib.parse.urlencode(body)
            if json_body is not None:
                headers["Content-Type"] = "application/json"
                body = json.dumps(json_body)
            if binary_body is not None:
                headers["Content-Type"] = "application/octet-stream"
                body = binary_body
            if cookie:
                headers["Cookie"] = cookie
            if request_origin:
                headers["Origin"] = request_origin
            connection.request(method, path, body, headers)
            response = connection.getresponse()
            raw_headers = response.getheaders()
            response_headers = {key.lower(): value for key, value in raw_headers}
            set_cookies = [value for key, value in raw_headers if key.lower() == "set-cookie"]
            if set_cookies:
                response_headers["set-cookie"] = set_cookies
            result = response.status, response_headers, response.read()
            connection.close()
            return result

        try:
            def login_ready():
                status, _, page = request("/login")
                return status == 200 and b"login-screen" in page
            wait_for(login_ready, edge)
            # Switching accounts or checking the sign-in page must not consume
            # the credential rate limit (the setup restart check polls too).
            for _ in range(16):
                assert request("/login")[0] == 200
            status, headers, body = request("/assets/missing.js")
            assert status == 404 and headers["content-type"].startswith("text/html")
            assert b"data-rumahl-error" in body and b"rumahl OS" in body
            assert headers["cache-control"] == "no-store"
            assert "default-src 'none'" in headers["content-security-policy"]
            status, _, body = request("/", "POST", binary_body=b"x" * 20000, request_origin=origin)
            assert status == 413 and b"data-rumahl-error" in body
            status, _, body = request("/", host="foreign.test")
            assert status == 421 and b"data-rumahl-error" in body
            assert request("/")[0] == 303
            assert request("/api/v1/shell/snapshot")[0] == 401
            deep_redirect = request("/app/app-manager?mode=launcher")
            assert deep_redirect[0] == 303 and "next=" in deep_redirect[1]["location"]
            assert request("/api/missing")[0] == 404
            assert request("/login", "POST", {"username": "alice", "password": passwords["alice"]}, request_origin="https://foreign.test")[0] == 403
            cookies = {}
            for name in passwords:
                status, headers, _ = request("/login", "POST", {"username": name, "password": passwords[name]}, request_origin=origin)
                assert status == 303
                set_cookies = headers["set-cookie"]
                cookie = next(
                    value for value in set_cookies
                    if not value.startswith(("rumahl_session=;", "__Host-rumahl_session=;"))
                )
                assert all(flag in cookie for flag in ["Secure", "HttpOnly", "SameSite=Lax", "Path=/"])
                cookies[name] = cookie.split(";", 1)[0]
                status, headers, body = request("/", cookie=cookies[name])
                assert status == 200, f"shell returned {status}: {body[:200]!r}"
                assert name.title().encode() in body, "SSR omitted authenticated display name"
                assert headers["cache-control"] == "private, no-store"
                assert b'data-shell-ssr="1"' in body and b'id="rumahl-shell-snapshot"' in body
                assert passwords[name].encode() not in body and cookies[name].encode() not in body
                for asset in re.findall(rb'(?:src|href)="(/(?:assets|shell/themes)/[^\"]+)"', body):
                    status, asset_headers, _ = request(asset.decode())
                    assert status == 200 and "immutable" in asset_headers["cache-control"]
                snapshot = json.loads(request("/api/v1/shell/snapshot", cookie=cookies[name])[2])
                assert snapshot["user"]["displayName"] == name.title()
                assert snapshot["systemStatus"]["installedAppCount"] == 0
            code, _, deep_html = request("/app/app-manager?mode=launcher", cookie=cookies["alice"])
            assert code == 200 and b'data-shell-mode="desktop"' in deep_html
            assert b'data-window-id="app:app-manager"' in deep_html
            code, _, deep_html = request("/app/app-manager", cookie=cookies["alice"])
            assert code == 200 and b'data-window-id="app:app-manager"' in deep_html
            print("PASS: trusted HTTPS, login, isolated SQLite users, SSR and immutable assets", flush=True)
            # Credential submissions still have a per-IP burst guard, and its
            # 429 response is the branded edge page rather than nginx default.
            for _ in range(24):
                status, headers, body = request("/api/v1/setup/complete", "POST", request_origin=origin, json_body={})
                if status == 429:
                    assert headers["content-type"].startswith("text/html")
                    assert b"data-rumahl-error" in body
                    assert "default-src 'none'" in headers["content-security-policy"]
                    break
                assert status == 400, status
            else:
                raise AssertionError("nginx credential rate limit did not trigger")
            print("PASS: edge error pages and credential burst guard", flush=True)
            fixture = REPO / "target/debug/examples/app_host_fixture"
            subprocess.run([str(fixture), "seed", str(root / "state"), "alice"], check=True)
            catalog = json.loads(request("/api/v1/shell/apps", cookie=cookies["alice"])[2])
            assert len(catalog["apps"]) == 1
            assert json.loads(request("/api/v1/shell/apps", cookie=cookies["bob"])[2])["apps"] == []
            status, _, descriptor = request("/api/v1/shell/apps/com.rumahl.host-test/launch", "POST", cookie=cookies["alice"], request_origin=origin, json_body={"installationId": catalog["apps"][0]["installationId"]})
            assert status == 200
            frame = urllib.parse.urlsplit(json.loads(descriptor)["frameUrl"])
            def app_request(path):
                connection = http.client.HTTPConnection(frame.hostname, port, timeout=10)
                connection.sock = context.wrap_socket(socket.create_connection(("127.0.0.1", port)), server_hostname=frame.hostname)
                connection.request("GET", path, headers={"Cookie": cookies["alice"]})
                response = connection.getresponse()
                result = response.status, dict(response.getheaders()), response.read()
                connection.close()
                return result
            status, headers, asset = app_request(frame.path)
            assert status == 200 and b"Host test" in asset
            assert "sandbox allow-scripts" in headers["content-security-policy"]
            assert "no-store" in headers["cache-control"]
            assert app_request("/api/v1/shell/snapshot")[0] == 404
            subprocess.run([str(fixture), "revoke", str(root / "state")], check=True)
            assert app_request(frame.path)[0] == 404
            print("PASS: production nginx wildcard TLS, authorized catalog, isolated app host and revocation", flush=True)
            # The shipped edge must accept document uploads beyond its default 16 KiB cap.
            document = b"personal document\n" * 4096
            assert request("/api/v1/files?parent=root&name=sample.txt&directory=false", "POST", cookie=cookies["alice"], request_origin=origin, binary_body=document)[0] == 204
            documents = json.loads(request("/api/v1/files?parent=root", cookie=cookies["alice"])[2])
            sample = next(item for item in documents if item["name"] == "sample.txt")
            content_path = "/api/v1/files/content?id=" + sample["id"]
            assert request(content_path, cookie=cookies["alice"])[2] == document
            assert request(content_path, cookie=cookies["bob"])[0] == 404
            assert request(content_path, cookie=cookies["alice"])[1]["content-disposition"].startswith("attachment;")
            # The Files address bar resolves a canonical rumahl path; a host
            # path or traversal never becomes a file access.
            resolved_path = "/api/v1/shell/fs/resolve?path=%2Fuser%2Falice%2Fsample.txt&device=00000000-0000-4000-8000-000000000001"
            resolved = json.loads(request(resolved_path, cookie=cookies["alice"])[2])
            assert resolved["path"] == "/user/alice/sample.txt"
            assert resolved["uri"] == "/user/alice/sample.txt"
            assert resolved["directory"] is False and resolved["writable"] is True
            assert resolved["id"] == sample["id"]
            assert resolved["trail"][0]["id"] == sample["id"]
            # Another account's home is never resolvable from a session.
            assert request("/api/v1/shell/fs/resolve?path=%2Fuser%2Fbob%2Fsample.txt&device=00000000-0000-4000-8000-000000000001", cookie=cookies["alice"])[0] == 403
            assert request("/api/v1/shell/fs/resolve?path=%2Fuser%2Falice%2F..%2F..%2Fetc&device=00000000-0000-4000-8000-000000000001", cookie=cookies["alice"])[0] == 400
            assert request("/api/v1/shell/fs/resolve?path=%2Fetc%2Fpasswd&device=00000000-0000-4000-8000-000000000001", cookie=cookies["alice"])[0] == 400
            print("PASS: production document upload limits, download and owner isolation", flush=True)
            preferences_path = "/api/v1/shell/preferences?device=00000000-0000-4000-8000-000000000001"
            settings = json.loads(request(preferences_path, cookie=cookies["alice"])[2])
            status, _, result = request(preferences_path, "PUT", cookie=cookies["alice"], request_origin=origin,
                                       json_body={"settingsVersion": 1, "revision": settings["revision"], "scope": "user", "key": "shell.mode", "value": "launcher"})
            assert status == 200 and json.loads(result)["effective"]["shellMode"] == "launcher"

            stop(gateway)
            (root / "gateway/http.sock").unlink()
            gateway = launch([str(BINARY), "serve"])
            def snapshot_ready():
                status, headers, _ = request("/api/v1/shell/snapshot", cookie=cookies["alice"])
                return status == 200 and headers.get("content-type", "").startswith("application/json")
            wait_for(snapshot_ready, gateway)
            assert json.loads(request(preferences_path, cookie=cookies["alice"])[2])["effective"]["shellMode"] == "launcher"
            assert json.loads(request(preferences_path, cookie=cookies["bob"])[2])["effective"]["shellMode"] == "desktop"
            assert request(content_path, cookie=cookies["alice"])[2] == document
            print("PASS: user preferences survive process restart and remain isolated", flush=True)
            # Real authenticated WebSocket: logout must notify an already open tab.
            ws = context.wrap_socket(socket.create_connection(("127.0.0.1", port)), server_hostname="localhost")
            stack.callback(ws.close)
            ws.settimeout(40)
            key = base64.b64encode(secrets.token_bytes(16)).decode()
            ws.sendall((f"GET /api/v1/shell/events HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: {origin}\r\n"
                        f"Cookie: {cookies['alice']}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
                        f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
            handshake = b""
            while b"\r\n\r\n" not in handshake:
                handshake += ws.recv(1)
            assert b"101 Switching Protocols" in handshake
            assert request("/logout", "POST", cookie=cookies["alice"], request_origin=origin)[0] == 303
            def receive_exact(length):
                result = b""
                while len(result) < length:
                    part = ws.recv(length - len(result))
                    assert part, "WebSocket closed before revocation notification"
                    result += part
                return result
            header = receive_exact(2)
            assert header[0] & 0x0F == 1 and header[1] & 0x80 == 0
            length = header[1] & 0x7F
            if length == 126:
                length = int.from_bytes(receive_exact(2), "big")
            assert length < 1024
            assert b"session_revoked" in receive_exact(length)
            stop(gateway)
            (root / "gateway/http.sock").unlink()
            gateway = launch([str(BINARY), "serve"])
            def bob_snapshot_ready():
                status, headers, _ = request("/api/v1/shell/snapshot", cookie=cookies["bob"])
                return status == 200 and headers.get("content-type", "").startswith("application/json")
            wait_for(bob_snapshot_ready, gateway)
            assert request("/api/v1/shell/snapshot", cookie=cookies["alice"])[0] == 401
            print("PASS: process restart preserves sessions; logout survives restart and notifies open tabs", flush=True)
            stop(renderer)
            assert request("/", cookie=cookies["bob"])[0] == 503
            assert request("/recovery")[0] == 200
            assert request("/login")[0] == 200
            print("PASS: renderer failure leaves login and independent recovery available", flush=True)
        except Exception:
            # Process logs contain no passwords, cookies or HTTP request URLs.
            log.flush()
            log.seek(0)
            print(log.read()[-6000:])
            raise


if __name__ == "__main__":
    run()
