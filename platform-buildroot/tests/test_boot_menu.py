"""Checks the user-facing GRUB menu labels and recovery boot entry."""

from pathlib import Path
import unittest

GRUB = Path(__file__).resolve().parents[1] / "image/board/x86_64/grub.cfg"


class BootMenuTests(unittest.TestCase):
    def test_menu_names_primary_backup_and_recovery(self):
        text = GRUB.read_text(encoding="utf-8")
        self.assertEqual(text.count("menuentry"), 3)
        self.assertIn('set label_a="rumahl OS"', text)
        self.assertIn('set label_b="rumahl OS (Backup)"', text)
        self.assertIn('menuentry "${label_a}"', text)
        self.assertIn('menuentry "${label_b}"', text)
        self.assertIn('menuentry "rumahl Recovery Environment"', text)
        self.assertNotIn("Slot A", text)
        self.assertNotIn("Slot B", text)
        self.assertEqual(text.count("rumahl.recovery=1"), 2)
        self.assertIn('if [ "${fallback}" = "B" ]', text)


if __name__ == "__main__":
    unittest.main()
