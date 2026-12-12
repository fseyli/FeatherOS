"""No production keys, network access, privilege or installed services required."""
import importlib.util
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "os-builder"))
import signing

spec = importlib.util.spec_from_file_location("agent", ROOT / "backend/crates/feather-core/src/release_verify.py")
agent = importlib.util.module_from_spec(spec)
spec.loader.exec_module(agent)


class Trust(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.trust = self.root / "trusted"
        self.trust.mkdir()
        self.stage = self.root / "payload"
        self.stage.mkdir()
        self.archive = self.root / "archive.tar.gz"
        self.old, self.new = self.root / "old", self.root / "new"
        with patch.dict(os.environ, REHEARSE="yes"):
            for signer in (self.old, self.new):
                signing.initialize(signer)
        for name in agent.BINARIES:
            (self.stage / name).write_bytes(name.encode())
        shutil.copy(self.old / "release.pem", self.trust / "old.pem")

    def package(self):
        with tarfile.open(self.archive, "w:gz") as output:
            for item in self.stage.iterdir():
                output.add(item, arcname=item.name)

    def check(self, arch="amd64", target="0.5.0"):
        with tempfile.TemporaryDirectory() as temp:
            # Even a newly supplied matching outer digest must not bless altered content.
            return agent.verify(self.archive, Path(temp), arch, target, signing.digest(self.archive), self.trust)

    def test_signed_payload_and_rotation(self):
        signing.payload(self.stage, self.old / "private", "0.5.0", "amd64")
        self.package()
        previous = self.archive.read_bytes()
        self.assertEqual(self.check(), "0.5.0")
        for arch, target in (("arm64", "0.5.0"), ("amd64", "0.5.1")):
            with self.assertRaises(ValueError):
                self.check(arch, target)
        for name in (*agent.BINARIES, "release.json", "release.json.sig"):
            path = self.stage / name
            original = path.read_bytes()
            path.write_bytes(bytes([original[0] ^ 1]) + original[1:])
            self.package()
            with self.assertRaises(ValueError):
                self.check()
            path.write_bytes(original)
        signing.payload(self.stage, self.new / "private", "0.5.0", "amd64")
        self.package()
        with self.assertRaises(ValueError):
            self.check()
        shutil.copy(self.new / "release.pem", self.trust / "new.pem")
        self.assertEqual(self.check(), "0.5.0")
        (self.trust / "old.pem").unlink()
        self.assertEqual(self.check(), "0.5.0")
        self.archive.write_bytes(previous)
        with self.assertRaises(ValueError):
            self.check()

    def test_signed_metadata_and_inventory(self):
        file = self.root / "sbom.cdx.json"
        signing.inventory("v0.5.0", file)
        signing.sign(self.old / "private", file)
        signing.verify(self.trust / "old.pem", file)
        file.write_bytes(file.read_bytes() + b" ")
        with self.assertRaises(subprocess.CalledProcessError):
            signing.verify(self.trust / "old.pem", file)

    def test_schema_checks_tables_and_history_not_household_values(self):
        path = self.root / "db"
        with sqlite3.connect(path) as db:
            db.executescript("CREATE TABLE _sqlx_migrations(version,checksum,success);"
                             "INSERT INTO _sqlx_migrations VALUES(27,'abc',1); CREATE TABLE users(id);")
            expected = agent.schema(path)
            db.execute("INSERT INTO users VALUES(1)")
            db.commit()
            self.assertEqual(agent.schema(path), expected)
            db.execute("ALTER TABLE users ADD COLUMN extra")
            self.assertNotEqual(agent.schema(path), expected)
            db.execute("UPDATE _sqlx_migrations SET success=0")
            db.commit()
            with self.assertRaises(ValueError):
                agent.schema(path)
        db.close()

    def test_service_boundary(self):
        daemon = (ROOT / "os-builder/featheros.service").read_text()
        agent_unit = (ROOT / "os-builder/feather-agent.service").read_text()
        for item in ["User=feather", "Group=feather", "NoNewPrivileges=yes", "ProtectSystem=strict",
                     "Environment=DOCKER_HOST=unix:///run/feather/docker-proxy.sock"]:
            self.assertIn(item, daemon.splitlines())
        self.assertNotIn("docker", next(x for x in daemon.splitlines() if x.startswith("SupplementaryGroups=")).split())
        for item in ["User=root", "StateDirectoryMode=0700", "ExecStartPre=/usr/local/bin/feather-agent --guard-storage"]:
            self.assertIn(item, agent_unit.splitlines())


if __name__ == "__main__":
    unittest.main()
