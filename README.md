<p align="center">
  <img src="docs/images/banner.png" alt="Feather OS: your home server, effortless" width="100%">
</p>

<p align="center">
  <a href="https://github.com/fseyli/FeatherOS/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/fseyli/FeatherOS?label=download&color=111214"></a>
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-111214">
  <img alt="Debian 13" src="https://img.shields.io/badge/runs%20on-Debian%2013-111214">
  <img alt="Apps" src="https://img.shields.io/badge/apps-Web%20%C2%B7%20Windows%20%C2%B7%20Android-111214">
</p>

# Feather OS

**Feather OS turns any spare PC into a home server you actually enjoy using.**
Back up every photo from your phone, stream your music and movies, run
hundreds of self-hosted apps, and keep your files safe, all on hardware
you own, with no subscription and no cloud in between.

It comes with a fast web dashboard, a **Windows app** and an **Android app**
that work the same at home and away. Feather tells you in plain words what is
going on and what to do next, so you never need a terminal.

---

## Why Feather OS

| | Feather OS | Typical home-server OS |
|---|---|---|
| **Your phone's photos** | Every photo and video, any size, backed up the moment you take it; resumes after a dropped connection | Manual, or a separate app to install |
| **Media** | Gallery, Music and Movies built in, with apps on Windows and Android | Install and configure separate apps |
| **Signing in** | Approve on your phone by picking a matching number | Passwords and 6-digit codes |
| **"Am I safe?"** | One panel: which irreplaceable folders have only one copy, and why the server last restarted | Logs and dashboards to interpret |
| **Off-site backup** | Swap encrypted backups with a friend's Feather, no cloud bill | Pay for cloud storage |
| **When you're gone** | Legacy access: chosen people can open chosen folders, after a warning you can cancel | Nothing |
| **Moving in** | Brings over apps, data, volumes and shares from CasaOS, ZimaOS, Umbrel, TrueNAS, Unraid, Portainer and more | Start again |

Feather OS runs on **Debian 13**, keeps ports 80 and 443 free for your own
websites, and stores everything in plain folders under `/DATA` (the same
layout as CasaOS and ZimaOS), so nothing is ever locked in.

## Features

<table>
<tr>
<td width="50%"><img src="docs/images/overview.png" alt="Overview"></td>
<td width="50%"><img src="docs/images/gallery.png" alt="Gallery"></td>
</tr>
<tr>
<td><b>Overview</b>: live CPU, memory, storage and network; a health score; your apps at a glance.</td>
<td><b>Gallery</b>: a timeline of every photo and video, albums, map, favourites, duplicates and shared links.</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/music.png" alt="Music"></td>
<td width="50%"><img src="docs/images/protection.png" alt="Protection"></td>
</tr>
<tr>
<td><b>Music</b>: albums, artists, playlists, radio and lyrics, in the browser, on Windows, on Android and in Android Auto.</td>
<td><b>What can't be replaced</b>: phone backups and documents come first; how many copies exist, what's growing, and when a disk fills up.</td>
</tr>
<tr>
<td width="50%"><img src="docs/images/approve-settings.png" alt="Approve on your phone"></td>
<td width="50%"><img src="docs/images/legacy.png" alt="Legacy access"></td>
</tr>
<tr>
<td><b>Approve on your phone</b>: sign-ins and admin actions wait for a tap on your phone.</td>
<td><b>Legacy access</b>: if something happens to you, the people you trust can open the folders you chose.</td>
</tr>
</table>

**Everyday**
- **Photo and video backup** from Android: every folder, any size, resumable, as soon as a photo is taken; over Wi-Fi or mobile data, your choice.
- **Gallery, Music and Movies**: browse, stream and download for offline use; music hands off between devices.
- **Files**: browse, share links (with receipts of who opened them), recycle bin, previous versions, and a Windows **files on demand** folder like OneDrive.
- **App Store**: hundreds of apps from the CasaOS and community catalogs, each with a permission sheet before it installs.
- **Shared clipboard and handoff**: copy on your PC, paste on your phone; carry on a song where you left it.
- **Watch together**: play a movie in sync on several devices.

