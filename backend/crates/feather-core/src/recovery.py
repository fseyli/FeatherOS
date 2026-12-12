"""Embedded by feather-agent. The Rust boundary validates paths, keys and operation."""
import contextlib
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import shutil
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time


def run(*args, timeout=120, out=subprocess.PIPE):
    return subprocess.run(args, stdout=out, stdin=subprocess.DEVNULL, check=True,
                          timeout=timeout).stdout


def physical(path):
    """Collapse partitions to the parent, and stacked devices to all leaves."""
    dev = os.stat(path).st_dev
    node = Path(f"/sys/dev/block/{os.major(dev)}:{os.minor(dev)}")
    if not node.exists():
        return []

    def leaves(entry):
        entry = entry.resolve(strict=True)
        if (entry / "partition").exists():
            entry = entry.parent
        children = list((entry / "slaves").iterdir())
        if children:
            groups = [leaves(child) for child in children]
            return set().union(*groups) if all(groups) else set()
        if "virtual" in entry.parts:
            return set()
        return {entry.name}
    try:
        return sorted(leaves(node))
    except OSError:
        return []


def require_mount(repo):
    parent = Path(repo)
    while not parent.exists():
        parent = parent.parent
    if parent.resolve() != parent or parent.stat().st_dev == os.stat("/").st_dev:
        raise RuntimeError("USB repository is not on a separate mounted filesystem")


def sqlite_copy(source, target):
    deadline = time.monotonic() + 120

    def progress(*_):
        if time.monotonic() >= deadline:
            raise TimeoutError("SQLite snapshot timed out")

    with contextlib.closing(sqlite3.connect(source.as_uri() + "?mode=ro", uri=True)) as live, \
            contextlib.closing(sqlite3.connect(target)) as copy:
        live.execute("PRAGMA trusted_schema=OFF")
        live.backup(copy, pages=512, progress=progress)
        copy.execute("PRAGMA trusted_schema=OFF")
        if copy.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
            raise ValueError("SQLite integrity check failed")


def databases(root):
    def fail(error):
        raise error
    if root.is_file():
        yield root
    else:
        for folder, _, files in os.walk(root, onerror=fail):
            for name in files:
                yield Path(folder) / name


def consistent(sources, stage, repo):
    records = []
    seen = set()
    for root in sources:
        for path in databases(root):
            if path.suffix.lower() not in (".db", ".sqlite", ".sqlite3") or path in seen:
                continue
            if path.is_relative_to(repo) or not stat.S_ISREG(path.lstat().st_mode):
                continue
            seen.add(path)
            if path.resolve(strict=True) != path:
                raise ValueError("unsafe SQLite path")
            with path.open("rb") as f:
                if f.read(16) != b"SQLite format 3\x00":
                    continue
            dest = stage / f"{len(records)}.sqlite"
            if shutil.disk_usage(stage).free < path.stat().st_size + (256 << 20):
                raise OSError("insufficient export space")
            sqlite_copy(path, dest)
            records.append(dict(source=str(path), engine="sqlite", file=dest.name))

    # Only opt-in PostgreSQL containers whose data directory is within this job.
    if Path("/var/run/docker.sock").exists():
        ids = run("docker", "ps", "-aq", "--filter", "label=dev.featheros.backup=postgres").split()
        for cid in ids:
            info = json.loads(run("docker", "inspect", cid))[0]
            for mount in info["Mounts"]:
                if mount["Destination"] != "/var/lib/postgresql/data":
                    continue
                path = Path(mount["Source"]).resolve()
                if not any(path.is_relative_to(src) for src in sources):
                    continue
                dest = stage / f"{len(records)}.pgdump"
                with dest.open("xb") as output:
                    run("docker", "exec", "-u", "postgres", cid, "pg_dump",
                        "--no-password", "-Fc", "-d", "postgres", timeout=1800, out=output)
                with dest.open("rb") as dump:
                    if dump.read(5) != b"PGDMP":
                        raise ValueError("invalid database archive")
                records.append(dict(source=str(path), engine="postgres", file=dest.name,
                                    database="postgres", container=info["Name"]))
    if records:
        (stage / "manifest.json").write_text(json.dumps(records))
    return records


def coverage(sources, repo):
    """Only count paths present at backup time. Match the server's folder map."""
    roots = set(sources)
    data = Path("/DATA")
    if data in roots:
        roots.update(p for p in data.iterdir() if p.is_dir() and not p.is_symlink())
    for base in list(roots):
        if base.parent == data and base.name.lower() == "backups" and base.is_dir():
            roots.update(p for p in base.iterdir() if p.is_dir() and not p.is_symlink())
    return {str(p): physical(p) for p in roots if not p.is_relative_to(repo)}


