"""Two-host synthetic recovery test. Only run as root on disposable Linux CI runners."""
import hashlib
import http.cookiejar
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.request


ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "fixture"
# Public test vectors, exclusively for this synthetic dataset.
KEY = "test-repository-only"
SECRET = "test-bundle-only"
POSTGRES = "postgres:16"
STATE = Path("/var/lib/featheros")
DATA = Path("/DATA/House")
DB = STATE / "feather.db"
HTTP = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))


def api(path, body=None):
    request = urllib.request.Request("http://127.0.0.1:18187/api/v1/" + path,
        json.dumps(body).encode() if body is not None else None, {"Content-Type": "application/json"})
    with HTTP.open(request, timeout=90) as response:
        return json.load(response)


def run(*command, **kwargs):
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, **kwargs).stdout


def wait(test, seconds=180):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if result := test():
            return result
        time.sleep(1)
    raise TimeoutError(test)


def postgres(source):
    flags = ["--label", "dev.featheros.backup=postgres",
             "-v", f"{DATA}/pg:/var/lib/postgresql/data"] if source else []
    run("docker", "run", "--name", "records", "--network", "none", "-d",
        "-e", "POSTGRES_HOST_AUTH_METHOD=trust", *flags, POSTGRES)
    wait(lambda: subprocess.call(["docker","exec","records","pg_isready","-U","postgres"],
                                 stdout=subprocess.DEVNULL) == 0)
    time.sleep(3)


def sql(statement):
    return run("docker", "exec", "-u", "postgres", "records", "psql", "-At",
               "-v", "ON_ERROR_STOP=1", "-c", statement).strip()


