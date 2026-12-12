"""Track data mount identities in agent-private state, without modifying disks."""
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


def decode(field):
    return re.sub(r"\\([0-7]{3})", lambda m: chr(int(m[1], 8)), field)


def scan(text):
    result = {}
    for line in text.splitlines():
        fields = line.split()
        tail = fields.index("-")
        path = decode(fields[4])
        if path == "/DATA" or path.startswith("/DATA/"):
            result[path] = (fields[2], fields[3], fields[tail+1], decode(fields[tail+2]))
    return result


def identity(mount):
    _, root, fs, source = mount
    if source == "feather-unavailable":
        return None
    if source.startswith("/dev/"):
        query = subprocess.run(["blkid", "-s", "UUID", "-o", "value", source],
                               capture_output=True, text=True, timeout=8)
        if query.returncode or not query.stdout.strip():
            return None
        source = "UUID=" + query.stdout.strip()
    return [source, root, fs]


def configured(text):
    result = {}
    for line in text.splitlines():
        fields = line.split()
        if len(fields) < 4 or fields[0].startswith("#"):
            continue
        path = decode(fields[1])
        if path == "/DATA" or path.startswith("/DATA/"):
            result[path] = fields[0].strip() if fields[0].startswith("UUID=") else ""
    return result


def reconcile(known, mounts, required, identify=identity):
    result = {}
    for path in sorted(set(known) | set(required) | set(mounts)):
        current = mounts.get(path)
        actual = identify(current) if current else None
        expected = known.get(path)
        uuid = required.get(path)
        if not actual or (expected and expected != actual) or (uuid and actual[0] != uuid):
            result[path] = None
        else:
            known[path] = actual
            result[path] = list(current[:3])
    return result


def publish(path, data, mode):
    raw = json.dumps(data, sort_keys=True).encode()
    if path.exists() and path.read_bytes() == raw:
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as file:
        file.write(raw)
        file.flush()
        os.fchmod(file.fileno(), mode)
        os.fsync(file.fileno())
    os.replace(file.name, path)
    fd = os.open(path.parent, os.O_DIRECTORY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def protect(path):
    target = Path(path)
    if (not target.is_absolute() or not target.is_relative_to("/DATA") or
            target.resolve() != target or ".." in target.parts):
        raise ValueError("unsafe mount path")
    if not target.exists():
        target.mkdir(mode=0o700)
    # A Docker restart policy can run before the daemon processes requests.
    # Cover the fallback directory with an empty, read-only filesystem.
    subprocess.run(["mount", "-t", "tmpfs", "-o", "ro,mode=000,size=4k,nosuid,nodev,noexec",
                    "feather-unavailable", path], check=True, timeout=10)


def main(state, status, boot):
    with (state / "mounts.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        file = state / "mounts.json"
        known = json.loads(file.read_text()) if file.exists() else {}
        mounts = scan(Path("/proc/self/mountinfo").read_text())
        entries = configured(Path("/etc/fstab").read_text()) if Path("/etc/fstab").exists() else {}
        result = reconcile(known, mounts, entries)
        publish(file, known, 0o600)
        publish(status, result, 0o644)
        if boot:
            hidden = []
            for path, active in result.items():
                if active or any(Path(path).is_relative_to(p) for p in hidden):
                    continue
                if path not in mounts or mounts[path][-1] != "feather-unavailable":
                    protect(path)
                hidden.append(path)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3] == "boot")
