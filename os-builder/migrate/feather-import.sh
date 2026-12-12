#!/usr/bin/env bash
# Feather OS migration: bring a bundle from feather-export.sh into Feather OS.
#
#   sudo bash feather-import.sh --bundle DIR --from-disk /mnt/old  [--dry-run] [--map OLD=NEW]...
#   sudo bash feather-import.sh --bundle DIR --from-ssh root@old-server [--dry-run] [--map OLD=NEW]...
#
#   --bundle     the folder feather-export.sh wrote (copy it over, or mount the old disk)
#   --from-disk  the old server's data disk, mounted (read-only is fine): app data
#                folders are copied from here
#   --from-ssh   copy app data over the network instead (rsync over SSH)
#   --map        move a folder to a new place, e.g. --map /mnt/user/appdata=/DATA/AppData
#                (common ones for Umbrel, TrueNAS, Unraid and Synology are added for you)
#   --dry-run    show what would happen; change nothing
#
# Then open Feather → Settings → Migration Center, choose "Feather export
# bundle" and the path it prints, review, and import your apps. Nothing on the
# old server is touched at any point.
set -Eeuo pipefail

[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }
# Keep the import self-contained for the documented single-file download.
exec python3 - "$@" <<'PY'
import argparse
from collections import defaultdict
import grp
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile

parser = argparse.ArgumentParser()
parser.add_argument("--bundle", type=Path, required=True)
source = parser.add_mutually_exclusive_group()
source.add_argument("--from-disk", type=Path)
source.add_argument("--from-ssh")
parser.add_argument("--map", action="append", default=[])
parser.add_argument("--dry-run", action="store_true")
args = parser.parse_args()
bundle = args.bundle.resolve(strict=True)
data = Path("/DATA")
os.environ["LC_ALL"] = "C"


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def output(*cmd):
    return subprocess.check_output(cmd, text=True).strip()


def room(path, size):
    while not path.exists():
        path = path.parent
    dev = path.stat().st_dev
    needed[dev] += size
    require(shutil.disk_usage(path).free >= needed[dev], f"Insufficient space on {path}")


def safe_target(path):
    require(path.is_relative_to(data) and path != data and path.resolve() == path,
            f"Map {path} to a directory below /DATA without symlinks")
    require(not path.is_relative_to(bundle) and not bundle.is_relative_to(path),
            f"Destination overlaps bundle: {path}")
    if args.from_disk:
        require(not path.is_relative_to(disk) and not disk.is_relative_to(path),
                f"Destination overlaps source: {path}")
    return path


print("1/6 Checking the bundle is complete", flush=True)
gid = grp.getgrnam("feather").gr_gid
require(data.is_dir(), "Missing /DATA")
for tool in ("rsync", "sha256sum", "tar", "cmp"):
    require(shutil.which(tool), f"{tool} is required")
if args.from_disk:
    disk = args.from_disk.resolve(strict=True)
    require(disk.is_dir(), "Source must be a directory")
if args.from_ssh:
    require(shutil.which("ssh") and re.fullmatch(r"[\w.][\w.@-]*", args.from_ssh),
            "Expected an SSH host or user@host")
checksum = bundle / "SHA256SUMS"
subprocess.run(["sha256sum", "--check", "--quiet", "--strict", "SHA256SUMS"], cwd=bundle, check=True)
key = hashlib.sha256(checksum.read_bytes()).hexdigest()[:24]
stage = safe_target(data / ".feather-import" / key)
out = stage / ".feather-mapped"
dumps = safe_target(data / "Backups/migration-dumps")
needed = defaultdict(int)
platform = (bundle / "platform.txt").read_text().strip() if (bundle / "platform.txt").exists() else "docker"
sources = list(dict.fromkeys(x for x in (bundle / "data-dirs.txt").read_text().splitlines() if x))
maps = {
    "umbrel": ["/home/umbrel/umbrel/app-data=/DATA/AppData", "/umbrel/app-data=/DATA/AppData"],
    "unraid": ["/mnt/user/appdata=/DATA/AppData", "/mnt/user=/DATA", "/mnt/cache/appdata=/DATA/AppData"],
    "synology": ["/volume1/docker=/DATA/AppData", "/volume1=/DATA"],
    "truenas": ["/mnt/" + s.split("/")[2] + "=/DATA" for s in sources if s.startswith("/mnt/") and s.count("/") >= 3],
}
moves = {}
for spec in args.map + maps.get(platform, []):
    old, _, new = spec.partition("=")
    require(old.startswith("/") and new.startswith("/") and old.rstrip("/"), f"Invalid mapping {spec}")
    moves.setdefault(old.rstrip("/"), new.rstrip("/"))
