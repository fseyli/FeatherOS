"""Privileged data-only checkpoint. No Compose input or supplied file paths."""
import ctypes
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile


def run(*args, timeout=60):
    return subprocess.run(args, check=True, timeout=timeout, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE).stdout


def mounts(stack):
    ids = run("docker", "ps", "-aq", "--filter", f"label=com.docker.compose.project={stack}").split()
    if not ids:
        raise ValueError("no prior containers")
    images, paths = {}, set()
    for info in json.loads(run("docker", "inspect", *ids)):
        labels = info["Config"]["Labels"]
        service = labels["com.docker.compose.service"]
        if not re.fullmatch(r"[a-zA-Z0-9_.-]+",service) or labels["com.docker.compose.project"] != stack:
            raise ValueError("invalid service identity")
        if info["State"]["Running"] or info["State"]["Restarting"]:
            raise ValueError("application is still running")
        digest = info["Image"]
        if not re.fullmatch("sha256:[0-9a-f]{64}", digest) or images.setdefault(service,digest) != digest:
            raise ValueError("inconsistent service image")
        for volume in info["Mounts"]:
            if not volume["RW"] or volume["Type"] == "tmpfs":
                continue
            source = Path(volume["Source"])
            if volume["Type"] == "volume":
                name = volume["Name"]
                if not re.fullmatch("[a-zA-Z0-9][a-zA-Z0-9_.-]*",name):
                    raise ValueError("invalid volume")
                meta, = json.loads(run("docker","volume","inspect",name))
                allowed = (meta["Driver"] == "local" and not meta.get("Options") and
                           (meta.get("Labels") or {}).get("com.docker.compose.project")==stack and
                           source == Path("/var/lib/docker/volumes") / name / "_data")
            else:
                allowed = volume["Type"] == "bind" and source.is_relative_to(Path("/DATA/AppData") / stack)
            if not allowed or source.resolve(strict=True) != source or not source.is_dir() or source.is_mount():
                raise ValueError("requires an exclusive application data directory")
            paths.add(source)
    return images, sorted(path for path in paths if not any(p in paths for p in path.parents))


def verify_idle(paths):
    # Never exchange a mounted directory or touch a shared writer's files.
    for row in Path("/proc/self/mountinfo").read_text().splitlines():
        point = Path(row.split()[4].replace("\\040"," "))
        if any(point.is_relative_to(path) for path in paths):
            raise ValueError("data contains a mount")
    ids = run("docker", "ps", "-q").split()
    if ids:
        for container in json.loads(run("docker","inspect",*ids)):
            for item in container["Mounts"]:
                if item.get("Source"):
                    src=Path(item["Source"])
                    if any(src.is_relative_to(path) or path.is_relative_to(src) for path in paths):
                        raise ValueError("shared live data")


def schemas(root):
    result = {}
    for path in root.rglob("*"):
        if path.suffix.lower() not in (".db",".sqlite",".sqlite3") or path.is_symlink() or not path.is_file():
            continue
        with path.open("rb") as f:
            if f.read(16) != b"SQLite format 3\x00":
                continue
        # Inspect a private copy, including committed WAL transactions.
        with tempfile.TemporaryDirectory() as temp:
            clone = Path(temp) / "copy"
            shutil.copyfile(path,clone)
            wal = Path(str(path)+"-wal")
            if wal.is_file() and not wal.is_symlink():
                shutil.copyfile(wal,str(clone)+"-wal")
            db = sqlite3.connect(clone)
            try:
                db.execute("PRAGMA trusted_schema=OFF")
                if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
                    raise ValueError("database integrity check failed")
                version = db.execute("PRAGMA user_version").fetchone()[0]
                schema = db.execute("SELECT sql FROM sqlite_schema ORDER BY type,name").fetchall()
                result[str(path.relative_to(root))] = [version,hashlib.sha256(json.dumps(schema).encode()).hexdigest()]
            finally:
                db.close()
    return result


def copy(source, dest):
    size = int(run("du","-sx","--block-size=1","--apparent-size",source,timeout=300).split()[0])
    if shutil.disk_usage(dest).free < size + (256 << 20):
        raise OSError("insufficient recovery space")
    run("rsync","-aHAXx","--numeric-ids","--fsync",str(source)+"/",dest,timeout=3600)
    if run("rsync","-aHAXxnic","--numeric-ids","--delete",str(source)+"/",dest,timeout=3600):
        raise ValueError("checkpoint mismatch")
    run("sync","-f",dest)


def exchange(left,right):
    # Both directories stay recoverable across a power cut.
    rename = ctypes.CDLL(None,use_errno=True).renameat2
    if rename(-100,os.fsencode(left),-100,os.fsencode(right),2):
        raise OSError(ctypes.get_errno(),"directory exchange failed")
    run("sync","-f",right)


def checkpoint(directory,stack,restore):
    if not re.fullmatch("[a-z0-9][a-z0-9_-]{0,62}",stack):
        raise ValueError("invalid stack")
    os.umask(0o077)
    root=directory/"app-checkpoints"
    root.mkdir(exist_ok=True)
    saved=root/stack
    with (root/(stack+".lock")).open("a") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX | fcntl.LOCK_NB)
        if not restore:
            images,paths=mounts(stack)
            verify_idle(paths)
            tmp=Path(tempfile.mkdtemp(dir=root))
            try:
                records=[]
                for i,path in enumerate(paths):
                    dest=tmp/str(i)
                    dest.mkdir()
                    copy(path,dest)
                    records.append(dict(path=str(path),schemas=schemas(dest)))
                report=dict(images=images,records=records)
                (tmp/"checkpoint.json").write_text(json.dumps(report))
                run("sync","-f",tmp)
                if saved.exists():
                    exchange(tmp,saved)
                else:
                    os.rename(tmp,saved)
                    run("sync","-f",root)
                return images
            finally:
                if tmp.exists():
                    shutil.rmtree(tmp)
        report=json.loads((saved/"checkpoint.json").read_text())
        paths=[Path(r["path"]) for r in report["records"]]
        verify_idle(paths)
        # Validate every volume before switching even one. Keep failed data
        # after an exchange, including when the filesystem flush fails.
        pending = []
        try:
            for i,path in enumerate(paths):
                if path.resolve(strict=True)!=path or not path.is_dir():
                    raise ValueError("data location changed")
                fresh=Path(tempfile.mkdtemp(prefix=".feather-failed-",dir=path.parent))
                pending.append((fresh,path))
                copy(saved/str(i),fresh)
                if schemas(fresh)!=report["records"][i]["schemas"]:
                    raise ValueError("incompatible database checkpoint")
            while pending:
                fresh,path = pending.pop()
                exchange(fresh,path)
        finally:
            for fresh,_ in pending:
                shutil.rmtree(fresh)
        return report["images"]


if __name__=="__main__":
    print(json.dumps(checkpoint(Path(sys.argv[1]),sys.argv[2],sys.argv[3]=="restore")))
