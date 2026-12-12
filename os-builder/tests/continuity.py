"""Exercise only synthetic data on fresh, disposable Ubuntu runners."""
import contextlib
import http.server
import io
import json
import os
from pathlib import Path
import socket
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
import wave
import zipfile

import websocket
from recovery import ROOT, STATE, DB, DATA, HTTP, KEY, api, run, wait

BIN = ROOT / "backend/target/debug"
CONFIG = Path("/tmp/continuity.toml")
AGENT = Path("/var/lib/feather-agent")
RUNTIME = Path("/run/feather")
BASE = "http://127.0.0.1:18187/api/v1/"
USER = dict(username="owner", password="fixture-only-password")
APP = Path("/DATA/AppData/demo")


@contextlib.contextmanager
def process(*args, **env):
    child = subprocess.Popen(args, env={**os.environ, **env})
    try:
        yield child
    finally:
        if child.poll() is None:
            child.terminate()
            child.wait(timeout=30)


def ready():
    try:
        return api("health")
    except urllib.error.URLError:
        return False


def guard():
    run(BIN / "feather-agent", "--guard-storage")
    return json.loads((RUNTIME / "volumes.json").read_text())


def disks():
    volume = Path("/DATA/Archive")
    volume.mkdir()
    for i in range(2):
        file = f"/tmp/archive-{i}.img"
        run("truncate", "-s", "64M", file)
        run("mkfs.ext4", "-q", "-F", file)
        run("mount", "-o", "loop", file, volume)
        if i == 0:
            assert guard()[str(volume)]
            run("umount", volume)
        # Both absence and an unexpected UUID must fail closed.
        assert guard()[str(volume)] is None
        with contextlib.suppress(OSError):
            (volume / "leaked").touch()
        assert not (volume / "leaked").exists()
        run("umount", volume)
        if i == 1:
            run("umount", volume)
    guard()
    small = Path("/DATA/Small")
    small.mkdir()
    run("mount", "-t", "tmpfs", "-o", "size=16m", "small", small)
    assert guard()[str(small)]


def action(name, verb):
    jar = next(h.cookiejar for h in HTTP.handlers if hasattr(h, "cookiejar"))
    cookies = "; ".join(f"{c.name}={c.value}" for c in jar)
    sock = websocket.create_connection(BASE.replace("http:", "ws:") + f"stacks/{name}/run?action={verb}",
                                       cookie=cookies, suppress_origin=True, timeout=240)
    try:
        while raw := sock.recv():
            event = json.loads(raw)
            print(event)
            if event["type"] in ("error", "done"):
                return event
    finally:
        sock.close()
    raise AssertionError("no terminal job event")


def records(directory):
    with sqlite3.connect(f"file:{directory}/records.db?mode=ro", uri=True) as db:
        return (db.execute("PRAGMA user_version").fetchone()[0],
                db.execute("SELECT value FROM records").fetchone()[0])


def revision(broken):
    code = """import sqlite3, time, pathlib
path = pathlib.Path('/data/records.db')
new = not path.exists()
with sqlite3.connect(path) as db:
    if new:
        db.execute('CREATE TABLE records(value TEXT)')
        db.execute("INSERT INTO records VALUES ('original')")
        db.execute('PRAGMA user_version=1')
"""
    if broken:
        code += """    db.execute('ALTER TABLE records ADD COLUMN changed INTEGER')
    db.execute("UPDATE records SET value='migrated'")
    db.execute('PRAGMA user_version=2')
"""
    return json.dumps(dict(services=dict(app=dict(
        image="python:3.11-alpine" if broken else "python:3.12-alpine",
        command=["python", "-c", code + "time.sleep(600)"],
        volumes=[f"{APP}:/data"], stop_grace_period="1s",
        healthcheck=dict(test=["CMD-SHELL", "exit 1" if broken else "test -s /data/records.db"],
                         interval="1s", timeout="1s", retries=5)))))


def inspect():
    cid = run("docker", "ps", "-q", "--filter", "label=com.docker.compose.project=demo").strip()
    return json.loads(run("docker", "inspect", cid))[0]


def upgrade():
    APP.mkdir(parents=True)
    compose = STATE / "stacks/demo/docker-compose.yml"
    compose.parent.mkdir()
    compose.write_text(revision(False))
    assert action("demo", "up").get("code") == 0
    wait(lambda: inspect()["State"]["Health"]["Status"] == "healthy")
    digest = inspect()["Image"]
    assert records(APP) == (1, "original")
    compose.write_text(revision(True))
    assert "restored" in action("demo", "update").get("message", "").lower()
    assert compose.read_text() == revision(False)
    assert inspect()["Image"] == digest
    assert inspect()["State"]["Health"]["Status"] == "healthy"
    assert records(APP) == (1, "original")
    failed, = APP.parent.glob(".feather-failed-*")
    assert records(failed) == (2, "migrated")
    assert action("demo", "update").get("code") == 0
    assert records(APP) == (1, "original")


class Catalog(http.server.BaseHTTPRequestHandler):
    title = "Original"
    count = 0

    def do_GET(self):
        Catalog.count += 1
        self.send_response(200)
        self.end_headers()
        if self.title is None:
            self.wfile.write(b"truncated")
            return
        raw = io.BytesIO()
        with zipfile.ZipFile(raw, "w") as archive:
            archive.writestr("Apps/demo/docker-compose.yml",
                             "name: demo\nservices:\n  demo:\n    image: nginx\nx-casaos:\n"
                             f"  title: {{en_us: {self.title}}}\n  category: Media\n")
        self.wfile.write(raw.getvalue())


