"""Agent-side verifier. Only materialize the three signed regular files."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tarfile

BINARIES = ("feather-daemon", "feather-agent", "feather")
KEYS = Path("/etc/feather-release-keys")


def verify(archive, stage, arch, target, expected, keys=KEYS):
    limits = {name: 512 << 20 for name in BINARIES}
    limits.update({"release.json": 4096, "release.json.sig": 64})
    with archive.open("rb") as source:
        if expected and hashlib.file_digest(source, "sha256").hexdigest() != expected.lower():
            raise ValueError("archive checksum mismatch")
        source.seek(0)
        with tarfile.open(fileobj=source, mode="r|gz") as package:
            for entry in package:
                if not entry.isreg() or not 0 < entry.size <= limits.pop(entry.name, 0):
                    raise ValueError("unexpected update entry")
                with (stage / entry.name).open("xb") as out:
                    shutil.copyfileobj(package.extractfile(entry), out)
    if limits:
        raise ValueError("incomplete update")
    manifest = stage / "release.json"
    if not any(subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-inkey", key,
                              "-rawin", "-in", manifest, "-sigfile", stage / "release.json.sig"],
                              capture_output=True, timeout=10).returncode == 0
               for key in keys.glob("*.pem") if key.is_file() and not key.is_symlink()):
        raise ValueError("untrusted release signature")
    metadata = json.loads(manifest.read_bytes())
    if metadata["architecture"] != arch or (target and metadata["version"] != target.removeprefix("v")):
        raise ValueError("wrong release")
    for name in BINARIES:
        with (stage / name).open("rb") as item:
            if hashlib.file_digest(item, "sha256").hexdigest() != metadata["binaries"][name]:
                raise ValueError("binary checksum mismatch")
    return metadata["version"]


def schema(db_path):
    db = sqlite3.connect(db_path.as_uri() + "?mode=ro", uri=True)
    try:
        if db.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
            raise ValueError("invalid database")
        ddl = db.execute("SELECT type,name,sql FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%' "
                         "ORDER BY type,name").fetchall()
        history = db.execute("SELECT version,hex(checksum),success FROM _sqlx_migrations ORDER BY version").fetchall()
        if not history or any(not success for _, _, success in history):
            raise ValueError("incomplete migration")
        return hashlib.sha256(json.dumps([ddl, history]).encode()).hexdigest()
    finally:
        db.close()


if __name__ == "__main__":
    os.umask(0o077)
    if sys.argv[1] == "schema":
        print(schema(Path("/var/lib/featheros/feather.db")))
    else:
        print(verify(Path(sys.argv[1]), Path(sys.argv[2]), *sys.argv[3:]))
