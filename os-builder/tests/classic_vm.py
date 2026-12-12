"""Install release media on disposable qcow2 disks. No RAUC assumptions."""
import argparse
import base64
import functools
import gzip
import hashlib
import http.server
from pathlib import Path
import secrets
import subprocess
import tempfile
import threading

from release_vm import Guest, boot, check_backup, check_tools, login, until


def run(*args, **kwargs):
    return subprocess.run(args, check=True, **kwargs)


def install_iso(work, iso):
    # Use the ISO's own Debian Installer and payload. Supply only unattended
    # answers in a second initramfs archive, never modify the ISO.
    listing = run("xorriso", "-indev", iso, "-find", "/", "-type", "f", "-exec", "echo",
                  stdout=subprocess.PIPE, text=True).stdout
    names = [line.strip("'") for line in listing.splitlines()]
    init = next(p for p in names if p.startswith("/install") and p.endswith("/initrd.gz") and "gtk" not in p)
    directory = init.rsplit("/", 1)[0]
    kernel = next(p for p in names if p in (directory + "/vmlinuz", directory + "/linux"))
    run("xorriso", "-osirrox", "on", "-indev", iso, "-extract", kernel, work / "kernel",
        "-extract", init, work / "initrd")
    answers = (Path(__file__).parents[1] / "live/preseed.cfg").read_text()
    (work / "preseed.cfg").write_text(answers + """
d-i netcfg/get_domain string local
d-i passwd/user-fullname string Test Owner
d-i passwd/username string vmowner
d-i passwd/user-password-crypted password !
d-i time/zone string Etc/UTC
d-i clock-setup/ntp boolean false
d-i partman-auto/disk string /dev/vda
d-i partman-partitioning/confirm_write_new_label boolean true
d-i partman/choose_partition select finish
d-i partman/confirm boolean true
d-i partman/confirm_nooverwrite boolean true
d-i apt-setup/use_mirror boolean false
d-i apt-setup/services-select multiselect
d-i grub-installer/bootdev string /dev/vda
d-i debian-installer/exit/poweroff boolean true
""")
    extra = run("cpio", "-o", "-H", "newc", cwd=work, input=b"preseed.cfg\n", stdout=subprocess.PIPE)
    (work / "initrd").chmod(0o600)
    with (work / "initrd").open("ab") as stream:
        stream.write(gzip.compress(extra.stdout))
    run("qemu-img", "create", "-f", "qcow2", work / "system.qcow2", "32G")
    installer = Guest(work, None, bios=True, extra=[
        "-cdrom", str(iso), "-kernel", str(work / "kernel"), "-initrd", str(work / "initrd"),
        "-append", "auto=true priority=critical locale=en_US.UTF-8 keyboard-configuration/xkb-keymap=us "
                   "interface=auto console=ttyS0,115200n8 DEBIAN_FRONTEND=text"])
    try:
        # Report stalls promptly instead of waiting for the full job timeout.
        last = -1
        for _ in range(20):
            try:
                installer.process.wait(timeout=60)
                break
            except subprocess.TimeoutExpired:
                serial = work / "serial.log"
                size = serial.stat().st_size
                print(f"Installer serial log: {size} bytes", flush=True)
                if size == last:
                    print(serial.read_bytes()[-500:].decode(errors="replace"), flush=True)
                last = size
        if installer.process.poll() is None:
            raise TimeoutError("Unattended installer timed out")
        if installer.process.returncode:
            raise RuntimeError("Installer exited abnormally")
    finally:
        installer.close()
    (work / "serial.log").rename(work / "installer.log")


def install_debian(work, cloud, folder, tag):
    # Start with a clean, unmodified Debian 13 generic image.
    run("qemu-img", "create", "-f", "qcow2", "-F", "qcow2", "-b", cloud, work / "system.qcow2", "32G")
    (work / "meta-data").write_text("instance-id: feather-debian\nlocal-hostname: feather-debian\n")
    (work / "user-data").write_text("""#cloud-config
packages: [qemu-guest-agent, curl]
runcmd:
  - systemctl start qemu-guest-agent
""")
    seed = work / "seed.iso"
    run("genisoimage", "-output", seed, "-volid", "cidata", "-joliet", "-rock", "user-data", "meta-data", cwd=work)
    handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=folder)
    encoded = base64.b64encode((Path(__file__).parents[1] / "get-feather.sh").read_bytes()).decode()
    public = base64.b64encode(Path("release.pem").read_bytes()).decode()
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            with boot(work, bios=True, extra=["-cdrom", str(seed)]) as guest:
                guest.run("/usr/bin/cloud-init", "status", "--wait", timeout=480)
                guest.run("/bin/sh", "-ec", f"echo {encoded} | base64 -d >/run/get-feather.sh")
                guest.run("/bin/sh", "-ec", "mkdir -p /etc/feather-release-keys; "
                          f"echo {public} | base64 -d >/etc/feather-release-keys/release.pem")
                guest.run("/usr/bin/env", f"FEATHER_RELEASE_BASE=http://10.0.2.2:{server.server_port}",
                          "/bin/bash", "/run/get-feather.sh", tag, timeout=2400)
                shutdown(guest)
        finally:
            server.shutdown()


def shutdown(guest):
    guest.start("/usr/bin/systemctl", "poweroff")
    guest.process.wait(timeout=180)


def verify(work, folder, tag, cloud):
    version = tag.removeprefix("v")
    if cloud:
        install_debian(work, cloud, folder, tag)
    else:
        install_iso(work, folder / f"feather-os-{version}-amd64.iso")
    password = secrets.token_urlsafe(24) + "aA2!"
    with boot(work, bios=True) as guest:
        health = until(lambda: guest.api(8080, "v1/health"))
        assert health["version"] == version, health
        check_tools(guest)
        guest.api(8080, "v1/auth/setup", {"username": "owner", "password": password})
        guest.run("/bin/sh", "-ec", "printf feather-release-test > /DATA/persistence-test; sync")
        shutdown(guest)
    digest = hashlib.sha256(b"feather-release-test").hexdigest()
    with boot(work, bios=True) as guest:
        login(guest, password, None)
        assert guest.run("/usr/bin/sha256sum", "/DATA/persistence-test").startswith(digest)
        check_backup(guest, password, digest, None)
        shutdown(guest)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("folder", type=Path)
    parser.add_argument("tag")
    parser.add_argument("--cloud", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        try:
            verify(work, args.folder.resolve(), args.tag, args.cloud.resolve() if args.cloud else None)
        except Exception:
            for log in work.glob("*.log"):
                print(log.read_bytes()[-5000:].decode(errors="replace"), flush=True)
            raise
    print("Verified installation, restart, scheduled backup and restore")
