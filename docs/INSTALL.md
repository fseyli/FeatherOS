# Installing Feather OS

## What you need

- A 64-bit PC (x86-64): an old desktop or laptop, a mini PC (Intel NUC,
  Lenovo Tiny, HP Mini…) or a NAS box that can boot from USB.
- **4 GB of RAM** or more (8 GB+ if you'll run many apps or transcode video).
- **A system disk** of 32 GB or more. An SSD is best. Your photos, media and
  backups can live on the same disk or on extra disks you add later.
- A wired network connection for the first setup (Wi-Fi can be set up after).
- For the installer USB: a USB stick of 4 GB or more.

> Installing Feather OS **erases the disk you install it on**. Copy anything
> you want to keep first, or use another disk. Moving from another home-server
> OS? Read [MIGRATING.md](MIGRATING.md) first: it keeps your old disk untouched.

## Option 1: with a monitor and keyboard

1. **Download** `feather-os-<version>-amd64.iso` (and its `.sha256`) from the
   [latest release](https://github.com/fseyli/FeatherOS/releases/latest).
2. **Write it to a USB stick.** With [balenaEtcher](https://etcher.balena.io/):
   *Flash from file* → the ISO → your stick → *Flash*. On Windows, Rufus works
   too (choose *DD image* mode if it asks).
3. **Boot from the stick.** Plug it into the server, switch it on and open the
   boot menu (usually F12, F11, F8 or Esc while the logo shows). Pick the USB
   stick, marked *UEFI* if there are two entries.
4. **Choose "Install Feather OS".** You're asked for:
   - the disk to install on (check the size and model carefully);
   - a username and password for the server itself (you'll rarely need them).
   Everything else (Docker, ZFS, Samba, the Feather services) is preset.
5. **Remove the stick when asked** and let the server restart. The screen then
   shows its address, for example `http://192.168.1.20:8080`.
6. **Open that address** on any phone or computer on the same network and
   create your Feather account. The first account is the administrator.

You can now unplug the monitor and keyboard for good.

## Option 2: without a monitor, on a machine that already runs Debian 13

If the machine already runs **Debian 13 (Trixie)**, including a fresh cloud VM
or a box that came with Debian, connect over SSH. For signed releases from
v0.5 onward, obtain the Ed25519 release public key through a trusted channel
and confirm its fingerprint independently. Copy the verified public PEM to
the server as `release.pem`. See [release verification](RELEASE.md#signing-and-verification).
The bootstrap script requires a signed release and a trusted public key.

```bash
ssh you@your-server
sudo install -d -o root -g root -m 0755 /etc/feather-release-keys
sudo install -o root -g root -m 0644 release.pem /etc/feather-release-keys/release.pem
curl -fsSL https://raw.githubusercontent.com/fseyli/FeatherOS/main/os-builder/get-feather.sh | sudo bash
```

The script:
1. checks this is Debian 13 on x86-64;
2. checks the signed checksum list and verifies the update and installer archives,
3. runs `os-builder/install.sh`, which adds Docker, OpenZFS, Samba, NFS,
   SMART tools, FFmpeg and Tailscale, creates the `/DATA` folders and starts
   the Feather services;
4. prints the address to open.

Run it again at any time: every step checks what's already there.

To pin a version: `… | sudo bash -s -- v0.2.0`.

## After installing

1. **Create your account** at `http://<server>:8080`.
2. **Follow the setup checklist** on the Overview page: firewall, backups,
   two-step sign-in.
3. **Install the apps** on your devices: Windows and Android installers are on
   the [release page](https://github.com/fseyli/FeatherOS/releases/latest). They find
   the server on your Wi-Fi by themselves.
4. **Back up your phone**: Android app → Photos → Backup → *Back up now*,
   then turn on *Back up new photos automatically*.
5. **Reach it from anywhere** (optional): see [REMOTE_ACCESS.md](REMOTE_ACCESS.md).

## Adding disks

Plug in extra disks, then open **Storage** in the dashboard. Feather can make a
ZFS pool (mirrored or single), an ext4/XFS/Btrfs volume, or combine disks with
mergerfs + SnapRAID. Existing ZFS pools from another system can be imported.

## Updating

Settings → General & updates checks for new releases and installs them, keeping
the previous version so it can roll back. `feather updates` on the server lists
pending Debian package updates.

## Troubleshooting

| Problem | Fix |
|---|---|
| The page doesn't open | Make sure your computer is on the same network. Try `http://feather.local:8080`. On the server, `systemctl status featheros` shows whether it's running. |
| The USB stick doesn't boot | Turn off Secure Boot in the firmware settings, or try the other USB entry (UEFI vs legacy). |
| "Docker is not running" | `sudo systemctl restart docker`, then reload the page. |
| Port 8080 is taken | Set `http_bind` in `/etc/featheros/config.toml` (see `os-builder/config.example.toml`) and restart with `sudo systemctl restart featheros`. |
| Forgot your password | Sign in with a recovery code if you saved them, or ask another administrator to set a new one in Settings → Users & access. |

Something else? Open an issue with the output of
`sudo journalctl -u featheros -n 200`, after removing anything private.