def backup(job, work, repo):
    sources = sorted(set(map(Path, job["sources"])))
    for src in sources:
        if not src.is_absolute() or src.resolve(strict=True) != src or src.is_relative_to(repo):
            raise ValueError("invalid source or source inside repository")
    if repo.is_absolute() and shutil.disk_usage(repo).free < 256 << 20:
        raise OSError("insufficient backup headroom")
    if shutil.disk_usage(work).free < 256 << 20:
        raise OSError("insufficient state headroom")
    placement = coverage(sources, repo)
    stage = work / "exports"
    if stage.exists():
        shutil.rmtree(stage)
    stage.mkdir(mode=0o700)
    try:
        apps = consistent(sources, stage, repo) if job["app"] else []
        args = ["restic", "backup", "--json"]
        if repo.is_absolute() and any(repo.is_relative_to(src) for src in sources):
            if any(c in str(repo) for c in "*?[\\"):
                raise ValueError("cannot safely exclude nested repository")
            args.extend(["--exclude", str(repo)])
        # An embedded agent may live inside the state tree. Never archive
        # its repository passphrases beside the protected data.
        private = work.parent.parent
        if any(src.is_relative_to(private) for src in sources):
            raise ValueError("private agent state cannot be a backup source")
        if any(private.is_relative_to(src) for src in sources):
            args.extend(["--exclude", str(private / "backup-keys")])
        if apps:
            args.append(str(stage))
        args.extend(map(str, sources))
        with tempfile.TemporaryFile(dir=work) as output:
            run(*args, timeout=86400, out=output)
            output.seek(0)
            summary = next(row for row in map(json.loads, output) if row.get("message_type") == "summary")
        snap = summary["snapshot_id"]
        daily, weekly, monthly = job["keep"]
        if any(job["keep"]):
            run("restic", "forget", "--prune", "--keep-daily", str(max(daily, 1)),
                "--keep-weekly", str(weekly), "--keep-monthly", str(monthly), timeout=7200)
        snapshots = json.loads(run("restic", "snapshots", "--json"))
        saved, = [s for s in snapshots if s["id"].startswith(snap)]
        if not set(map(str, sources)).issubset(saved["paths"]):
            raise ValueError("snapshot lacks requested paths")
        return dict(snapshot=saved["id"], paths=list(map(str, sources)),
                    apps=apps, retained=[s["id"] for s in snapshots],
                    bytes=summary["total_bytes_processed"],
                    sourceDisks=placement,
                    disks=physical(repo) if repo.is_absolute() else [])
    finally:
        shutil.rmtree(stage)


def drill(job, work):
    snap = job["snapshot"]
    # Keep the manifest off the heap, even for millions of files.
    with tempfile.TemporaryDirectory(dir=work) as tmp, tempfile.TemporaryFile(dir=work) as manifest:
        root = Path(tmp)
        free = shutil.disk_usage(root).free
        reserve = max(256 << 20, free // 10)
        if free <= reserve:
            raise OSError("insufficient restore space")
        if job["cursor"] is None:
            # The existing on-demand drill still tests the entire snapshot.
            info, = json.loads(run("restic", "snapshots", "--json", snap))
            size = json.loads(run("restic", "stats", "--json", snap, timeout=300))["total_size"]
            if not size or size > free - reserve:
                raise OSError("insufficient full restore space or empty snapshot")
            run("restic", "restore", snap, "--target", tmp, "--verify", timeout=7200)
            return dict(snapshot=snap, paths=info["paths"], bytes=size, full=True)

        def cap_manifest():
            size = min(free - reserve, 2 << 30)
            resource.setrlimit(resource.RLIMIT_FSIZE, (size, size))

        subprocess.run(["restic", "ls", "--json", snap], check=True, stdout=manifest,
                       timeout=300, preexec_fn=cap_manifest)
        limit = min(512 << 20, (shutil.disk_usage(root).free - reserve) // 2)

        def eligible():
            manifest.seek(0)
            for line in manifest:
                row = json.loads(line)
                if row.get("type") != "file" or not 0 < row.get("size", 0) <= limit:
                    continue
                path = row["path"]
                if (path.startswith("/") and ".." not in Path(path).parts and
                        not any(c in path for c in "*?[\\\n\r")):
                    yield row

        count = sum(1 for _ in eligible())
        if not count:
            raise RuntimeError("no eligible nonempty file for restore")
        index = job["cursor"] % count
        chosen = next(item for i, item in enumerate(eligible()) if i == index)
        path = chosen["path"]
        run("restic", "restore", snap, "--target", tmp, "--include", path,
            "--verify", timeout=1800)
        file = root / path.lstrip("/")
        if file.resolve(strict=True) != file or not file.is_file() or file.stat().st_size != chosen["size"]:
            raise ValueError("restore does not match manifest")
        with file.open("rb") as f:
            digest = hashlib.file_digest(f, "sha256").hexdigest()
        # Compare with the selected file in the exact immutable snapshot,
        # independently of the restored path and its metadata.
        with tempfile.TemporaryFile(dir=work) as expected:
            if shutil.disk_usage(root).free < reserve + chosen["size"]:
                raise OSError("insufficient verification space")
            run("restic", "dump", snap, path, timeout=600, out=expected)
            expected.seek(0)
            if hashlib.file_digest(expected, "sha256").hexdigest() != digest:
                raise ValueError("restored file digest mismatch")
        return dict(snapshot=snap, paths=[path], bytes=chosen["size"], sha256=digest, full=False)


def main(job):
    os.umask(0o077)
    repo = Path(os.environ["RESTIC_REPOSITORY"])
    key = Path(os.environ["RESTIC_PASSWORD_FILE"])
    if job["kind"] == "usb":
        require_mount(repo)
    if job["op"] == "mount":
        return {}
    work = key.parent.parent / "recovery" / key.stem
    work.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (work / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        repo_id = json.loads(run("restic", "cat", "config"))["id"]
        if not re.fullmatch("[a-f0-9]{64}", repo_id):
            raise ValueError("invalid repository identity")
        result = drill(job, work) if job["op"] == "drill" else backup(job, work, repo)
        return dict(result, repository=repo_id)


if __name__ == "__main__":
    try:
        print(json.dumps(main(json.load(sys.stdin))))
    except Exception as err:
        print(f"Recovery operation failed: {type(err).__name__}", file=sys.stderr)
        sys.exit(1)
