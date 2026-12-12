# Developing Feather OS

A light, self-hosted home server layer for **Debian 13 (Trixie)**. One Rust
daemon serves a React web desktop and a JSON/WebSocket API on ports **8080**
(HTTP) and **8443** (HTTPS), leaving 80/443 free for the websites and reverse
proxies you host. Directory layout follows ZimaOS/CasaOS conventions
(`/DATA/AppData`, `/DATA/Media`) so existing containers migrate as-is.

```
backend/      feather-daemon — unprivileged web service: Rust, axum, sqlx/SQLite, sysinfo, rust-embed
  crates/feather-core       shared: agent protocol, command policy, power & disk parsers, share/network/WireGuard renderers, PTY
  crates/feather-agent      root agent on /run/feather/agent.sock (SO_PEERCRED: root + feather only)
  crates/feather-cli        `feather` command-line tool (ping, updates, power, policy-check)
  crates/feather-installer  standalone Feather OS installer (hardware/disk probe, headless pairing, 16-stage executor, embedded UI)
frontend/     Web desktop + Feather Installer UI — React 19, TypeScript, Vite, Tailwind CSS v4, Zustand, Framer Motion
docs/         user guides (install, migrating, remote access, features) and this file
design/       approved mockups: mockups/*.html (open in a browser), mockups-source/
os-builder/   mkosi/ (A/B EROFS image & installer ISO), tests/qemu-test.sh, install.sh, systemd units, config
```

## Installation and recovery verification

For release gates, signing inputs, test commands and the installation matrix, see
[Release qualification](RELEASE.md). The public ISO and Debian provisioning
archive have their own installation tests in `.github/workflows/release.yml`.

The separate A/B installer and recovery workflow in
`.github/workflows/release-verification.yml` builds test-signed mkosi media
on a Debian 13 toolchain and uses a new QEMU disk for each run.
The checks cover rejection of invalid media before disk writes, first login after removing
the installer, a second login, a signed slot update, interruption of an inactive-slot write,
boot fallback, and the checksum of a file in `/DATA`. The suite also checks scheduled
restic backup across a daemon restart and compares the restored file with its original
checksum. Native Windows tests cover login from a legacy installer database after two
database opens. The Linux VM suite, physical hardware and Secure Boot are pending verification.

To run the same checks on a Linux build host, set `FEATHER_RAUC_CERT` and
`FEATHER_RAUC_KEY` to an external signing certificate and its matching key, then run:

```sh
bash os-builder/mkosi/build-image.sh
bash os-builder/mkosi/build-rauc-bundle.sh --version acceptance --rootfs os-builder/dist/feather-system.erofs
python3 os-builder/tests/release_vm.py --image os-builder/dist/feather-installer.raw --bundle os-builder/dist/feather-os-acceptance-amd64.raucb
```

**Desktop changes.** Backup shows per-app mount coverage, the latest completed backup, and
verified restores of local-host snapshots. Settings → Power & hardware uses the installer's
hardware probes. Monitor retains hourly volume samples for 90 days and estimates time to
a configurable usage threshold from up to 30 days of history. Containers previews Compose
changes and registry image digests before redeployment. Restic replication uses an HTTPS
repository registered as a Feather backup destination on the paired hostname. ZFS and
blueprint rules report peer reachability.

## Status

