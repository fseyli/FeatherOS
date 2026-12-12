"""Stamp a disposable build tree and validate every promoted release asset."""
import argparse
import hashlib
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]


def version(tag):
    match = re.fullmatch(r"v(0|[1-9]\d?)\.(0|[1-9]\d?)\.(0|[1-9]\d?)(?:-beta\.([1-9]\d?))?", tag, re.ASCII)
    if not match:
        raise ValueError("Expected vMAJOR.MINOR.PATCH or vMAJOR.MINOR.PATCH-beta.N (components 0-99)")
    major, minor, patch, beta = match.groups()
    code = ((int(major) * 100 + int(minor)) * 100 + int(patch)) * 100 + (int(beta) - 1 if beta else 99)
    return tag[1:], code, "beta" if beta else "stable"


def stamp(root, tag):
    ver, code, _ = version(tag)

    def update(path, pattern, value, count=1):
        path = root / path
        original = path.read_text(encoding="utf-8")
        updated, n = re.subn(pattern, lambda m: m[1] + str(value), original, flags=re.MULTILINE)
        if n != count:
            raise ValueError(f"Expected {count} version fields in {path}, found {n}")
        if original != updated:
            path.write_text(updated, encoding="utf-8", newline="\n")

    crates = list((root / "backend/crates").glob("*/Cargo.toml"))
    for manifest in ["backend/Cargo.toml", *crates, "windows-client/src-tauri/Cargo.toml"]:
        update(manifest, r'^(version = ")[^"]+', ver)
    for folder, count in [("backend", len(crates) + 1), ("windows-client/src-tauri", 1)]:
        update(folder + "/Cargo.lock", r'^(name = "feather-[^"]+"\nversion = ")[^"]+', ver, count)
    update("windows-client/src-tauri/tauri.conf.json", r'^(  "version": ")[^"]+', ver)
    update("android-client/app/build.gradle.kts", r'^(        versionName = ")[^"]+', ver)
    update("android-client/app/build.gradle.kts", r"^(        versionCode = )\d+", code)
    update("backend/src/api/mod.rs", r'^(        version = ")[^"]+', ver)
    update("os-builder/avahi-feather.service", r'^(    <txt-record>version=)[^<]+', ver)
    for script in ["build-iso.sh", "install.sh"]:
        update("os-builder/" + script, r'^((?:FEATHER_)?VERSION=")[^"]+', ver)
    for profile in ["", "mkosi.profiles/installer/"]:
        update("os-builder/mkosi/" + profile + "mkosi.conf", r"^(ImageVersion=).+", ver)


def digest(path):
    if path.is_symlink() or not path.is_file() or not path.stat().st_size:
        raise ValueError(f"Invalid or missing artifact: {path}")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify(folder, tag, final=False):
    ver, _, channel = version(tag)
    archive = f"feather-os-{tag}-linux-amd64.tar.gz"
    iso = f"feather-os-{ver}-amd64.iso"
    expected = {archive, iso, iso + ".sha256", "manifest.json", "feather-install.tar.gz"}
    if version(tag)[1] >= 50000:
        expected.update(["manifest.json.sig", "sbom.cdx.json", "release.pem"])
        bom = json.loads((folder / "sbom.cdx.json").read_text())
        if bom["metadata"]["component"]["version"] != ver or not bom["components"]:
            raise ValueError("Missing or mismatched release inventory")
    if final:
        expected.update(["feather-android.apk", f"Feather_{ver}_x64-setup.exe"])
    actual = {p.name for p in folder.iterdir()} - {"SHA256SUMS.txt", "SHA256SUMS.txt.sig"}
    if actual != expected:
        raise ValueError(f"Unexpected or missing assets: {actual ^ expected}")
    hashes = {name: digest(folder / name) for name in sorted(expected)}
    entry = json.loads((folder / "manifest.json").read_text())[channel]
    asset = entry["assets"]["amd64"]
    if (entry["version"] != ver or entry["channel"] != channel or asset["name"] != archive
            or asset["size"] != (folder / archive).stat().st_size or asset["sha256"] != hashes[archive]
            or not asset["url"].endswith(f"/{tag}/{archive}")):
        raise ValueError("Manifest does not identify this candidate")
    if (folder / (iso + ".sha256")).read_text().split() != [hashes[iso], iso]:
        raise ValueError("ISO checksum mismatch")
    return "".join(f"{sha}  {name}\n" for name, sha in hashes.items())


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=["stamp", "seal", "verify", "finalize"])
    parser.add_argument("tag")
    parser.add_argument("folder", nargs="?", type=Path, default=Path("dist-release"))
    args = parser.parse_args()
    if args.action == "stamp":
        stamp(ROOT, args.tag)
        return
    final = args.action == "finalize"
    checks = verify(args.folder, args.tag, final)
    sums = args.folder / "SHA256SUMS.txt"
    if args.action == "verify":
        if sums.read_text() != checks:
            raise ValueError("Candidate changed since build")
        return
    if final:
        linux = "".join(line for line in checks.splitlines(keepends=True) if not line.endswith((".apk\n", ".exe\n")))
        if sums.read_text() != linux:
            raise ValueError("Linux artifacts changed after verification")
    sums.write_text(checks, encoding="ascii", newline="\n")


if __name__ == "__main__":
    main()