pattern = re.compile(r"(?<![\w./-])(?:" + "|".join(map(re.escape, moves)) + r")(?=/|$|[\s:'\",])") if moves else None


def remap(text):
    return pattern.sub(lambda m: moves[m.group()], text) if pattern else text


print("2/6 Preflighting app data, volumes, shares and database dumps", flush=True)
plans = []
sync = ["rsync", "-aHAX", "--numeric-ids", "--checksum", "--protect-args"]
if args.from_ssh:
    sync.extend(["-e", "ssh"])
for raw in sources:
    require(raw.startswith("/") and ".." not in Path(raw).parts, f"Invalid source {raw}")
    require(args.from_disk or args.from_ssh, "App data requires --from-disk or --from-ssh")
    dest = safe_target(Path(remap(raw)))
    for protected in (stage.parent, dumps):
        require(not dest.is_relative_to(protected) and not protected.is_relative_to(dest),
                f"Reserved import path: {dest}")
    if args.from_disk:
        local = disk / raw.lstrip("/")
        require(local.resolve().is_relative_to(disk) and local.is_dir(), f"Missing source directory: {local}")
        src = str(local) + "/"
    else:
        src = args.from_ssh + ":" + raw.rstrip("/") + "/"
    for prev, other in plans:
        require(dest != other, f"Two sources map to {dest}")
        require(not dest.is_relative_to(other) and not other.is_relative_to(dest),
                f"Overlapping destinations: {dest} and {other}")
    require(not dest.exists() or dest.is_dir(), f"Destination is not a directory: {dest}")
    # -n creates nothing, even when several destination parents are missing.
    probe = output(*sync, "--dry-run", "--mkpath", "--stats", "--out-format=%i %n", src, str(dest) + "/")
    for line in probe.splitlines():
        if re.match(r"^[<>ch.][^d].{9} ", line) and line[2:11] != "+++++++++":
            raise SystemExit(f"Existing item differs at {dest}: {line}")
    total = re.search(r"Total transferred file size: ([\d,]+)", probe)
    require(total, "rsync did not report transfer size")
    room(dest, int(total[1].replace(",", "")))
    plans.append((src, dest))
    print(f"  {src} -> {dest}", flush=True)

metadata = {}
for part in ("compose", "standalone", "shares"):
    for f in (bundle / part).rglob("*"):
        require(not f.is_symlink(), f"Unexpected link: {f}")
        if f.is_file():
            target = safe_target(out / f.relative_to(bundle))
            content = remap(f.read_bytes().decode(errors="surrogateescape")).encode(errors="surrogateescape")
            require(not target.exists() or target.read_bytes() == content, f"Mapping collision: {target}")
            metadata[target] = content
            if not target.exists():
                room(target, len(content))
dump_files = list((bundle / "databases").glob("*.sql.gz"))
for f in dump_files:
    target = safe_target(dumps / f.name)
    if target.exists():
        subprocess.run(["cmp", "-s", f, target], check=True)
    else:
        room(target, f.stat().st_size)
images = bundle / "images/local-images.tar.gz"
volumes = sorted((bundle / "volumes").glob("*.tar.gz"))
complete = set()
if volumes or images.exists():
    require(shutil.which("docker"), "Docker is required")
    docker_root = Path(output("docker", "info", "--format", "{{.DockerRootDir}}"))
    existing = set(output("docker", "volume", "ls", "-q").splitlines())
    if images.exists():
        with tarfile.open(images) as tar:
            room(docker_root, sum(f.size for f in tar))
            manifest = json.load(tar.extractfile("manifest.json"))
            tags = set(output("docker", "image", "ls", "--format", "{{.Repository}}:{{.Tag}}").splitlines())
            for item in manifest:
                for tag in item.get("RepoTags") or []:
                    if tag in tags:
                        image_id = output("docker", "image", "inspect", "-f", "{{.Id}}", tag)
                        sha = hashlib.sha256(tar.extractfile(item["Config"]).read()).hexdigest()
                        require(image_id == "sha256:" + sha, f"Existing image differs: {tag}")