def create():
    OUT.mkdir()
    DATA.mkdir(parents=True)
    STATE.mkdir(parents=True)
    agent = Path("/var/lib/feather-agent")
    assert not agent.exists()
    (DATA / "album").write_bytes(b"family album")
    os.chown(DATA / "album", 1234, 1235)
    (DATA / "album").chmod(0o640)
    (DATA / "empty").touch()
    manifest = {}
    for name, length in (("below", (128<<20)-1), ("above", (128<<20)+1), ("video", (2<<30)+1)):
        with (DATA / name).open("w+b") as f:
            f.write(b"first frame")
            f.seek(length-10)
            f.write(b"last frame")
            f.seek(0)
            manifest[name] = hashlib.file_digest(f, "sha256").hexdigest()
    (OUT / "manifest").write_text(json.dumps(manifest))
    (STATE / "stacks/app").mkdir(parents=True)
    (STATE / "stacks/app/docker-compose.yml").write_text("services: {}\n")
    postgres(True)
    sql("CREATE TABLE photos(id int); INSERT INTO photos VALUES (42)")
    local = DATA / "photos.sqlite"
    with sqlite3.connect(local) as db:
        db.execute("PRAGMA journal_mode=WAL")
        db.execute("CREATE TABLE photos(id int, written_at INTEGER DEFAULT (unixepoch()))")
        db.execute("INSERT INTO photos(id) VALUES (42)")
    config = Path("/tmp/feather-test.toml")
    config.write_text('http_bind="127.0.0.1:18187"\nhttps_enabled=false\ncookie_secure=false\n'
                      'data_dir="/var/lib/featheros"\n[agent]\nmode="socket"\nsocket="/run/feather/test.sock"\n')
    binaries = ROOT / "backend/target/debug"
    subprocess.Popen([binaries / "feather-agent","--group","root","--socket","/run/feather/test.sock",
                      "--config",config])
    wait(lambda: Path("/run/feather/test.sock").exists())
    subprocess.Popen([binaries / "feather-daemon", "--config", config])
    wait(DB.exists)
    time.sleep(4)
    api("auth/setup",dict(username="owner",password="fixture-only-password"))
    with sqlite3.connect(DB) as db:
        db.executescript("""
            INSERT OR REPLACE INTO maintenance_windows(id,enabled,updated_at) VALUES(1,0,1);
            INSERT INTO shares(name,path,smb_users,read_only,created_at)
              VALUES ('House','/DATA/House','[{"user":"owner","write":false}]',1,1);
            INSERT INTO settings(key,value) VALUES('fixture-setting','offline');
            INSERT INTO proxy_routes(domain,upstream,tls,created_at) VALUES('house.test','localhost:3000','internal',1);
        """)
    dest = api("backups/destinations", dict(name="offline",kind="local",
               target="/DATA/repo",passphrase=KEY))
    def write():
        with sqlite3.connect(local) as db:
            while True:
                db.execute("INSERT INTO photos(id) VALUES (43)")
                db.commit()
                sql("INSERT INTO photos VALUES (43)")
                time.sleep(.2)
    writer = threading.Thread(target=write, daemon=True)
    writer.start()
    api("backups/jobs", dict(name="family",destinationId=dest["id"],
        sourcePaths=[str(DATA),str(STATE)],schedule="hourly",appAware=True))

    def result(kind):
        with sqlite3.connect(DB) as db:
            row = db.execute("SELECT status,summary,evidence FROM backup_runs WHERE kind=? ORDER BY id DESC LIMIT 1",
                             (kind,)).fetchone()
        if row and row[0] != "running":
            assert row[0] == "success", row[1]
            return json.loads(row[2])

    backup = wait(lambda: result("backup"))
    assert writer.is_alive()
    assert {a["engine"] for a in backup["apps"]} == {"postgres","sqlite"}
    drill = wait(lambda: result("drill"))
    assert drill["snapshot"] == backup["snapshot"] and len(drill["paths"]) == 1
    print("Monthly sample verified", drill)
    second = api("backups/jobs",dict(name="plain", destinationId=dest["id"],
        sourcePaths=[str(DATA)],schedule="hourly",appAware=False))

    def second_result():
        with sqlite3.connect(DB) as db:
            row = db.execute("SELECT status,summary,evidence FROM backup_runs WHERE job_id=? ORDER BY id DESC LIMIT 1",
                             (second["id"],)).fetchone()
        if row and row[0] != "running":
            assert row[0] == "success", row[1]
            return json.loads(row[2])

    plain = wait(second_result)
    assert plain["repository"] == backup["repository"] and plain["apps"] == []
    folders = api("insights/protection")["folders"]
    assert next(row for row in folders if row["folder"] == "/House")["copies"] == 1
    print("Two jobs on one disk, no extra copy or application credit")
    bundle = api("backups/recovery-bundle",dict(passphrase=SECRET))
    (OUT / "bundle.json").write_text(json.dumps(bundle))
    (OUT / "snapshot").write_text(backup["snapshot"])
    shutil.copytree("/DATA/repo", OUT / "repo")
    assert not list((agent/"recovery").glob("*/exports"))
    # Missing removable media and real ENOSPC must not fall back to another disk.
    helper = ROOT / "backend/crates/feather-core/src/recovery.py"
    env = dict(os.environ, RESTIC_REPOSITORY="/mnt/missing/repo",
               RESTIC_PASSWORD_FILE=str(agent / "backup-keys" / (dest["keyId"]+".key")))
    assert subprocess.run(["python3",helper],env=env,input=b'{"op":"mount","kind":"usb"}').returncode != 0
    assert not Path("/mnt/missing/repo").exists()
    env["RESTIC_REPOSITORY"] = "/DATA/repo"
    for cursor in (1, None):
        job = dict(op="drill", kind="local", snapshot=backup["snapshot"], cursor=cursor)
        evidence = json.loads(run("python3", helper, env=env, input=json.dumps(job).encode()))
        assert evidence["full"] == (cursor is None)
        if cursor is not None:
            assert len(evidence["paths"]) == 1 and evidence["paths"] != drill["paths"]
        else:
            assert str(DATA) in evidence["paths"]
    assert not list((agent/"recovery").glob("*/tmp*"))
    print("Rotated sample and complete isolated restore verified")
    small = Path("/mnt/tiny")
    small.mkdir()
    run("mount","-t","tmpfs","-o","size=8m","tmpfs",small)
    env["RESTIC_REPOSITORY"] = str(small/"repo")
    run("restic","init",env=env)
    (small/"filler").write_bytes(b"x" * (shutil.disk_usage(small).free - 4096))
    (DATA/"random").write_bytes(os.urandom(2**20))
    request = dict(op="backup",sources=[str(DATA/"random")],app=False,kind="usb",keep=[0,0,0])
    assert subprocess.run(["python3",helper],env=env,input=json.dumps(request).encode(),timeout=150).returncode != 0
    run("umount",small)
    print("Missing disk and full destination rejected")


