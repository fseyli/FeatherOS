"""Windows loopback tests, including a process restart with a partial 2 GiB file."""
import contextlib
import hashlib
import http.client
import http.cookiejar
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request


ROOT = Path(__file__).resolve().parents[2]
MIB = 1024 ** 2


class LoopbackConnection(http.client.HTTPConnection):
    # urllib defaults to Connection: close. On Windows a simultaneous close
    # can reset a completed POST before the caller receives its response.
    # Let the test client close after reading, without replaying the request.
    def putheader(self, name, *values):
        if name.lower() == "connection":
            values = ("keep-alive",)
        super().putheader(name, *values)


class LoopbackHandler(urllib.request.HTTPHandler):
    def http_open(self, request):
        return self.do_open(LoopbackConnection, request)


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


@contextlib.contextmanager
def server(conf, port):
    exe = ROOT / "backend/target/debug/feather-daemon.exe"
    proc = subprocess.Popen([exe, "--config", conf])
    try:
        for _ in range(100):
            if proc.poll() is not None:
                raise RuntimeError("server stopped")
            try:
                socket.create_connection(("127.0.0.1", port), 1).close()
                break
            except OSError:
                time.sleep(.2)
        yield
    finally:
        proc.terminate()
        proc.wait(timeout=10)


def test(tmp):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    base = f"http://127.0.0.1:{port}"
    urllib.request.install_opener(urllib.request.build_opener(LoopbackHandler(), urllib.request.ProxyHandler({})))
    client = urllib.request.build_opener(LoopbackHandler(), urllib.request.ProxyHandler({}), urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))

    def api(path, body=None):
        request = urllib.request.Request(base + "/api/v1/" + path,
            json.dumps(body).encode() if body is not None else None, {"Content-Type": "application/json"})
        with client.open(request) as response:
            return json.loads(response.read() or "null")

    data, files, source = tmp / "state", tmp / "files", tmp / "local"
    for d in [data, files, source]:
        d.mkdir()
    conf = tmp / "test.toml"
    conf.write_text(f'http_bind="127.0.0.1:{port}"\nhttps_enabled=false\ncookie_secure=false\n'
                    f'data_dir="{data.as_posix()}"\nfiles_root="{files.as_posix()}"\n'
                    f'apps_data_dir="{files.as_posix()}/apps"\nmedia_dir="{files.as_posix()}/media"\n')
    (files / "fixture.txt").write_bytes(b"placeholder")
    for name, size in [("below", 128*MIB-1), ("above", 128*MIB+1), ("movie", 2048*MIB+1)]:
        with (source / name).open("wb") as f:
            f.write(b"start")
            f.seek(size - 3)
            f.write(b"end")
    digest = sha(source / "movie")
    query = dict(deviceId="pc-test", targetFolder="archive", relPath="movie",
                 total=(source / "movie").stat().st_size, sha256=digest, transferId=digest)
    chunk = base + "/api/v1/sync/chunk?" + urllib.parse.urlencode(query)
    with server(conf, port):
        api("auth/setup", dict(username="owner", password=secrets.token_hex(16)))
        token = api("auth/tokens", dict(name="test", scopes=["files", "read"]))["token"]
        headers = {"Authorization": "Bearer " + token}
        with (source / "movie").open("rb") as stream:
            request = urllib.request.Request(chunk, stream.read(8*MIB), headers, method="PUT")
            assert json.load(urllib.request.urlopen(request))["received"] == 8*MIB
        camera = files / "Backups/phone/Camera"
        camera.mkdir(parents=True)
        (camera / "deleted").write_bytes(b"x")
        api("files/delete", {"paths": ["/Backups/phone/Camera/deleted"]})
        check = api("sync/check", dict(deviceId="phone", targetFolder="Camera",
                    files=[dict(relPath=name, size=1) for name in ["deleted", "lost"]]))
        assert check["repairable"] == ["lost"], check
        def send(name, expect, digest=None):
            params = dict(deviceId="phone",targetFolder="Camera",relPath=name,total=1,repairOnly="true",
                          sha256=digest or hashlib.sha256(b"x").hexdigest())
            req = urllib.request.Request(base+"/api/v1/sync/chunk?"+urllib.parse.urlencode(params),
                                         b"x",headers,method="PUT")
            try:
                with urllib.request.urlopen(req) as response:
                    assert response.status == expect
            except urllib.error.HTTPError as error:
                assert error.code == expect, error.code
        send("deleted",409)
        assert not (camera/"deleted").exists()
        send("lost",400,"0"*64)
        assert not (camera/"lost").exists()
        send("lost",200)
        (camera/"lost").write_bytes(b"edited")
        send("lost",409)
        assert (camera/"lost").read_bytes() == b"edited"
    with server(conf, port):
        assert json.load(urllib.request.urlopen(urllib.request.Request(chunk, headers=headers)))["received"] == 8*MIB
        # An exclusive Windows handle makes this source genuinely unreadable.
        import ctypes
        open_file = ctypes.windll.kernel32.CreateFileW
        open_file.restype = ctypes.c_void_p
        handle = open_file(str(source / "unreadable"), 0x40000000, 0, None, 2, 0x80, None)
        assert handle != ctypes.c_void_p(-1).value
        try:
            subprocess.run(["cargo", "test", "--locked", "--offline", "--lib", "--",
                            "--include-ignored", "--test-threads=1"],
                cwd=os.environ.get("FEATHER_CLIENT_TEST_DIR", ROOT / "windows-client/src-tauri"), check=True,
                env=dict(os.environ, FEATHER_TEST_BASE=base, FEATHER_TEST_TOKEN=token,
                         FEATHER_TEST_FILE="/fixture.txt", FEATHER_TEST_LARGE=str(source),
                         TEMP=str(tmp), TMP=str(tmp)))
        finally:
            ctypes.windll.kernel32.CloseHandle(ctypes.c_void_p(handle))
        target = files / "Backups/pc-test/archive"
        assert not (target / "changing").exists()
        for name in ("below", "above", "movie"):
            assert sha(source / name) == sha(target / name), name
        print("Restart, deletion, unreadable source, 128 MiB boundaries and 2 GiB hashes passed")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        test(Path(folder))