| Phase | Scope | State |
| --- | --- | --- |
| 1 | Workspace, auth, live telemetry, web desktop shell | **Done** |
| 2 | Docker engine (bollard), Compose stacks, App Store templates | **Done** |
| 3 | Storage: lsblk/SMART, OpenZFS pools and snapshots, Samba/NFS, file manager | **Done** |
| 4 | Web terminal, Caddy reverse proxy, network settings, `install.sh`, bootable ISO | **Done** |
| M1 | Privilege split (agent + policy), persistent jobs, `/api/v1` + OpenAPI, CLI | **Done** (Windows-verified; Linux pending) |
| M2 | `feather-installer`, power & device profile, light-mode installer UI, `mkosi` A/B EROFS + QEMU harness | **Done** (Windows-verified; Linux/QEMU pending) |
| M3 | OOBE checklist, TOTP 2FA, passkeys, recovery codes, RBAC, sessions, scoped API tokens, CSRF, nftables firewall & exposure monitor | **Done** (Windows-verified; Linux `nft`/`ss` pending) |
| M4 | Transactional A/B updates (RAUC), rollback, Feather Rescue health check, Recovery tools & signed bundle builder | **Done** (Windows-verified; Linux/QEMU rollback pending) |
| M5 | Feather Time unified backups (`restic`), verification, isolated restore drills, Readiness score & AES-256-GCM Recovery Bundle | **Done** (Windows-verified; Linux `restic` pending) |
| M6 | Feather Pulse bounded SQLite history & CSV export, RAPL/NUT UPS power telemetry, Feather Doctor rules + previewed fix plans, Event timeline & Alert channels | **Done** (Windows-verified; Linux RAPL/NUT pending) |
| M7 | Agent-side Docker socket proxy, ZFS import/export/replace/expand, Btrfs/ext4/XFS/mergerfs+SnapRAID & LUKS2 adapters, Files Recycle Bin/snapshots/share links, App Permission Sheet, digest pinning, limits & rollback | **Done** (Windows-verified; Linux proxy/storage pending) |
| M8 | Virtualization (KVM/libvirt/Incus/sysext) & GPU manager, Feather Flow automation, Feather Mesh pairing, Feather Blueprints & drift diff, Migration Center (CasaOS/ZimaOS dry-run & import) | **Done** (Windows-verified; Linux KVM/GPU/sysext pending) |
| M9 | Spec Phase 5: Overview Trust Panel, Maintenance windows & energy scheduling, Ransomware tripwire canaries, Storage tiering, HA replication, Feather Lab canary sandboxes & Local AI probe | **Done** (Windows-verified; Linux `rtcwake`/`zfs send`/`feather-ai` pending) |
| Waves 1–4 | Pre-Companion Hardening, UX & API Readiness: autonomous scheduler, job cancellation, AES-256-GCM secret sealing, Docker host-bind policy, light-mode share password page, `Ctrl+K` Command Palette + Bell/Jobs drawer, route code-splitting (`main.js` 492→205 kB), interactive `Sparkline`, App Store permission preview & bundle export, Files preview/ZIP, expanded `feather` CLI, `install.sh` M1–M9 parity, GitHub Linux CI, Avahi `_feather._tcp`, Companion Device Registry & SHA-256 Delta Sync (`/sync/check`, `/sync/upload`, `/sync/inbox`) | **Done** (Windows-verified; Linux CI/Avahi/Docker-proxy pending) |
| Companions | **Windows Client** (`windows-client/`, Tauri v2 + Rust + React 19 + Tailwind v4 light-mode `360×480` tray popover: mDNS `_feather._tcp` + VPN fallback, Windows Credential Manager `keyring`, native `cmdkey`/`net use` Feather-HD SMB mount, `notify` SHA-256 folder delta sync, Wake-on-LAN) and **Android Client** (`android-client/`, Kotlin + Jetpack Compose + Material 3 light-mode phone/foldable app: NSD LAN + VPN roaming, Android Keystore AES-256-GCM token store, live WebSocket telemetry & Docker controls, `WorkManager` Wi-Fi Camera Roll backup, Share Sheet `/DATA/Inbox/` upload) | **Done** (Windows binary, 4 Rust tests, 4 UI screenshots, Android `app-debug.apk` & JVM unit tests verified) |

The companion clients (Windows tray app and Android app) are specified in
`companion_clients_master_prompt.txt` and build on the same daemon.

## Privilege split (M1)

The web service runs as the `feather` account. Everything that needs root
goes to `feather-agent` as a typed operation; the agent re-validates it:

