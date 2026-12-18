"""Offline checks for the rumahl OS fallback web server."""

import http.client
import importlib.util
import os
from pathlib import Path
import shutil
import socket
import ssl
import subprocess
import tempfile
import threading
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "deployment/rumahl-web-guard.py"


class GatewayStub:
    def __init__(self, path):
        self.path = path
        self.stop = threading.Event()
        self.requests = []
        self.socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            self.socket.bind(str(path))
            self.socket.listen(8)
            self.socket.settimeout(0.1)
        except Exception:
            self.socket.close()
            raise
        self.thread = threading.Thread(target=self.serve, daemon=True)
        self.thread.start()

    def serve(self):
        while not self.stop.is_set():
            try:
                connection, _ = self.socket.accept()
            except socket.timeout:
                continue
            except OSError:
                break
            with connection:
                data = b""
                while b"\r\n\r\n" not in data:
                    chunk = connection.recv(4096)
                    if not chunk:
                        return
                    data += chunk
                head, body = data.split(b"\r\n\r\n", 1)
                lines = head.decode("latin1").split("\r\n")
                self.requests.append(lines)
                length = 0
                for line in lines[1:]:
                    if line.lower().startswith("content-length:"):
                        length = int(line.split(":", 1)[1].strip())
                while len(body) < length:
                    chunk = connection.recv(4096)
                    if not chunk:
                        break
                    body += chunk
                reply = b"gateway:" + body if length else b"hello gateway"
                connection.sendall(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n"
                    b"Content-Length: " + str(len(reply)).encode() + b"\r\n"
                    b"Set-Cookie: a=1\r\nSet-Cookie: b=2\r\n\r\n" + reply
                )

    def close(self):
        self.stop.set()
        try:
            self.socket.close()
        except OSError:
            pass
        self.thread.join(timeout=2)


