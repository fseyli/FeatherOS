"""Version-to-version contracts on a disposable Linux runner with a real restic repository."""
import contextlib
import json
import os
from pathlib import Path
import socket
import sqlite3
import tarfile
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

from recovery import ROOT, STATE, DB, DATA, KEY, api, run, wait

BASE = "http://127.0.0.1:18187/api/v1/"
NEW = ROOT / "backend/target/debug"
OLD = ROOT / "previous-bin"
CONFIG = Path("/tmp/upgrade.toml")
USER = dict(username="owner", password="household-test-password")


def request(path, token=None, data=None, method=None, expected=200, headers=None):
    headers = dict(headers or {})
    if token:
        headers["Authorization"] = "Bearer " + token
    if isinstance(data, dict):
        data = json.dumps(data).encode()
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(BASE + path, data, headers, method=method)
    try:
        result = urllib.request.urlopen(req, timeout=30)
    except urllib.error.HTTPError as e:
        result = e
    with result:
        assert result.code == expected, (path.split("?")[0], result.code, expected)
        raw = result.read()
        if result.headers.get_content_type() == "application/json":
            return json.loads(raw)
        return raw


@contextlib.contextmanager
def server(folder):
    agent = subprocess.Popen([folder / "feather-agent", "--group", "root", "--socket",
                              "/run/feather/test.sock", "--config", CONFIG])
    try:
        wait(lambda: Path("/run/feather/test.sock").exists())
        daemon = subprocess.Popen([folder / "feather-daemon", "--config", CONFIG])
        try:
            def started():
                assert daemon.poll() is None and agent.poll() is None
                try:
                    return api("health")
                except urllib.error.URLError:
                    return None
            health = wait(started, 40)
            assert health["version"].startswith("0.4." if folder == OLD else "0.5.")
            yield
        finally:
            daemon.terminate()
            daemon.wait(timeout=30)
    finally:
        agent.terminate()
        agent.wait(timeout=30)


def pair(username, name, platform="android"):
    device = request("auth/device-token", data=dict(username=username, password=USER["password"],
                                                     deviceName=name, platform=platform))
    assert {"deviceId", "deviceName", "platform", "token", "tokenPrefix", "scopes"} <= device.keys()
    return device


def upload(token, device, expected=200):
    return request(f"sync/chunk?deviceId={device}&targetFolder=Camera&relPath=photo&total=5",
                   token, b"album", "PUT", expected)


def restore(destination):
    dest = Path("/tmp/restore-" + str(time.time_ns()))
    key = Path("/var/lib/feather-agent/backup-keys") / (destination["keyId"] + ".key")
    run("restic", "-r", "/DATA/repo", "--password-file", key, "restore", "latest",
        "--verify", "--target", dest)
    assert (dest / "DATA/House/photo").read_bytes() == b"family"


def operation(name, **fields):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(15)
        sock.connect("/run/feather/test.sock")
        sock.sendall(json.dumps(dict(version=1, op=dict(op=name, **fields))).encode() + b"\n")
        with sock.makefile("rb") as response:
            return json.loads(response.readline())


def check_agent():
    from unittest.mock import patch
    sys.path.insert(0, str(ROOT / "os-builder"))
    import signing

    assert operation("ping")["event"] == "value"
    assert operation("run", program="lsblk", args=["-J"], timeout_secs=10)["code"] == 0
    assert operation("run", program="fixture-not-allowed", args=[], timeout_secs=10)["event"] == "error"

    # This runner has no installed OS or trust store. Only use non-executable fixture bytes.
    trust = Path("/etc/feather-release-keys")
    trust.mkdir()
    with tempfile.TemporaryDirectory() as tmp:
        signer = Path(tmp) / "signer"
        with patch.dict(os.environ, REHEARSE="yes"):
            signing.initialize(signer)
        (trust / "test.pem").write_bytes((signer / "release.pem").read_bytes())
        stage = Path(tmp) / "payload"
        stage.mkdir()
        for name in ("feather-daemon", "feather-agent", "feather"):
            (stage / name).write_bytes(name.encode())
        signing.payload(stage, signer / "private", "0.5.0", "amd64")
        (stage / "feather-agent").write_bytes(b"modified")
        archive = STATE / "updates/incoming/test.tar.gz"
        archive.parent.mkdir(exist_ok=True, parents=True)
        with tarfile.open(archive, "w:gz") as package:
            for item in stage.iterdir():
                package.add(item, arcname=item.name)
        result = operation("feather_self_update", archive_path=str(archive),
                           expected_sha256=signing.digest(archive), target_version="0.5.0")
        assert result["event"] == "error" and "signature" in str(result["error"]), result


