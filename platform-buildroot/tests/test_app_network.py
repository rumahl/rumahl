"""Offline network provisioning checks with a fake Docker CLI."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "deployment/rumahl-app-network.sh"
SHELL = os.environ.get("RUMAHL_TEST_SHELL", "/bin/sh")


def shell_path(path):
    if os.name == "nt":
        return "/" + path.drive[0].lower() + path.as_posix()[2:]
    return str(path)


@unittest.skipUnless(os.name == "posix" or "RUMAHL_TEST_SHELL" in os.environ, "requires a POSIX shell")
class AppNetworkTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(dir=Path(__file__).resolve().parent)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.state = self.root / "properties"
        self.log = self.root / "calls"
        self.docker = self.root / "docker"
        self.docker.write_text(
            "#!/bin/sh\n"
            "set -eu\n"
            "root=${0%/*}\n"
            "printf '%s\\n' \"$*\" >> \"$root/calls\"\n"
            "case \"$1 $2\" in\n"
            "  'network inspect')\n"
            "    test -f \"$root/properties\" || exit 1\n"
            "    if [ \"${3:-}\" = '--format' ]; then\n"
            "      IFS= read -r properties < \"$root/properties\"\n"
            "      printf '%s\\n' \"$properties\"\n"
            "    fi ;;\n"
            "  'network create')\n"
            "    test \"$*\" = 'network create --driver bridge --internal --opt com.docker.network.bridge.enable_icc=false rumahl-apps' || exit 1\n"
            "    printf '%s\\n' 'bridge|true|false' > \"$root/properties\" ;;\n"
            "  *) exit 1 ;;\n"
            "esac\n"
        )
        self.docker.chmod(0o755)

    def run_provisioning(self):
        return subprocess.run(
            [SHELL, shell_path(SCRIPT), shell_path(self.docker)],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_new_network_requests_internal_and_no_peer_traffic(self):
        result = self.run_provisioning()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.state.read_text().strip(), "bridge|true|false")
        self.assertIn("network create --driver bridge --internal --opt", self.log.read_text())

    def test_existing_secure_network_is_kept(self):
        self.state.write_text("bridge|true|false\n")
        result = self.run_provisioning()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("network create", self.log.read_text())

    def test_existing_open_network_fails_closed(self):
        self.state.write_text("bridge|false|<no value>\n")
        result = self.run_provisioning()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.state.read_text().strip(), "bridge|false|<no value>")
        self.assertNotIn("network create", self.log.read_text())


if __name__ == "__main__":
    unittest.main()
