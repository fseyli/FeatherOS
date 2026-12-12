"""Release signing runs only in isolated release jobs. Never upload a private key."""
import argparse
import base64
import json
import os
from pathlib import Path
import subprocess
import tomllib

from release import ROOT, digest, version


def openssl(*args, check=True):
    return subprocess.run(["openssl", *args], check=check, capture_output=True)


def sign(key, path):
    openssl("pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", path, "-out", str(path) + ".sig")


def verify(public, path):
    openssl("pkeyutl", "-verify", "-pubin", "-rawin", "-inkey", public, "-in", path,
            "-sigfile", str(path) + ".sig")


def initialize(folder):
    folder.mkdir(mode=0o700)
    key, public = folder / "private", folder / "release.pem"
    if os.environ["REHEARSE"] == "yes":
        openssl("genpkey", "-algorithm", "ED25519", "-out", key)
        openssl("pkey", "-in", key, "-pubout", "-out", public)
    else:
        key.write_bytes(base64.b64decode(os.environ["SIGNING_KEY"], validate=True))
        key.chmod(0o600)
        public.write_bytes(base64.b64decode(os.environ["PUBLIC_KEY"], validate=True))
        derived = openssl("pkey", "-in", key, "-pubout").stdout
        if derived.strip() != public.read_bytes().strip():
            raise ValueError("Release signing key does not match trusted public key")
    if not openssl("pkey", "-pubin", "-in", public, "-outform", "DER").stdout.startswith(
            bytes.fromhex("302a300506032b6570032100")):
        raise ValueError("Expected Ed25519 public key")


def payload(folder, key, ver, arch):
    version("v" + ver)
    files = {name: digest(folder / name) for name in ("feather-daemon", "feather-agent", "feather")}
    path = folder / "release.json"
    path.write_bytes(json.dumps(dict(version=ver, architecture=arch, binaries=files), sort_keys=True).encode())
    sign(key, path)


def inventory(tag, path):
    # Build dependency inventory. Include target-specific and build/dev entries.
    components = {}
    def add(ecosystem, name, ver, source, sha=None):
        identity = (ecosystem, name, ver, sha)
        entry = components.setdefault(identity, dict(type="library", name=name, version=ver,
            group=ecosystem, properties=[]))
        prop = dict(name="feather:input", value=source)
        if prop not in entry["properties"]:
            entry["properties"].append(prop)
        if sha:
            entry["hashes"] = [{"alg": "SHA-256", "content": sha}]
    for sub in ("backend", "windows-client/src-tauri"):
        source = sub + "/Cargo.lock"
        for pkg in tomllib.loads((ROOT / source).read_text(encoding="utf-8"))["package"]:
            add("cargo", pkg["name"], pkg["version"], source, pkg.get("checksum"))
    for sub in ("frontend", "windows-client"):
        source = sub + "/package-lock.json"
        for loc, pkg in json.loads((ROOT / source).read_text(encoding="utf-8"))["packages"].items():
            if loc and "version" in pkg:
                add("npm", pkg.get("name", loc.split("node_modules/")[-1]), pkg["version"], source)
    import re
    source = "android-client/app/build.gradle.kts"
    for name, ver in re.findall(r'"([\w.-]+:[\w.-]+):([\w.+-]+)"', (ROOT / source).read_text()):
        add("maven", name, ver, source)
    doc = {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
           "metadata": {"component": dict(type="application", name="Feather OS", version=version(tag)[0])},
           "components": list(components.values())}
    path.write_bytes(json.dumps(doc, sort_keys=True, indent=2).encode() + b"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("operation", choices=["init", "sign", "verify", "payload", "inventory"])
    parser.add_argument("args", nargs="+")
    args = parser.parse_args()
    if args.operation == "payload":
        payload(Path(args.args[0]), *args.args[1:])
    elif args.operation == "inventory":
        inventory(args.args[0], Path(args.args[1]))
    elif args.operation == "init":
        initialize(Path(args.args[0]))
    else:
        key, *paths = args.args
        if not paths:
            parser.error("Missing signed files")
        for item in paths:
            (sign if args.operation == "sign" else verify)(key, item)