def exercise():
    assert os.environ.get("GITHUB_ACTIONS") == "true" and os.geteuid() == 0
    assert not STATE.exists() and not Path("/DATA").exists()
    DATA.mkdir(parents=True)
    STATE.mkdir()
    (DATA / "photo").write_bytes(b"family")
    CONFIG.write_text('http_bind="127.0.0.1:18187"\nhttps_enabled=false\ncookie_secure=false\n'
                      'data_dir="/var/lib/featheros"\n[agent]\nmode="socket"\nsocket="/run/feather/test.sock"\n')
    with server(OLD):
        api("auth/setup", USER)
        for role in ("member", "viewer"):
            api("auth/users", dict(username=role, role=role, password=USER["password"]))
        pc = pair("owner", "desktop", "windows")["token"]
        phone = pair("owner", "old-phone")
        assert upload(pc, "desktop")["done"]
        link = api("files/links", dict(path="/House/photo", maxDownloads=1))
        expired = api("files/links", dict(path="/House/photo", expiresInHours=1))
        with sqlite3.connect(DB) as db:
            db.execute("UPDATE file_share_links SET expires_at=1 WHERE id=?", (expired["id"],))
            db.execute("INSERT INTO settings VALUES('private-credential','SECRET_FIXTURE')")
        dest = api("backups/destinations", dict(name="local", kind="local", target="/DATA/repo", passphrase=KEY))
        api("backups/jobs", dict(name="family", destinationId=dest["id"],
                                 sourcePaths=[str(DATA)], schedule="hourly"))
        wait(lambda: any(r["status"] == "success" for r in api("backups/overview")["recentRuns"]))
        restore(dest)
    with server(NEW):
        check_agent()
        assert api("auth/me")["username"] == "owner"
        paths = api("openapi.json")["paths"]
        for name in ("auth/login", "auth/me", "auth/device-token", "sync/check", "sync/chunk",
                     "jobs", "jobs/{id}/events", "backups/overview", "backups/jobs",
                     "system/cloud-update", "system/cloud-update/apply"):
            assert "/api/v1/" + name in paths, name
        assert set(paths["/api/v1/sync/chunk"]) >= {"get", "put"}
        assert {"destinations", "jobs", "recentRuns", "readiness"} <= api("backups/overview").keys()
        assert {"currentVersion", "arch", "host", "config"} <= api("system/cloud-update").keys()
        assert upload(pc, "desktop")["done"]
        member = pair("member", "member-phone")["token"]
        viewer = pair("viewer", "viewer-phone")["token"]
        assert request("auth/status", member)["user"]["username"] == "member"
        assert upload(member, "family-mobile")["done"]
        upload(member, "desktop", 403)
        upload(viewer, "viewer", 403)
        for token in (member, viewer):
            for resource in ("shares", "files/links", "jobs", "backups/overview", "system/cloud-update"):
                request(resource, token, expected=403)
            request("files/download?path=/House/photo", token, expected=404)
            request("files/download?path=/Backups/desktop/Camera/photo", token, expected=404)
            request("media/gallery/libraries", token, dict(name="other", path="/House"),
                    expected=403 if token == viewer else 404)
        assert request("files/download?path=/Backups/family-mobile/Camera/photo", member) == b"album"
        assert request("share/" + link["token"]) == b"family"
        request("share/" + link["token"], expected=400)
        request("share/" + expired["token"], expected=400)
        old = phone["token"]
        mt = request("media/token", old, {})["token"]
        url = "media/gallery/libraries?mt=" + mt
        request(url)
        request(f"auth/device-token/{phone['deviceId']}/lost", pc, {})
        request(url, expected=401)
        assert request("device/status", old)["lost"]
        request("files/list", old, expected=401)
        request("device/wiped", old, {})
        replacement = pair("owner", "replacement")["token"]
        assert request("auth/me", replacement)["username"] == "owner"
        revoked = pair("owner", "revoked")
        request(f"auth/device-token/{revoked['deviceId']}", pc, method="DELETE")
        secret = dict(passphrase="test-only-recovery")
        encrypted = request("backups/recovery-bundle", pc, secret)
        inventory = request("backups/recovery-bundle/inspect", pc, dict(bundle=encrypted, **secret))
        assert inventory["backupJobs"][0][0] == "family"
        for value in ("SECRET_FIXTURE", KEY, pc, old, secret["passphrase"]):
            assert value not in json.dumps(inventory)
        bundle = request("recovery/support-bundle", pc, {})
        for private in (b"/DATA", b"SECRET_FIXTURE", KEY.encode(), pc.encode(), old.encode()):
            assert private not in bundle
        restore(dest)
    for folder in (NEW, OLD, NEW):
        with server(folder):
            api("auth/login", USER)
            request("auth/me", old, expected=401)
            request("auth/me", revoked["token"], expected=401)
            assert request("auth/me", replacement)["username"] == "owner"
            assert request("files/download?path=/Backups/desktop/Camera/photo", pc) == b"album"
            assert api("backups/overview")["jobs"][0]["name"] == "family"
            restore(dest)
    print("v0.4 upgrade, revocation, restart, schema rollback and verified restores passed")


def android():
    with tempfile.TemporaryDirectory() as tmp:
        cfg = Path(tmp) / "android.toml"
        cfg.write_text(f'http_bind="127.0.0.1:18187"\nhttps_enabled=false\ncookie_secure=false\n'
                       f'data_dir="{tmp}"\nfiles_root="{tmp}"\n[agent]\nmode="embedded"\n')
        daemon = subprocess.Popen([NEW / "feather-daemon", "--config", cfg])
        try:
            def ready():
                assert daemon.poll() is None
                try:
                    return api("health")
                except urllib.error.URLError:
                    return None
            wait(ready)
            api("auth/setup", USER)
            subprocess.run(["./gradlew", "--no-daemon", ":app:testDebugUnitTest"],
                           cwd=ROOT / "previous/android-client", check=True)
            assert (Path(tmp) / "Backups/previous-android/Camera/test.txt").read_bytes() == b"offline fixture"
        finally:
            daemon.terminate()
            daemon.wait(timeout=30)


if __name__ == "__main__":
    android() if sys.argv[1:] == ["android"] else exercise()
