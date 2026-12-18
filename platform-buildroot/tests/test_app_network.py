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
            "case \"$1\" in\n"
            "  network)\n"
            "    case \"$2\" in\n"
            "      inspect)\n"
            "        test -f \"$root/properties\" || exit 1\n"
            "        case \"$*\" in\n"
            "          *'{{range .Containers}}'*) cat \"$root/containers\" 2>/dev/null || true ;;\n"
            "          *'--format'*)\n"
            "            IFS= read -r properties < \"$root/properties\"\n"
            "            printf '%s\\n' \"$properties\" ;;\n"
            "          *) : ;;\n"
            "        esac ;;\n"
            "      create)\n"
            "        test \"$*\" = 'network create --driver bridge --internal --opt com.docker.network.bridge.enable_icc=false rumahl-apps' || exit 1\n"
            "        printf '%s\\n' 'bridge|true|false' > \"$root/properties\"\n"
            "        rm -f \"$root/containers\" ;;\n"
            "      rm)\n"
            "        rm -f \"$root/properties\" \"$root/containers\" ;;\n"
            "      disconnect) : ;;\n"
            "      *) exit 1 ;;\n"
            "    esac ;;\n"
            "  inspect)\n"
            "    name=$4\n"
            "    if grep -q \"^$name \" \"$root/labels\" 2>/dev/null; then\n"
            "      awk -v name=\"$name\" '$1 == name { print $2 }' \"$root/labels\"\n"
            "    else exit 1; fi ;;\n"
            "  stop) : ;;\n"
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

    def test_existing_open_network_is_migrated_when_idle(self):
        self.state.write_text("bridge|false|<no value>\n")
        result = self.run_provisioning()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.state.read_text().strip(), "bridge|true|false")
        calls = self.log.read_text()
        self.assertIn("network rm rumahl-apps", calls)
        self.assertIn("network create --driver bridge --internal --opt com.docker.network.bridge.enable_icc=false rumahl-apps", calls)

    def test_migration_stops_managed_container_before_recreating_network(self):
        self.state.write_text("bridge|true|true\n")
        (self.root / "containers").write_text("rumahl-app-test ")
        (self.root / "labels").write_text("rumahl-app-test true\n")
        result = self.run_provisioning()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.log.read_text()
        self.assertIn("stop --time 20 rumahl-app-test", calls)
        self.assertIn("network rm rumahl-apps", calls)
        self.assertEqual(self.state.read_text().strip(), "bridge|true|false")

    def test_migration_fails_closed_for_unmanaged_live_container(self):
        self.state.write_text("bridge|true|true\n")
        (self.root / "containers").write_text("foreign-app ")
        (self.root / "labels").write_text("foreign-app false\n")
        result = self.run_provisioning()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.state.read_text().strip(), "bridge|true|true")
        self.assertNotIn("network rm", self.log.read_text())


if __name__ == "__main__":
    unittest.main()
