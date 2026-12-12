"""Stage a verified restore on a replacement host. Never write to live paths."""
import argparse
from base64 import b64decode
import getpass
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import time

from argon2.low_level import Type, hash_secret_raw
from cryptography.hazmat.primitives.ciphers.aead import AESGCM


def decrypt(path, password):
    data = json.loads(path.read_bytes())
    if (data["format"], data["version"], data["kdf"]) != ("feather-recovery-bundle", 1, "argon2id"):
        raise ValueError("unsupported recovery bundle")
    key = hash_secret_raw(password, b64decode(data["saltB64"]), 2, 19456, 1, 32, Type.ID)
    return json.loads(AESGCM(key).decrypt(b64decode(data["nonceB64"]),
                      b64decode(data["ciphertextB64"]), b"feather-recovery-bundle-v1"))


def restore(args):
    os.umask(0o077)
    started = time.monotonic()
    secret = (args.bundle_key.read_bytes().rstrip(b"\r\n") if args.bundle_key
              else getpass.getpass("Bundle passphrase: ").encode())
    inventory = decrypt(args.bundle, secret)
    name, key_id = next(pair for pair in inventory["repositoryKeys"] if pair[0] == args.destination)
    if not re.fullmatch(r"[A-Za-z0-9_-]{4,64}", key_id) or not re.fullmatch("[a-f0-9]{64}", args.snapshot):
        raise ValueError("expected a key identifier and full snapshot ID")
    if not args.key.is_file():
        raise ValueError("missing separately saved repository key")
    output = args.output.absolute()
    output.mkdir(mode=0o700)
    tree = output / "tree"
    tree.mkdir()
    subprocess.run(["restic", "restore", args.snapshot, "--target", tree, "--verify"],
                   env=dict(os.environ, RESTIC_REPOSITORY=args.repository,
                            RESTIC_PASSWORD_FILE=str(args.key.absolute())), check=True)
    (output / "inventory.json").write_text(json.dumps(inventory, indent=2))
    exports = tree / "var/lib/feather-agent/recovery" / key_id / "exports"
    manifest = exports / "manifest.json"
    records = []
    if manifest.exists():
        if manifest.resolve(strict=True) != manifest:
            raise ValueError("invalid export location")
        records = json.loads(manifest.read_text())
        for entry in records:
            path = exports / entry["file"]
            if path.parent != exports or path.resolve(strict=True) != path:
                raise ValueError("unsafe archive name")
            if entry["engine"] == "sqlite":
                with sqlite3.connect(path.as_uri() + "?immutable=1", uri=True) as db:
                    db.execute("PRAGMA trusted_schema=OFF")
                    if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
                        raise ValueError("invalid SQLite export")
            elif entry["engine"] == "postgres":
                with path.open("rb") as f:
                    if f.read(5) != b"PGDMP":
                        raise ValueError("invalid PostgreSQL export")
            else:
                raise ValueError("unknown export type")
    report = dict(destination=name, snapshot=args.snapshot, exports=records,
                  elapsedSeconds=round(time.monotonic()-started, 2))
    (output / "verified.json").write_text(json.dumps(report, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("bundle", "key", "output", "bundle-key"):
        parser.add_argument("--" + option, required=option != "bundle-key", type=Path)
    for option in ("destination", "repository", "snapshot"):
        parser.add_argument("--" + option, required=True)
    restore(parser.parse_args())
