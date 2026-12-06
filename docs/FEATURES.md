# Feather OS features

Everything below is in the server, the web dashboard and, where it makes
sense, the Windows and Android apps. Nothing uses AI: every decision is made
by plain rules you can read in the code.

## Photos, music and movies

- **Phone backup (Android)**: every photo and video in every folder, any size.
  Files upload in resumable pieces, four at a time, and are checked by
  SHA-256 on the server. Choose when it runs: right after a new photo, every
  hour, and whether mobile data may be used (videos can wait for Wi-Fi).
- **Gallery**: timeline, albums (manual and smart), map, places, favourites,
  archive, hidden, duplicates and similar photos, memories ("on this day"),
  RAW and HEIC, shared links with passwords and expiry, and an Android widget.
- **Music**: albums, artists, genres, playlists (and smart playlists), radio,
  lyrics, ReplayGain, gapless playback, Subsonic API for other players,
  offline downloads, Android Auto, and handoff between devices.
- **Movies and shows**: local metadata (`.nfo` and artwork files), resume on
  any device, skip intro, next episode, subtitles, HLS transcoding with
  hardware acceleration when available, and watch together.

## Files and sharing

- Files app with uploads that resume, archives, a recycle bin and previous
  versions (ZFS snapshots).
- **Previous Versions in Windows**: right-click a file on a Feather share →
  Properties → Previous Versions lists the automatic snapshots.
- **Files on demand (Windows)**: your server's files in a Feather folder in
  Explorer, downloaded only when opened.
- Share links with passwords, expiry, download limits and **receipts** of
  every open and download.
- Samba and NFS shares; PeerDrop between your devices; a **shared clipboard**.

## Backups and protection

- **Irreplaceability ranking**: phone and PC backups, documents and personal
  photos rank above things you can download again; Feather shows how many
  copies each irreplaceable folder has and whether one is off-site.
- **Backups** with restic to a local disk, USB, SFTP, S3 or another Feather,
  verified, with monthly isolated test restores and encrypted recovery bundles.
- **Grab-and-go drive**: plug in a USB drive and it refreshes an encrypted copy
  of everything irreplaceable, with instructions to read it without Feather.
- **Buddy backup**: host a friend's encrypted backup with a space limit; they
  host yours.
- **Failing-disk evacuation**: SMART warnings start the backups that cover the
  data on that disk and tell you what isn't covered.
- **Disk-full forecast** and **what's growing**, per folder.
- **Space reclaimer**: exact duplicate files; keep one and link or bin the rest.
- **Ransomware tripwires**: decoy files that trigger a snapshot and an alert.

## Security

- **Approve on your phone**: sign-ins (and, if you want, admin actions such as
  restarts, firewall changes and removing devices) wait for a tap on your
  phone, picking the number shown on the screen. Recovery codes and
  authenticator apps still work.
- Two-step sign-in (TOTP), passkeys, per-device keys, sessions you can revoke.
- **Lost phone**: lock a device out and wipe Feather's data from it remotely.
- **Legacy access**: trusted people get read-only access to folders you choose
  if you stop signing in for a long time, after a warning you can cancel.
- nftables firewall with a two-minute "keep these settings?" undo, an exposure
  monitor of listening ports, an audit log, and a privilege split: the web
  service runs unprivileged and asks a small root agent for allowed actions.

## Server health

- Live CPU, memory, temperatures, storage, network and power use; 90 days of
  history.
- **Why did my server restart?**: power cut, overheating, a frozen system, a
  kernel crash or an out-of-memory stop, explained from the logs.
- **Internet watchdog**: outages and their length, optional nightly speed
  test, and a report to send your internet provider.
- The Doctor finds problems and offers fixes you approve; notifications with
  quiet hours.

## Apps and automation

- App Store with the CasaOS and community catalogs, a permission sheet for
  every app, and screenshots.
- Docker and Compose stacks with revisions; virtual machines (KVM, GPU
  passthrough); ZFS pools, snapshots and imports; Btrfs/ext4/XFS,
  mergerfs + SnapRAID, LUKS.
- **Flow automations**: schedules, thresholds, webhooks and **arrival
  triggers** ("my phone arrived home" → start backups, wake my PC).
- **Migration Center**: brings apps, data, volumes and shares over from
  CasaOS, ZimaOS, Umbrel, TrueNAS, Unraid, OpenMediaVault, Synology,
  Portainer, Dockge or any Docker host.
- Feather Mesh (several servers), Blueprints (configuration you can diff and
  restore), transactional updates with rollback, a JSON API and a CLI.

## Windows app

Tray app with live status, folder backup to the server, Photos, Music and
Movies, files on demand, PeerDrop, shared clipboard, handoff, watch together,
**new PC in one click** (save this PC's apps, drives and settings; restore them
on a new PC with winget), Explorer "Send to Feather", light and dark themes.

## Android app

Photo and video backup, Gallery, Music (background playback, Android Auto,
offline), Movies, approve sign-ins, shared clipboard, handoff, watch together,
PeerDrop, home-screen widgets (status and "on this day"), lost-phone wipe,
light and dark themes.