def catalog():
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 18642), Catalog)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def cached():
    with sqlite3.connect(DB) as db:
        return db.execute("""SELECT title,failures,retry_at FROM store_apps a
            JOIN store_sources s ON a.source_id=s.id WHERE s.name='demo'""").fetchone()


def online():
    for name in ("Archive", "Small"):
        request = urllib.request.Request(BASE + f"files/upload?path=/{name}&name=blocked&total=1",
                                         data=b"x", method="PUT")
        try:
            HTTP.open(request)
        except urllib.error.HTTPError as e:
            assert e.code not in (401, 403)
        else:
            raise AssertionError("wrote to unavailable or full storage")
        assert not Path("/DATA", name, "blocked").exists()
    blocked = STATE / "stacks/blocked/docker-compose.yml"
    blocked.parent.mkdir()
    blocked.write_text(revision(False).replace(str(APP), "/DATA/Archive/test"))
    assert "mount" in action("blocked", "up").get("message", "").lower()
    upgrade()
    server = catalog()
    source = api("store/sources", dict(name="demo", url="http://127.0.0.1:18642/demo.zip"))
    assert source["appCount"] == 1, source
    Catalog.title = None
    failed = api(f"store/sources/{source['id']}/sync", {})
    assert failed["lastError"] and failed["lastSyncedAt"] == source["lastSyncedAt"]
    assert cached()[:2] == ("Original", 1) and cached()[2] > time.time()
    server.shutdown()


def offline():
    # sysfs can still show the host namespace. Query the network stack directly.
    assert [name for _, name in socket.if_nameindex()] == ["lo"]
    assert not run("ip", "route", "show", "default")
    try:
        socket.getaddrinfo("github.com", 443)
    except socket.gaierror:
        pass
    else:
        raise AssertionError("DNS is still available")
    assert cached()[0] == "Original"
    body = io.BytesIO()
    with wave.open(body, "wb") as wav:
        wav.setparams((1, 1, 8000, 0, "NONE", "not compressed"))
        wav.writeframes(bytes(range(256)) * 32)
    raw = body.getvalue()
    request = urllib.request.Request(BASE + f"files/upload?path=/House&name=test.wav&total={len(raw)}",
                                     data=raw, method="PUT")
    assert json.load(HTTP.open(request))["done"]
    link = api("files/links", dict(path="/House/test.wav"))
    assert urllib.request.urlopen("http://127.0.0.1:18187" + link["url"]).read() == raw
    request = urllib.request.Request(BASE + "files/download?path=/House/test.wav&inline=true",
                                     headers={"Range": "bytes=44-511"})
    with HTTP.open(request) as result:
        assert result.status == 206 and result.read() == raw[44:512]
    dest = api("backups/destinations", dict(name="offline", kind="local", target="/DATA/repo", passphrase=KEY))
    job = api("backups/jobs", dict(name="daily", destinationId=dest["id"],
                                   sourcePaths=[str(DATA)], schedule="hourly"))
    def successes():
        return [r for r in api("backups/overview")["recentRuns"]
                if r["jobId"] == job["id"] and r["status"] == "success"]
    wait(successes)
    run("restic", "-r", "/DATA/repo", "--password-file", AGENT / "backup-keys" / (dest["keyId"] + ".key"),
        "restore", "latest", "--verify", "--target", "/tmp/restore")
    assert Path("/tmp/restore/DATA/House/test.wav").read_bytes() == raw
    # First automatic attempt has no route. Make the next retry due.
    wait(lambda: cached()[1] >= 2)
    Catalog.title = "Recovered"
    server = catalog()
    with sqlite3.connect(DB) as db:
        db.execute("UPDATE store_sources SET retry_at=0 WHERE name='demo'")
    wait(lambda: cached() == ("Recovered", 0, None))
    time.sleep(32)
    assert len(successes()) == Catalog.count == 1
    server.shutdown()


def main(mode):
    assert os.geteuid() == 0 and os.environ.get("GITHUB_ACTIONS") == "true"
    env = dict(DOCKER_HOST="unix:///run/feather/docker-proxy.sock")
    if mode == "online":
        assert not STATE.exists() and not AGENT.exists() and not Path("/DATA").exists()
        DATA.mkdir(parents=True)
        STATE.mkdir()
        AGENT.mkdir(mode=0o700)
        RUNTIME.mkdir()
        disks()
        CONFIG.write_text('http_bind="127.0.0.1:18187"\nhttps_enabled=false\ncookie_secure=false\n'
                          'data_dir="/var/lib/featheros"\n[agent]\nmode="socket"\nsocket="/run/feather/test.sock"\n')
    else:
        assert mode == "offline"
        run("ip", "link", "set", "lo", "up")
        env.update(LD_PRELOAD="/usr/lib/x86_64-linux-gnu/faketime/libfaketime.so.1",
                   FAKETIME="+24h", FAKETIME_DONT_FAKE_MONOTONIC="1")
        assert int(run("date", "+%s", env={**os.environ, **env})) > time.time() + 86398
    with process(BIN / "feather-agent", "--group", "root", "--socket", RUNTIME / "test.sock", "--config", CONFIG):
        wait((RUNTIME / "docker-proxy.sock").exists)
        with process(BIN / "feather-daemon", "--config", CONFIG, **env):
            wait(ready, 60)
            api("auth/setup" if mode == "online" else "auth/login", USER)
            (online if mode == "online" else offline)()


if __name__ == "__main__":
    main(sys.argv[1])