- **Commands** are checked against `feather_core::policy`, which allows exact
  argument shapes only (for example `zpool create` must mount under
  `/DATA/<pool>`, `zfs set` may only change compression and quota,
  `smbpasswd` only touches regular users with uid ≥ 1000, `systemctl` only
  Feather's units). Anything else is refused with 403.
- **Configuration files** are rendered by the agent from structured data
  (shares, networkd units) so Samba directives such as `root preexec` cannot be
  injected; WireGuard configs with Pre/Post hooks are refused; network changes
  keep a backup until confirmed.
- **Host terminal and power** are agent operations too.
- `agent.mode = "embedded"` runs the same executor in-process (development on
  Windows/macOS, or a daemon running as root without the agent).

Docker access now routes through `feather-agent`'s policy-enforcing proxy
(`/run/feather/docker-proxy.sock`, M7), removing the root-equivalent `docker`
group from `featheros.service`.

**Jobs.** App actions and system updates run as jobs stored in SQLite with
their full output. `GET /api/v1/jobs`, `GET /api/v1/jobs/{id}` and the
`/api/v1/jobs/{id}/events` WebSocket replay and follow them. A job still
running when the service restarts is marked *interrupted*, never succeeded.

**API.** Every route is served under `/api/v1` (and `/api` for existing
clients). `/api/v1/openapi.json` documents health and jobs so far; the other
endpoints are added as they are migrated.

## What phase 1 includes

- **Accounts.** First-run setup creates the administrator. Passwords are hashed
  with Argon2id. Sessions are HS256 JWTs in an HttpOnly, SameSite=Strict cookie
  (or `Authorization: Bearer` for companion clients). Changing a password signs
  out every other session. Repeated failed sign-ins lock the address out with
  exponential back-off (1 → 15 minutes). Sign-ins and password changes are
  written to an audit log.
- **Live telemetry.** One sampler thread reads CPU (total, per thread,
  frequency, package temperature), memory and swap, load average, mounted
  volumes, every network interface with addresses and throughput, and all
  thermal sensors. Clients get it from `GET /api/telemetry/snapshot` or as a
  push stream on `GET /api/telemetry/ws`.
- **Web desktop.** The Feather design: floating pill navigation, an Overview
  with live clock, system, storage and network widgets beside the app grid, a
  Monitor page with history charts, per-thread load, volumes, interfaces and
  sensors, and Settings with password change and system details.
- **Single binary.** The built UI is embedded with `rust-embed`; HTTPS uses a
  self-signed certificate generated on first start unless you configure your own.

## What phase 2 includes

- **Docker engine.** Containers (list, inspect, start, stop, restart, remove),
  live logs over WebSocket, images (list, remove) and image pulls with
  per-layer progress — all through `/var/run/docker.sock` with bollard.
- **Compose stacks.** Feather keeps its stacks in
  `/var/lib/featheros/stacks/<name>/docker-compose.yml`. Stacks made by ZimaOS,
  CasaOS, Portainer or the CLI are discovered from container labels, so
  migrated apps appear and can be edited in place. Files are validated
  (structure, ports, bind mounts outside `/DATA`, privileged mode, the Docker
  socket, then `docker compose config`), saved with a `.bak` of the previous
  version, and deployed with the `docker compose` CLI while its output streams
  to the browser. Ports already used by another container, and Feather's own
  8080/8443, are refused before anything starts.
- **App Store.** Add catalogs as zip URLs or server folders; the CasaOS/ZimaOS
  layout (`Apps/<app>/docker-compose.yml` with `x-casaos`) and the Runtipi
  layout (`apps/<id>/config.json`) are detected automatically. Both official
  catalogs (183 + 261 apps) import in seconds. Installing renders the template
  into a stack: `$AppID`, `$PUID`, `$PGID`, `$TZ` and Runtipi variables go into
  the stack's `.env`, Runtipi form fields become a form (random secrets are
  generated), Runtipi's private network is removed, container names are
  scoped to the stack, and app data lives in `/DATA/AppData/<name>`. You can
  also deploy any compose file and save it as a reusable template.
- **Web desktop.** The Overview app grid lists installed apps with live state;
  click to open an app, or use its menu to start, stop, restart or manage it.
  New **App Store** and **Containers** pages (stacks, containers, images,
  compose editor, logs, pulls).

Requires Docker Engine with the Compose plugin on the server.