def recover():
    assert not STATE.exists() and not DATA.exists()
    start = time.monotonic()
    (OUT / "key").write_text(KEY)
    (OUT / "pass").write_text(SECRET)
    folder = Path("/tmp/rebuilt")
    command = ["python3", ROOT / "tools/restore-home.py", "--bundle", OUT/"bundle.json",
        "--bundle-key", OUT/"pass", "--destination","offline","--key",OUT/"key",
        "--repository",OUT/"repo","--snapshot",(OUT/"snapshot").read_text(),"--output",folder]
    (OUT / "pass").write_text("incorrect")
    assert subprocess.run(command, stderr=subprocess.PIPE).returncode != 0 and not folder.exists()
    (OUT / "pass").write_text(SECRET)
    run(*command)
    inventory = json.loads((folder/"inventory.json").read_text())
    assert inventory["shareAccess"][0][2] == 1 and inventory["proxyRoutes"][0][2] == "internal"
    report = json.loads((folder/"verified.json").read_text())
    tree = folder/"tree"
    album = tree/"DATA/House/album"
    assert hashlib.sha256(album.read_bytes()).digest() == hashlib.sha256(b"family album").digest()
    assert (album.stat().st_uid,album.stat().st_gid,album.stat().st_mode & 0o777) == (1234,1235,0o640)
    assert (tree/"DATA/House/empty").stat().st_size == 0
    for name,digest in json.loads((OUT/"manifest").read_text()).items():
        with (tree/"DATA/House"/name).open("rb") as f:
            assert hashlib.file_digest(f, "sha256").hexdigest() == digest
    print("Verified empty, 128 MiB boundary and multi-gigabyte restores")
    assert (tree/"var/lib/featheros/stacks/app/docker-compose.yml").is_file()
    postgres(False)
    exports = next(tree.glob("var/lib/feather-agent/recovery/*/exports"))
    restored = set()
    for app in report["exports"]:
        path = exports/app["file"]
        if app["engine"] == "postgres":
            run("docker","exec","-i","-u","postgres","records","pg_restore",
                "--exit-on-error","-d","postgres",input=path.read_bytes())
            assert sql("SELECT count(*) FROM photos WHERE id=42") == b"1"
            assert int(sql("SELECT count(*) FROM photos WHERE id=43")) > 0
            restored.add("postgres")
        else:
            with sqlite3.connect(path) as db:
                if app["source"] == str(DB):
                    assert db.execute("SELECT read_only,smb_users FROM shares WHERE name='House'").fetchone() == (
                        1,'[{"user":"owner","write":false}]')
                    assert db.execute("SELECT value FROM settings WHERE key='fixture-setting'").fetchone() == ("offline",)
                    restored.add("config")
                elif app["source"].endswith("/photos.sqlite"):
                    assert db.execute("SELECT min(id),max(id) FROM photos").fetchone() == (42,43)
                    latest = db.execute("SELECT MAX(written_at) FROM photos").fetchone()[0]
                    restored.add("sqlite")
    assert restored == {"postgres","sqlite","config"}
    print("Verified replacement host, configuration, permissions, PostgreSQL and SQLite")
    print("Restore and service check seconds",round(time.monotonic()-start,2),
          "newest recovered SQLite write age in seconds",int(time.time())-latest)


if __name__ == "__main__":
    if os.getenv("GITHUB_ACTIONS") != "true" or os.getuid() != 0:
        raise SystemExit("requires a disposable GitHub-hosted runner")
    {"create":create,"recover":recover}[sys.argv[1]]()