for archive in volumes:
    name = archive.name[:-7]
    require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]*", name), f"Invalid volume {name}")
    with tarfile.open(archive) as tar:
        size = sum(f.size for f in tar)
    if name in existing:
        mount = Path(output("docker", "volume", "inspect", "-f", "{{.Mountpoint}}", name))
        if any(mount.iterdir()) and not safe_target(stage / ("pending-" + name)).exists():
            subprocess.run(["tar", "-C", mount, "--compare", "-zf", archive], check=True)
            complete.add(name)
            continue
    room(docker_root, size)
    room(stage, size)
if args.dry_run:
    print("Dry run complete. No files copied.")
    raise SystemExit(0)

# Never replace an existing file, even if it appeared since preflight.
for src, dest in plans:
    subprocess.run([*sync, "--mkpath", "--ignore-existing", "--info=progress2", src, str(dest) + "/"], check=True)
    diff = output(*sync, "--dry-run", "--itemize-changes", src, str(dest) + "/")
    require(not diff, f"File or metadata verification failed at {dest}: {diff}")

print("3/6 Loading local images", flush=True)
if images.exists():
    subprocess.run(["docker", "load", "--input", images], check=True)
print("4/6 Restoring and verifying Docker volumes", flush=True)
for archive in volumes:
    name = archive.name[:-7]
    if name in complete:
        continue
    if name not in existing:
        subprocess.run(["docker", "volume", "create", name], check=True)
    mount = Path(output("docker", "volume", "inspect", "-f", "{{.Mountpoint}}", name))
    stage.mkdir(parents=True, exist_ok=True)
    marker = safe_target(stage / ("pending-" + name))
    if not marker.exists():
        require(not any(mount.iterdir()), f"Volume changed after preflight: {name}")
        marker.touch(exist_ok=False)
    # Extract away from the live volume. A restart can safely repeat the merge.
    with tempfile.TemporaryDirectory(dir=stage) as tmp:
        unpack = Path(tmp) / "volume"
        unpack.mkdir()
        subprocess.run(["tar", "-C", unpack, "-xzf", archive], check=True)
        subprocess.run(["rsync", "-aHAX", "--numeric-ids", "--ignore-existing",
                        str(unpack) + "/", str(mount) + "/"], check=True)
    subprocess.run(["tar", "-C", mount, "--compare", "-zf", archive], check=True)
    marker.unlink()

print("5/6 Preparing the apps for Migration Center", flush=True)



def publish(dest, content):
    if dest.exists():
        if isinstance(content, bytes):
            require(dest.read_bytes() == content, f"Existing file changed: {dest}")
        else:
            subprocess.run(["cmp", "-s", content, dest], check=True)
        return
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=dest.parent) as tmp:
        if isinstance(content, bytes):
            tmp.write(content)
        else:
            with content.open("rb") as src:
                shutil.copyfileobj(src, tmp)
        tmp.flush()
        os.fsync(tmp.fileno())
        os.fchown(tmp.fileno(), 0, gid)
        os.fchmod(tmp.fileno(), 0o640)
        try:
            os.link(tmp.name, dest)
        except FileExistsError:
            pass
        subprocess.run(["cmp", "-s", tmp.name, dest], check=True)


for part in ("compose", "standalone", "shares"):
    (out / part).mkdir(parents=True, exist_ok=True)
for path, content in metadata.items():
    publish(path, content)
print("6/6 Database dumps", flush=True)
for f in dump_files:
    publish(dumps / f.name, f)
print(f'Now open Feather → Settings → Migration Center → "Feather export bundle" → path: {out}')
print("Review each app, import, and start them from Apps. Your old server is unchanged.")
PY
