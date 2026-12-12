"""Release engineering checks. No credentials or external services needed."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]


class ReleaseTests(unittest.TestCase):
    def test_publication_is_gated(self):
        workflow = (ROOT / ".github/workflows/release.yml").read_text()
        self.assertNotIn("continue-on-error:", workflow)
        self.assertNotIn("assembleDebug", workflow)
        self.assertIn("needs: [candidate, verify-linux, windows, android]", workflow)
        self.assertEqual(workflow.count("contents: write"), 1)
        self.assertEqual(workflow.count("gh release create"), 1)

    def test_installed_dependencies(self):
        for script in ("build-iso.sh", "install.sh", "mkosi/mkosi.conf"):
            packages = (ROOT / "os-builder" / script).read_text().split()
            for package in ("restic", "rsync", "nftables", "smartmontools", "zfsutils-linux", "python3"):
                with self.subTest(script=script, package=package):
                    self.assertIn(package, packages)

    def test_read_only_bundle(self):
        importer = (ROOT / "os-builder/migrate/feather-import.sh").read_text()
        self.assertNotIn('OUT="$BUNDLE/', importer)


if __name__ == "__main__":
    unittest.main()