## What phase 3 includes

- **Disks.** Every disk from `lsblk` with its partitions and what it is used
  for (system, ZFS pool, mounted, free), plus SMART health from `smartctl`:
  pass/fail, temperature, power-on time, SSD/NVMe wear and reallocated or
  pending sectors. Sleeping disks are not woken up; readings are cached for
  ten minutes.
- **ZFS.** Create stripe, mirror and RAID-Z1/2/3 pools from unused disks
  (by-id paths, `ashift=12`, zstd, mounted at `/DATA/<pool>`), with a typed
  confirmation before anything is erased. Pool health and the vdev tree with
  per-disk error counters, scrubs, datasets with compression and quotas,
  manual snapshots, rollback, and hourly/daily/weekly automatic snapshots
  that keep the newest N (only Feather's own snapshots are ever pruned).
- **Shares.** SMB and NFS shares of folders under `/DATA`, with per-user
  read or read-write access for SMB and allowed networks for NFS. Feather
  writes only its own files (`/etc/samba/feather-shares.conf`, included from
  `smb.conf`, and `/etc/exports.d/feather.exports`), checks them with
  `testparm`/`exportfs`, reloads the services and rolls back on failure.
- **Files.** A file manager for `/DATA`: browse, filter, list or grid view,
  new folder, rename, move, copy, delete, permissions, zip/tar/tar.gz
  extraction, drag-and-drop uploads in resumable 8 MB chunks, downloads with
  Range support, image/text/audio previews and a video player that converts
  MKV/HEVC/DTS to MP4 on the fly with FFmpeg (H.264 video is passed through).
  Paths are resolved with symlinks followed, so nothing outside `/DATA` is
  reachable.

Uses `util-linux`, `smartmontools`, `zfsutils-linux`, `samba`,
`nfs-kernel-server` and `ffmpeg`; each feature reports clearly when its tool
is missing.

## What phase 4 includes

- **Terminal.** A root shell in the browser (xterm.js over a real PTY via
  `portable-pty`), or a shell inside any running container. Administrators
  only; every session is audited.
- **Network.** Interface addressing through systemd-networkd (DHCP or static
  with gateway and DNS). Changes apply at once and are **undone after two
  minutes unless you keep them**, so a typo cannot lock you out; if the
  address changed, the page links to the new address to confirm.
- **Domains & HTTPS.** Map domains to apps through Caddy's admin API
  (`localhost:2019`): Let's Encrypt for public domains, Caddy's local CA for
  home-network names, or plain HTTP. Routes are stored by Feather and
  re-published if Caddy restarts; a configuration Caddy rejects is rolled back.
- **Remote access.** Tailscale (connect with a sign-in link, disconnect, sign
  out) and WireGuard tunnels (add a provider's config, start/stop, start at
  boot). Configs that run commands (`PostUp` etc.) are refused.
- **System.** Debian updates (check, list with security fixes highlighted,
  install with live output) and restart / shut down.
- **Installer and ISO.** See below.

## Install on a PC

### Option A — image-based installer (recommended)

Build and verify signed media with the commands above. The resulting `os-builder/dist/feather-installer.raw` is a bootable disk image for a USB stick. Boot the media, select the target disk, and complete the installer wizard.

### Option B — legacy Debian live ISO

Build the ISO on any Debian 13 machine or VM (about 15–40 minutes):

```sh
cd frontend && npm ci && npm run build && cd ..
cd backend && cargo build --release --workspace && cd ..
sudo apt-get install live-build curl
sudo os-builder/build-iso.sh --binary backend/target/release/feather-daemon
```

This writes `os-builder/dist/feather-os-0.2.0-amd64.iso`. Flash it to a USB
stick (balenaEtcher, Rufus or `dd`), boot the PC from it and choose
**Install**. The installer asks for the disk, your user name and password and
the time zone; everything else is preconfigured. After the reboot the screen
shows `http://<address>:8080` — open it from any device to create the
administrator account. Add data disks later as ZFS pools from **Storage**.

The ISO is Debian 13 with Docker, OpenZFS (built for the image's kernel),
Samba, NFS, Caddy, Tailscale, WireGuard, SMART tools and FFmpeg preinstalled,
the `/DATA` layout, networking on systemd-networkd and Feather enabled at boot.

### Option C — on an existing Debian 13 install

```sh
sudo os-builder/install.sh --binary backend/target/release/feather-daemon --manage-network
```

`--manage-network` moves wired interfaces to systemd-networkd so Feather can
set addresses (the old `/etc/network/interfaces` is backed up). Leave it out
to keep your current network setup; Feather then shows it read-only.

## API (phases 1–2)

| Method | Path | Auth | Purpose |
| --- | --- | --- | --- |
| GET | `/api/health` | — | Liveness and version |
| GET | `/api/auth/status` | — | `setupRequired` and the current user, if any |
| POST | `/api/auth/setup` | — | Create the first administrator (only once) |
| POST | `/api/auth/login` | — | `{ username, password }` → session cookie |
| POST | `/api/auth/logout` | — | Clear the session cookie |
| GET | `/api/auth/me` | ✓ | Current user |
| POST | `/api/auth/password` | ✓ | `{ currentPassword, newPassword }` |
| GET | `/api/telemetry/snapshot` | ✓ | Latest telemetry sample |
| GET | `/api/telemetry/ws` | ✓ | WebSocket stream of samples |
| GET | `/api/docker/info` | ✓ | Docker availability and version |
| GET | `/api/docker/containers` | ✓ | All containers |
| GET / DELETE | `/api/docker/containers/{id}` | ✓ / admin | Inspect / remove (`?force=&volumes=`) |
| POST | `/api/docker/containers/{id}/{start\|stop\|restart}` | admin | Container lifecycle |
| GET | `/api/docker/containers/{id}/logs` | admin | WebSocket log follow (`?tail=`) |
| GET | `/api/docker/images` | ✓ | Images |
| GET | `/api/docker/images/pull?image=` | admin | WebSocket pull progress |
| DELETE | `/api/docker/images/{ref}` | admin | Remove an image |
| GET | `/api/stacks` | ✓ | Every compose stack with state and app metadata |
| GET / PUT / DELETE | `/api/stacks/{name}` | ✓ / admin | Read, save (validated) or remove (`?purgeData=`) |
| POST | `/api/stacks/{name}/validate` | ✓ | Validate a compose file |
| GET | `/api/stacks/{name}/run?action=` | admin | WebSocket: `up`, `start`, `stop`, `restart`, `pull`, `update`, `down` |
| GET / POST | `/api/store/sources` | ✓ / admin | Catalogs; adding one syncs it |
| POST / DELETE | `/api/store/sources/{id}[/sync]` | admin | Re-sync or remove a catalog |
| GET | `/api/store/apps?q=&category=` | ✓ | Browse apps |
| GET | `/api/store/apps/{source}/{app}` | ✓ | App details, form fields, compose file |
| POST | `/api/store/install` | admin | Render an app into a new stack |
| POST / DELETE | `/api/store/templates[/{app}]` | admin | Custom templates |

## Build

Requirements: Rust 1.85+ and Node.js 20+.

```sh
cd frontend
npm install
npm run build          # writes frontend/dist, embedded by the daemon

cd ../backend
cargo build --release --workspace  # feather-daemon, feather-agent, feather
cargo test --workspace
```

## Run

```sh
# install.sh does all of this (user, ACLs on /DATA, both services):
sudo os-builder/install.sh --binary backend/target/release/feather-daemon
```

Open `http://<server-ip>:8080` and create the administrator account.

The config path can be changed with `--config <path>` or `FEATHER_CONFIG`.
Without a config file the defaults in `os-builder/config.example.toml` apply.

## Develop

```sh
cd backend && cargo run -- --config ./dev.toml   # daemon on :8080
cd frontend && npm run dev                       # Vite on :5173, proxies /api and the WebSocket
```

A minimal `dev.toml` for a non-Linux machine:

```toml
http_bind = "127.0.0.1:8080"
https_bind = "127.0.0.1:8443"
data_dir = "./feather-data"
```