class WebGuardTests(unittest.TestCase):
    def setUp(self):
        # Unix socket paths are short on Linux; avoid the long repository path.
        preferred = Path("/tmp/opencode")
        self.temp = tempfile.TemporaryDirectory(
            prefix="rumahl-web-guard-",
            dir=str(preferred) if preferred.is_dir() else None,
        )
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def load_guard(self, gateway_socket):
        static = self.root / "dist"
        (static / "assets").mkdir(parents=True, exist_ok=True)
        (static / "assets" / "app.js").write_text('console.log("ok");', encoding="utf-8")
        boot = self.root / "boot.html"
        boot.write_text("<h1>boot</h1>", encoding="utf-8")
        status = self.root / "status.json"
        status.write_text('{"mode":"fallback"}\n', encoding="utf-8")
        values = {
            "RUMAHL_GATEWAY_SOCKET": str(gateway_socket),
            "RUMAHL_WEB_GUARD_STATIC_ROOT": str(static),
            "RUMAHL_WEB_GUARD_BOOT_PAGE": str(boot),
            "RUMAHL_WEB_GUARD_STATUS": str(status),
            "RUMAHL_WEB_GUARD_LIFECYCLE": str(self.root / "lifecycle.json"),
            "RUMAHL_WEB_GUARD_RECOVERY_PAGE": str(self.root / "recovery.html"),
            "RUMAHL_WEB_GUARD_RECOVERY_SCRIPT": str(self.root / "recovery.js"),
            "RUMAHL_WEB_GUARD_RECOVERY_I18N": str(self.root / "rre-i18n.json"),
            "RUMAHL_WEB_GUARD_RECOVERY_WALLPAPER": str(self.root / "wallpaper.jpg"),
            "RUMAHL_WEB_GUARD_RECOVERY_ICON_SVG": str(self.root / "icon.svg"),
            "RUMAHL_WEB_GUARD_RECOVERY_ICON_PNG": str(self.root / "icon-512.png"),
            "RUMAHL_WEB_GUARD_RECOVERY_ASSET_ROOT": str(self.root / "recovery-assets"),
            "RUMAHL_RECOVERY_AUTH_FILE": str(self.root / "recovery-auth.json"),
            "RUMAHL_WEB_GUARD_RECOVERY_SETTINGS": str(self.root / "recovery-settings.json"),
            "RUMAHL_WEB_GUARD_RECOVERY_SOCKET": str(self.root / "recovery.sock"),
            "RUMAHL_WEB_GUARD_CMDLINE": str(self.root / "cmdline"),
            "RUMAHL_WEB_GUARD_PLATFORM_BINARY": str(self.root / "rumahl-platform-service"),
            "RUMAHL_DEVICE_HOSTS_FILE": str(self.root / "hosts"),
        }
        previous = {name: os.environ.get(name) for name in values}
        os.environ.update(values)
        try:
            spec = importlib.util.spec_from_file_location(
                "rumahl_web_guard", SCRIPT
            )
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
        finally:
            for name, value in previous.items():
                if value is None:
                    os.environ.pop(name, None)
                else:
                    os.environ[name] = value
        module.STATIC_ROOT = static
        module.BOOT_PAGE = boot
        module.STATUS_FILE = status
        module.LIFECYCLE_FILE = self.root / "lifecycle.json"
        return module

    def test_fallback_proxies_gateway_and_serves_assets(self):
        gateway = GatewayStub(self.root / "gateway.sock")
        self.addCleanup(gateway.close)
        guard = self.load_guard(gateway.path)
        controller = guard.FallbackController()
        server = guard.create_server(0)
        port = server.server_address[1]
        controller.add(server, port)
        self.addCleanup(controller.stop)

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request("GET", "/assets/app.js")
        response = connection.getresponse()
        self.assertEqual(response.status, 200)
        self.assertEqual(response.read(), b'console.log("ok");')
        self.assertEqual(response.getheader("X-Rumahl-Web-Fallback"), "1")
        connection.close()

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request(
            "POST",
            "/api/test?x=1",
            body=b"payload",
            headers={"Host": "rumahl.local", "Cookie": "a=b"},
        )
        response = connection.getresponse()
        self.assertEqual(response.status, 200)
        self.assertEqual(response.read(), b"gateway:payload")
        self.assertEqual(response.getheaders().count(("Set-Cookie", "a=1")), 1)
        connection.close()
        head = "\n".join(gateway.requests[-1])
        self.assertIn("POST /api/test?x=1 HTTP/1.1", head)
        self.assertIn("Host: rumahl.local", head)
        self.assertIn("Cookie: a=b", head)
        self.assertIn("X-Forwarded-Proto: http", head)
        self.assertIn("X-Real-IP: 127.0.0.1", head)
        self.assertNotIn("X-User-Id", head)

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request("GET", "/boot.html")
        response = connection.getresponse()
        self.assertEqual(response.status, 200)
        self.assertIn(b"<h1>boot</h1>", response.read())
        connection.close()

    @unittest.skipUnless(shutil.which("openssl"), "openssl is required for the TLS test")
    def test_fallback_serves_https_with_device_certificate(self):
        certificate = self.root / "cert.pem"
        key = self.root / "key.pem"
        subprocess.run(
            [
                "openssl",
                "req",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-keyout",
                str(key),
                "-out",
                str(certificate),
                "-days",
                "1",
                "-subj",
                "/CN=localhost",
            ],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        gateway = GatewayStub(self.root / "gateway.sock")
        self.addCleanup(gateway.close)
        guard = self.load_guard(gateway.path)
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(str(certificate), str(key))
        controller = guard.FallbackController()
        server = guard.create_server(0, context)
        port = server.server_address[1]
        controller.add(server, port)
        self.addCleanup(controller.stop)
        client = http.client.HTTPSConnection(
            "127.0.0.1", port, timeout=5, context=ssl._create_unverified_context()
        )
        client.request("GET", "/boot.html")
        response = client.getresponse()
        self.assertEqual(response.status, 200)
        self.assertIn(b"<h1>boot</h1>", response.read())
        client.close()


    def test_healthy_gateway_with_unknown_or_known_host_is_not_emergency(self):
        gateway = GatewayStub(self.root / "gateway.sock")
        self.addCleanup(gateway.close)
        guard = self.load_guard(gateway.path)
        (self.root / "hosts").write_text("device.example\n", encoding="utf-8")
        self.assertEqual(guard.gateway_probe_host(), "device.example")
        self.assertTrue(guard.probe_gateway_healthy())
        self.assertEqual(gateway.requests[-1][0], "GET /api/v1/ready HTTP/1.1")
        self.assertIn("Host: device.example", gateway.requests[-1])

    def test_platform_takeover_timing(self):
        guard = self.load_guard(self.root / "gateway.sock")
        self.assertFalse(guard.platform_takeover_due("failed", True, 0.0, 100.0))
        self.assertFalse(guard.platform_takeover_due("failed", False, 100.0, 100.5))
        self.assertTrue(guard.platform_takeover_due("failed", False, 100.0, 101.2))
        self.assertFalse(guard.platform_takeover_due("activating", False, 100.0, 120.0))
        self.assertTrue(guard.platform_takeover_due("activating", False, 100.0, 126.0))
        self.assertFalse(guard.platform_takeover_due("active", False, 100.0, 105.0))
        self.assertTrue(guard.platform_takeover_due("active", False, 100.0, 109.0))

    def test_emergency_fallback_serves_live_recovery_and_authenticates(self):
        import base64
        import json
        guard = self.load_guard(self.root / "gateway.sock")
        (self.root / "recovery.html").write_text("<html lang=\"{{lang}}\"><body>recovery</body></html>", encoding="utf-8")
        (self.root / "recovery.js").write_text("console.log('rre');", encoding="utf-8")
        (self.root / "rre-i18n.json").write_text('{"primary":"en","locales":{}}', encoding="utf-8")
        secret = b"s" * 32
        (self.root / "recovery-auth.json").write_text(json.dumps({
            "version": 1,
            "passwordHash": "$argon2id$v=19$m=1,t=1,p=1$ignored$ignored",
            "sessionSecret": base64.urlsafe_b64encode(secret).decode().rstrip("="),
        }), encoding="utf-8")
        guard.EMERGENCY_ACTIVE = True
        self.addCleanup(setattr, guard, "EMERGENCY_ACTIVE", False)
        guard.verify_password_through_platform = lambda password: "ok" if password == "secret" else "invalid"
        guard.unit_active_state = lambda unit: "failed"
        guard.probe_gateway_healthy = lambda: False
        guard.recovery_broker_request = lambda request: {"status": 202, "accepted": True}

        controller = guard.FallbackController()
        server = guard.create_server(0)
        port = server.server_address[1]
        controller.add(server, port)
        self.addCleanup(controller.stop)
        origin = f"http://127.0.0.1:{port}"

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request("GET", "/")
        response = connection.getresponse()
        self.assertEqual(response.status, 302)
        self.assertEqual(response.getheader("Location"), "/recovery")
        response.read()
        connection.close()

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request("GET", "/recovery", headers={"Accept-Language": "de-DE"})
        response = connection.getresponse()
        self.assertEqual(response.status, 200)
        self.assertIn(b'lang="de"', response.read())
        connection.close()

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request("GET", "/api/v1/recovery/auth")
        response = connection.getresponse()
        payload = json.loads(response.read())
        self.assertEqual(response.status, 200)
        self.assertTrue(payload["configured"])
        self.assertFalse(payload["authenticated"])
        self.assertEqual(payload["mode"], "live")
        self.assertTrue(payload["emergency"])
        connection.close()

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request(
            "POST",
            "/api/v1/recovery/auth",
            body=json.dumps({"password": "secret"}),
            headers={"Content-Type": "application/json", "Origin": origin},
        )
        response = connection.getresponse()
        self.assertEqual(response.status, 204)
        cookies = [value for name, value in response.getheaders() if name.lower() == "set-cookie"]
        response.read()
        connection.close()
        self.assertTrue(any(value.startswith("rumahl_rre=v1.") for value in cookies))
        token = next(value.split(";", 1)[0].split("=", 1)[1] for value in cookies if value.startswith("rumahl_rre="))

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request("GET", "/api/v1/recovery/auth", headers={"Cookie": f"rumahl_rre={token}"})
        response = connection.getresponse()
        payload = json.loads(response.read())
        self.assertEqual(response.status, 200)
        self.assertTrue(payload["authenticated"])
        connection.close()

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request("GET", "/api/v1/recovery/status", headers={"Cookie": f"rumahl_rre={token}"})
        response = connection.getresponse()
        payload = json.loads(response.read())
        self.assertEqual(response.status, 200)
        self.assertEqual(payload["level"], "error")
        self.assertTrue(payload["emergency"])
        connection.close()

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request(
            "POST",
            "/api/v1/recovery/host",
            body=json.dumps({"action": "start-platform"}),
            headers={
                "Content-Type": "application/json",
                "Origin": origin,
                "Cookie": f"rumahl_rre={token}",
            },
        )
        response = connection.getresponse()
        payload = json.loads(response.read())
        self.assertEqual(response.status, 202)
        self.assertTrue(payload["accepted"])
        connection.close()

        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request(
            "POST",
            "/api/v1/recovery/lock",
            body=b"{}",
            headers={"Content-Type": "application/json", "Origin": origin},
        )
        response = connection.getresponse()
        self.assertEqual(response.status, 204)
        response.read()
        connection.close()


if __name__ == "__main__":
    unittest.main()
