"""Offline checks for the full-screen setup console renderer."""
import importlib.util
from pathlib import Path
import unittest
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[1] / "deployment" / "rumahl-setup-screen.py"
spec = importlib.util.spec_from_file_location("rumahl_setup_screen", SCRIPT)
setup_screen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(setup_screen)


class SetupScreenTest(unittest.TestCase):
    def test_logo_lines_are_padded_to_one_width(self):
        content = setup_screen.build_content([], "")
        widths = {len(text) for style, text in content if style == "logo"}
        self.assertEqual(len(widths), 1)

    def test_lists_all_global_addresses_before_restart_note(self):
        addresses = ["192.168.1.20", "10.0.0.5", "2001:db8::1"]
        content = setup_screen.build_content(addresses, "")
        urls = [text for style, text in content if style == "url"]
        self.assertEqual(urls, [
            "https://192.168.1.20",
            "https://10.0.0.5",
            "https://[2001:db8::1]",
        ])
        frame = setup_screen.render_frame(24, 80, addresses, "")
        for address in addresses:
            self.assertIn(address, frame)
        self.assertIn("Set up rumahl OS", frame)

    def test_discovers_ipv4_and_ipv6_and_ignores_link_local(self):
        outputs = {
            "-4": "2: enp0s2 inet 192.168.1.20/24 brd 192.168.1.255 scope global dynamic\n"
                  "3: docker0 inet 172.17.0.1/16 brd 172.17.255.255 scope global docker0\n"
                  "4: br-abc inet 172.18.0.1/16 scope global br-abc\n",
            "-6": "2: enp0s2 inet6 2001:db8::1/64 scope global dynamic\n"
                  "2: enp0s2 inet6 fe80::1/64 scope link\n",
        }
        def fake_run(command, **kwargs):
            return mock.Mock(stdout=outputs.get(command[2], ""))
        with mock.patch.object(setup_screen.subprocess, "run", side_effect=fake_run):
            self.assertEqual(
                setup_screen.global_addresses(),
                ["192.168.1.20", "2001:db8::1"],
            )

    def test_waiting_message_without_addresses(self):
        content = setup_screen.build_content([], "")
        self.assertTrue(any(style == "wait" for style, _ in content))
        self.assertFalse(any(style == "url" for style, _ in content))
        self.assertFalse(any("einrichten" in text or "Öffne" in text for _, text in content))
        self.assertFalse(any("einrichten" in text or "Öffne" in text for _, text in content))

    def test_port_suffix_follows_platform_origin(self):
        with mock.patch.object(setup_screen, "PLATFORM_ENV") as env:
            env.read_text.return_value = "RUMAHL_PUBLIC_ORIGIN=https://rumahl.home.arpa:8443\n"
            self.assertEqual(setup_screen.port_suffix(), ":8443")
            env.read_text.return_value = "RUMAHL_PUBLIC_ORIGIN=https://rumahl.home.arpa\n"
            self.assertEqual(setup_screen.port_suffix(), "")


if __name__ == "__main__":
    unittest.main()
