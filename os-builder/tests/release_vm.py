"""Release checks on a newly created QEMU disk. No host block device is accepted."""
import argparse
import base64
import contextlib
import functools
import hashlib
import http.server
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import subprocess
import tempfile
import threading
import time


def until(check, timeout=180):
    deadline = time.monotonic() + timeout
    last_error = None
    while time.monotonic() < deadline:
        try:
            result = check()
            if result:
                return result
        except (OSError, RuntimeError, ValueError) as exc:
            last_error = exc
        time.sleep(0.5)
    raise TimeoutError(f"Guest condition timed out ({last_error})")


class Guest:
    def __init__(self, work, media, *, bios=False, extra=()):
        self.agent = work / "guest.sock"
        self.agent.unlink(missing_ok=True)
        args = ["qemu-system-x86_64", "-machine", "q35", "-m", "4096", "-smp", "2",
                "-display", "none", "-no-reboot", "-serial", f"file:{work}/serial.log",
                "-drive", f"if=pflash,unit=0,readonly=on,format=raw,file={work}/code.fd",
                "-drive", f"if=pflash,unit=1,format=raw,file={work}/vars.fd",
                "-drive", f"file={work}/system.qcow2,if=none,id=target,format=qcow2,bps_wr=16777216",
                "-device", "virtio-blk-pci,drive=target,serial=FEATHERSYS01,bootindex=2",
                "-device", "virtio-serial-pci", "-chardev", f"socket,path={self.agent},server=on,wait=off,id=ga",
                "-device", "virtserialport,chardev=ga,name=org.qemu.guest_agent.0",
                "-nic", "user,model=virtio-net-pci"]
        if bios:
            # The classic Debian installer also supports a legacy BIOS target.
            first = args.index("-drive")
            del args[first:first + 4]
        args.extend(extra)
        if media:
            # A private overlay allows normal installer writes without touching release media.
            args.extend(["-drive", f"file={media},if=none,format=qcow2,id=installer",
                "-device", "qemu-xhci", "-device", "usb-storage,drive=installer,serial=FEATHERUSB01,bootindex=1"])
        if os.access("/dev/kvm", os.R_OK | os.W_OK):
            args.extend(["-enable-kvm", "-cpu", "host"])
        self.process = subprocess.Popen(args)
        self.work = work

    def close(self):
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait(timeout=15)

    def rpc(self, command, **args):
        if self.process.poll() is not None:
            raise RuntimeError(f"QEMU exited {self.process.returncode}")
        with socket.socket(socket.AF_UNIX) as conn:
            conn.settimeout(5)
            conn.connect(str(self.agent))
            conn.sendall(json.dumps({"execute": command, "arguments": args}).encode() + b"\n")
            reply = json.loads(conn.makefile("rb").readline())
            if "error" in reply:
                raise RuntimeError(reply["error"]["desc"])
            return reply["return"]

    def start(self, path, *args):
        return self.rpc("guest-exec", path=path, arg=args, **{"capture-output": True})["pid"]

    def run(self, path, *args, timeout=90):
        pid = self.start(path, *args)
        def completed():
            status = self.rpc("guest-exec-status", pid=pid)
            return status if status["exited"] else None
        status = until(completed, timeout)
        if status.get("exitcode") != 0:
            raise RuntimeError(f"{path} failed: " + base64.b64decode(status.get("err-data", "")).decode(errors="replace"))
        return base64.b64decode(status.get("out-data", "")).decode().strip()

    def api(self, port, path, body=None, method=None):
        args = ["-fsS", "--max-time", "100", "-c", "/run/feather-test.cookies", "-b", "/run/feather-test.cookies"]
        if body is not None:
            args.extend(["-X", method or "POST", "-H", "Content-Type: application/json", "-d", json.dumps(body)])
        return json.loads(self.run("/usr/bin/curl", *args, f"http://127.0.0.1:{port}/api/{path}", timeout=120))


@contextlib.contextmanager
def boot(work, media=None, **options):
    guest = Guest(work, media, **options)
    try:
        until(lambda: guest.rpc("guest-ping") == {}, timeout=480)
        yield guest
    finally:
        guest.close()


