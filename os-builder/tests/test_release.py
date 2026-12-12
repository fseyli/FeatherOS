"""Release engineering checks. No credentials or external services needed."""
from pathlib import Path
import json
import sys
from tempfile import TemporaryDirectory
from unittest.mock import patch
import unittest

ROOT = Path(__file__).resolve().parents[2]


sys.path.insert(0, str(ROOT / "os-builder"))
import release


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

            required = ("docker.io", "docker-cli", "docker-compose") if script.startswith("mkosi") else (
                "docker-ce", "docker-ce-cli", "docker-compose-plugin")
            for package in required:
                with self.subTest(script=script, package=package):
                    self.assertIn(package, packages)

    def test_versions(self):
        versions = ["v0.1.99", "v0.2.0-beta.1", "v0.2.0-beta.2", "v0.2.0", "v0.2.1"]
        codes = [release.version(v)[1] for v in versions]
        self.assertEqual(sorted(set(codes)), codes)
        for tag in ["main", "v0.2", "v0.2.0/new", "v0.2.0-beta.100", "v0.2.0\\n"]:
            with self.assertRaises(ValueError):
                release.version(tag)

    def test_no_partial_release_or_repackaging(self):
        with TemporaryDirectory() as tmp:
            dist = Path(tmp)
            name = "feather-os-v0.2.0-linux-amd64.tar.gz"
            iso = "feather-os-0.2.0-amd64.iso"
            for filename in (name, iso, "feather-install.tar.gz"):
                (dist / filename).write_bytes(b"build")
            sha = release.digest(dist / iso)
            (dist / (iso + ".sha256")).write_text(f"{sha}  {iso}")
            asset = dict(name=name, size=5, sha256=sha, url=f"https://example.org/v0.2.0/{name}")
            manifest = dict(stable=dict(version="0.2.0", channel="stable", assets=dict(amd64=asset)))
            (dist / "manifest.json").write_text(json.dumps(manifest))
            def execute(action):
                with patch.object(sys, "argv", ["release", action, "v0.2.0", str(dist)]):
                    release.main()

            execute("seal")
            execute("verify")
            checks = (dist / "SHA256SUMS.txt").read_bytes()
            with self.assertRaises(ValueError):
                execute("finalize")
            self.assertEqual((dist / "SHA256SUMS.txt").read_bytes(), checks)
            for filename in ("Feather_0.2.0_x64-setup.exe", "feather-android.apk"):
                (dist / filename).write_bytes(b"signed")
            self.assertEqual(len(release.verify(dist, "v0.2.0", final=True).splitlines()), 7)
            (dist / iso).write_bytes(b"altered")
            with self.assertRaises(ValueError):
                release.verify(dist, "v0.2.0", final=True)
            (dist / iso).write_bytes(b"build")
            (dist / "feather-install.tar.gz").write_bytes(b"changed")
            with self.assertRaises(ValueError):
                execute("finalize")
            (dist / "feather-install.tar.gz").write_bytes(b"build")
            execute("finalize")
            self.assertEqual(len((dist / "SHA256SUMS.txt").read_text().splitlines()), 7)
            (dist / name).unlink()
            with self.assertRaises(ValueError):
                release.verify(dist, "v0.2.0", final=True)

    def test_read_only_bundle(self):
        importer = (ROOT / "os-builder/migrate/feather-import.sh").read_text()
        self.assertNotIn('OUT="$BUNDLE/', importer)


if __name__ == "__main__":
    unittest.main()