**Peace of mind**
- **Backups** with restic: local, USB, SFTP, S3 or another Feather; verified, with monthly test restores.
- **Grab-and-go drive**: an encrypted USB copy of everything irreplaceable, readable on any computer.
- **Buddy backup**: host a friend's encrypted backup; they host yours.
- **Failing-disk evacuation**: when a disk starts failing, the irreplaceable data on it is backed up straight away.
- **Why did my server restart?**: power cut, overheating, out of memory or a crash, in plain words.
- **Ransomware tripwires**, a firewall with a two-minute undo, an audit log and the Doctor, which finds problems and offers fixes.
- **Lost phone**: lock it out and wipe Feather's data from it remotely.

**For tinkerers**
- Docker and Compose stacks, virtual machines (KVM), ZFS pools and snapshots, Samba and NFS shares.
- Flow automations: schedules, thresholds, webhooks, and "my phone arrived home" triggers.
- A JSON API, a CLI (`feather`), Tailscale and WireGuard for remote access.

See [all features](docs/FEATURES.md).

## Install

You need a 64-bit PC (x86-64) with 4 GB of RAM or more and a disk you can
dedicate to Feather. An old desktop, a mini PC or a NAS box all work.

### Option 1: with a monitor and keyboard (new machine)

1. Download `feather-os-<version>-amd64.iso` from the
   [latest release](https://github.com/fseyli/FeatherOS/releases/latest).
2. Write it to a USB stick with [balenaEtcher](https://etcher.balena.io/) or Rufus.
3. Boot the server from the stick and choose **Install Feather OS**. Pick the
   disk, a username and a password; everything else is preset.
4. After the restart the screen shows the address, for example
   `http://192.168.1.20:8080`. Open it on any phone or computer and create
   your account.

### Option 2: without a monitor (machine already running Debian 13)

For signed releases starting with v0.5, first [provision the trusted
release public key](docs/INSTALL.md). Then run the installer over SSH.

```bash
curl -fsSL https://raw.githubusercontent.com/fseyli/FeatherOS/main/os-builder/get-feather.sh | sudo bash
```

It downloads the latest release, verifies the signed checksums and installs Docker,
ZFS, Samba and Feather OS. When it finishes, it prints the address to open.
Also works on a cloud VM.

Step-by-step guides, requirements and troubleshooting are in
[docs/INSTALL.md](docs/INSTALL.md).

## Apps for your devices

| | Download | What it does |
|---|---|---|
| **Windows 10/11** | `Feather_<version>_x64-setup.exe` from the [latest release](https://github.com/fseyli/FeatherOS/releases/latest) | Tray app, folder backup, Photos, Music and Movies, files on demand, "new PC in one click", PeerDrop |
| **Android 9+** | `feather-android.apk` from the [latest release](https://github.com/fseyli/FeatherOS/releases/latest) | Photo and video backup, Gallery, Music (with Android Auto), Movies, approve sign-ins, widgets |
| **Any browser** | `http://<server>:8080` | The full dashboard |

Sign in with your server's address (found automatically on your Wi-Fi) and
your account. To reach your server away from home without a VPN app, see
[docs/REMOTE_ACCESS.md](docs/REMOTE_ACCESS.md).

## Moving from another home-server OS

Feather OS brings over your apps (Compose projects and plain containers),
their data, Docker volumes, databases and Samba shares from **CasaOS,
ZimaOS, Umbrel, TrueNAS SCALE, Unraid, OpenMediaVault, Synology, Portainer,
Dockge** or any Docker host. Your old server is only read, never changed, so
you can go back at any time.

```bash
# On the old server
sudo bash feather-export.sh /path/with/space/feather-migration
# On Feather OS
sudo bash feather-import.sh --bundle /path/to/feather-migration --from-disk /mnt/old
```

Then review and import your apps in **Settings → Migration Center**. The
full guide, including moving with two disks so nothing is at risk, is in
[docs/MIGRATING.md](docs/MIGRATING.md).

## Building from source

Feather OS is a Rust daemon (axum, SQLite) with a React web app, a Tauri
Windows app and a Kotlin Android app. See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## License

[MIT](LICENSE). Feather OS stands on Debian, Docker, restic, ZFS, Samba,
FFmpeg and many other open-source projects.