def install(guest, password):
    def installer(path, body=None):
        return guest.api(8088, "installer/" + path, body)
    until(lambda: installer("status")["imageVerified"], timeout=600)
    disk = next(c["disk"] for c in installer("disks")["disks"] if c["disk"]["serial"] == "FEATHERSYS01")
    plan = installer("plan")
    plan["systemDisk"].update(byId=disk["byId"] or disk["path"], serial=disk["serial"], expectedSizeBytes=disk["size"])
    plan["account"].update(username="owner", displayName="Release Test", password=password)
    payload = {"plan": plan, "confirmSerialLast4": "YS01"}
    # Linux accounts writes to this newly created, unmounted virtio target.
    writes_before = guest.run("/usr/bin/cat","/sys/class/block/vda/stat").split()[6]
    signature = "/usr/share/feather-image/SHA256SUMS.sig"
    guest.run("/usr/bin/touch", "/run/invalid-signature")
    guest.run("/usr/bin/mount", "--bind", "/run/invalid-signature", signature)
    installer("execute", payload)
    until(lambda: installer("progress")["status"] == "failed")
    assert installer("progress")["currentStage"] == 0
    assert guest.run("/usr/bin/cat","/sys/class/block/vda/stat").split()[6] == writes_before
    assert guest.run("/bin/sh", "-ec", "od -An -tu4 -N512 /dev/vda | tr -d '0 *\\n'") == ""
    guest.run("/usr/bin/umount", signature)
    installer("execute", payload)
    def finished():
        result = installer("progress")
        return result if result["status"] in ("succeeded", "failed") else None
    result = until(finished, 1200)
    assert result["status"] == "succeeded", result.get("error")


def login(guest, password, slot):
    until(lambda: guest.api(8080, "v1/health"))
    guest.api(8080, "v1/auth/login", {"username": "owner", "password": password})
    assert guest.api(8080, "v1/auth/me")["username"] == "owner"
    if slot is None:
        return
    assert f"rauc.slot={slot}" in guest.run("/usr/bin/cat", "/proc/cmdline").split()
    try:
        until(lambda: guest.run("/usr/bin/systemctl", "show", "-p", "Result", "--value",
                                "feather-rescue-healthcheck") == "success" and
              f"{slot}_TRY=0" in guest.run("/usr/bin/grub-editenv", "/efi/EFI/feather/grubenv", "list"))
    except TimeoutError:
        print("Slot health diagnostics:", flush=True)
        print(guest.run("/bin/sh", "-c",
                        "systemctl status --no-pager feather-rescue-healthcheck 2>&1; "
                        "journalctl -b --no-pager -n 60 -u feather-rescue-healthcheck -u feather-agent 2>&1; "
                        "rauc status 2>&1; grub-editenv /efi/EFI/feather/grubenv list 2>&1; "
                        "findmnt /efi 2>&1; true", timeout=60), flush=True)
        raise


def check_backup(guest, password, digest, slot="A"):
    def api(path, body=None):
        return guest.api(8080, "v1/backups/" + path, body)
    destination = api("destinations", {"name":"VM restore test","kind":"local",
        "target":"/DATA/Backups/vm-test","passphrase":password})
    job = api("jobs", {"name":"VM scheduled backup","destinationId":destination["id"],
        "sourcePaths":["/DATA/persistence-test"],"schedule":"hourly"})
    def successes():
        return [r for r in api("overview")["recentRuns"] if r["jobId"] == job["id"] and r["status"] == "success"]
    until(successes, timeout=240)
    guest.run("/usr/bin/systemctl", "restart", "featheros")
    login(guest, password, slot)
    # Wait through the scheduler's first post-restart cycle and check its durable claim.
    time.sleep(25)
    assert len(successes()) == 1
    key = "/var/lib/feather-agent/backup-keys/" + destination["keyId"] + ".key"
    guest.run("/usr/bin/restic","-r","/DATA/Backups/vm-test","--password-file",key,
              "restore","latest","--verify","--target","/run/vm-restore",timeout=180)
    assert guest.run("/usr/bin/sha256sum","/run/vm-restore/DATA/persistence-test").startswith(digest)


def check_tools(guest):
    until(lambda: guest.run("/usr/bin/systemctl", "is-active", "docker") == "active")
    guest.run("/bin/sh", "-ec", """
        restic version
        rsync --version
        python3 --version
        nft list tables
        docker compose version
        docker info >/dev/null
        smartctl --version
        modprobe zfs
        zpool --version
        systemctl is-active feather-agent featheros
    """)


def pending_write(guest, name):
    # Accept a file through the daemon, then leave a durable job claim in flight.
    response = guest.run("/usr/bin/curl", "-fsS", "-b", "/run/feather-test.cookies",
                         "-X", "PUT", "--data-binary", "complete",
                         f"http://127.0.0.1:8080/api/v1/files/upload?path=/Documents&name={name}&total=8")
    assert json.loads(response)["done"]
    guest.run("/usr/bin/python3", "-c", """
import sqlite3, sys
with sqlite3.connect('file:/var/lib/featheros/feather.db?mode=rw', uri=True) as db:
    db.execute("INSERT INTO jobs(id,kind,title,state,created_at) VALUES(?,'test','fixture','running',unixepoch())", (sys.argv[1],))
""", name)


def check_write(guest, name):
    assert guest.run("/usr/bin/cat", "/DATA/Documents/" + name) == "complete"
    assert guest.run("/usr/bin/python3", "-c", """
import sqlite3, sys
with sqlite3.connect('file:/var/lib/featheros/feather.db?mode=ro', uri=True) as db:
    print(db.execute("SELECT state FROM jobs WHERE id=?", (sys.argv[1],)).fetchone()[0])
""", name) == "interrupted"


def verify(image, bundle, work):
    for src, dest in [("OVMF_CODE_4M.fd", "code.fd"), ("OVMF_VARS_4M.fd", "vars.fd")]:
        shutil.copyfile(Path("/usr/share/OVMF") / src, work / dest)
    subprocess.run(["qemu-img", "create", "-f", "qcow2", str(work/"system.qcow2"), "32G"], check=True)
    media = work / "media.qcow2"
    subprocess.run(["qemu-img", "create", "-f", "qcow2", "-F", "raw", "-b", str(image), str(media)], check=True)
    password = secrets.token_urlsafe(24) + "aA2!"
    with boot(work, media) as guest:
        install(guest, password)
        guest.run("/usr/bin/sync")
    with boot(work) as guest:
        login(guest, password, "A")
        check_tools(guest)
        assert "docker" not in guest.run("/usr/bin/id", "-nG", "feather").split()
        guest.run("/bin/sh", "-ec", "printf feather-release-test > /DATA/persistence-test; sync")
        pending_write(guest, "ups-shutdown")
        # Graceful shutdown ensures this is a separate reboot/login test.
        guest.start("/usr/bin/systemctl", "poweroff")
        guest.process.wait(timeout=120)
    digest = hashlib.sha256(b"feather-release-test").hexdigest()
    with boot(work) as guest:
        login(guest, password, "A")
        assert guest.run("/usr/bin/sha256sum", "/DATA/persistence-test").startswith(digest)
        check_write(guest, "ups-shutdown")
        check_backup(guest,password,digest)
        serve_dir = work / "bundle"
        serve_dir.mkdir()
        (serve_dir / "update.raucb").symlink_to(bundle)
        handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=serve_dir)
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                guest.run("/usr/bin/curl", "-fsS", f"http://10.0.2.2:{server.server_port}/update.raucb",
                          "-o", "/DATA/update.raucb", timeout=600)
            finally:
                server.shutdown()
                thread.join()
        try:
            guest.run("/usr/bin/rauc", "install", "/DATA/update.raucb", timeout=900)
        except RuntimeError:
            print("Update install diagnostics:", flush=True)
            print(guest.run("/bin/sh", "-c",
                            "journalctl -b --no-pager -n 80 -u rauc 2>&1; rauc status 2>&1; "
                            "ls -la /efi/boot /efi/boot/* 2>&1; df -h /efi /DATA 2>&1; true", timeout=60), flush=True)
            raise
        guest.start("/usr/bin/systemctl", "poweroff")
        guest.process.wait(timeout=120)
    with boot(work) as guest:
        login(guest, password, "B")
        assert guest.run("/usr/bin/sha256sum", "/DATA/persistence-test").startswith(digest)
        pending_write(guest, "power-cut")
        def written():
            return int(guest.run("/usr/bin/cat", "/sys/class/block/vda2/stat").split()[6])
        before = written()
        pid = guest.start("/usr/bin/rauc", "install", "/DATA/update.raucb")
        until(lambda: written() > before + 4096, timeout=300)
        assert not guest.rpc("guest-exec-status", pid=pid)["exited"], "Missed the inactive-slot write"
        guest.close()  # Cut guest power during a confirmed write.
    with boot(work) as guest:
        login(guest, password, "B")
        assert guest.run("/usr/bin/sha256sum", "/DATA/persistence-test").startswith(digest)
        check_write(guest, "power-cut")
        # An unacknowledged trial slot must be skipped on the next boot.
        guest.run("/usr/bin/grub-editenv", "/efi/EFI/feather/grubenv", "set", "ORDER=A B", "A_OK=1", "A_TRY=1")
        guest.run("/usr/bin/sync")
    with boot(work) as guest:
        login(guest, password, "B")
        assert guest.run("/usr/bin/sha256sum", "/DATA/persistence-test").startswith(digest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", required=True, type=Path)
    parser.add_argument("--bundle", required=True, type=Path)
    args = parser.parse_args()
    if not all(path.is_file() for path in (args.image, args.bundle)):
        parser.error("Pass regular installer and signed update files")
    with tempfile.TemporaryDirectory(prefix="feather-release-") as tmp:
        try:
            verify(args.image.resolve(), args.bundle.resolve(), Path(tmp))
        except Exception:
            log = Path(tmp) / "serial.log"
            if log.exists():
                print("Guest serial log ended with the following boot diagnostics:", flush=True)
                for line in log.read_text(errors="replace").splitlines()[-30:]:
                    if "Code:" not in line:
                        print(line)
            raise
    print("Passed installation, repeated first login, signed update, power cut, fallback and data persistence")
