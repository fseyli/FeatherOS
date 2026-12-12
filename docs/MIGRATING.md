# Moving to Feather OS from another home-server OS

Feather OS can bring over:

- **Apps**: every Docker Compose project, and containers started without
  Compose (Unraid, Synology, `docker run`), turned into Compose files;
- **App data**: the folders your apps keep their data in;
- **Docker volumes** and **images** that can't be downloaded again;
- **Databases**: consistent dumps of Postgres, MySQL and MariaDB, as a safety copy;
- **Shares**: your Samba shares, recreated on Feather.

It works from **CasaOS, ZimaOS, Umbrel, TrueNAS SCALE (24.10+), Unraid,
OpenMediaVault, Synology (Container Manager), Portainer, Dockge** and any
Linux machine running Docker.

**Your old server is only read, never changed.** Nothing is stopped, moved or
deleted there, so you can always go back.

---

## The safest way: two disks

Install Feather OS on a **new disk** and keep the old one as it is.

1. On the old server, export (below).
2. Put a new disk in the machine (or use a second machine) and install Feather
   OS on it ([INSTALL.md](INSTALL.md)). Don't install over the old disk.
3. Mount the old disk read-only on Feather and import (below).
4. Check everything works for a few days. Only then reuse the old disk.

You can also move between two machines over the network (`--from-ssh`).

## Step 1: export on the old server

Copy [`os-builder/migrate/feather-export.sh`](../os-builder/migrate/feather-export.sh)
to the old server and run it as root, pointing it at a folder with some free
space (a few GB; big data isn't copied into the bundle):

```bash
sudo bash feather-export.sh /DATA/feather-migration
```

It writes a **bundle**:

| In the bundle | What it is |
|---|---|
| `compose/<project>/` | Every Compose project, found from the containers' own labels, with `.env` and small config files |
| `standalone/<name>.json` | `docker inspect` of containers started without Compose |
| `volumes/<name>.tar.gz` | Docker named volumes |
| `images/local-images.tar.gz` | Images built locally, which can't be pulled again |
| `databases/<container>.sql.gz` | Postgres / MySQL / MariaDB dumps |
| `shares/smb.conf` | Your Samba shares |
| `data-dirs.txt` | The folders your apps use, to copy across |
| `SHA256SUMS` | Checksums, so the import can tell if anything got damaged |

On systems that use their own app manager (Umbrel, TrueNAS, Unraid), the export
still works: it reads the running containers, not the app manager.

## Step 2: import on Feather OS

Copy [`os-builder/migrate/feather-import.sh`](../os-builder/migrate/feather-import.sh)
to Feather (or download it with
`curl -fsSLO https://raw.githubusercontent.com/fseyli/FeatherOS/main/os-builder/migrate/feather-import.sh`).
Try a **dry run** first:

```bash
# The old disk, mounted read-only at /mnt/old:
sudo mount -o ro /dev/sdX1 /mnt/old
sudo bash feather-import.sh --bundle /mnt/old/DATA/feather-migration --from-disk /mnt/old --dry-run

# Looks right? Run it for real:
sudo bash feather-import.sh --bundle /mnt/old/DATA/feather-migration --from-disk /mnt/old
```

Over the network instead (the old server stays running):

```bash
scp -r root@old-server:/DATA/feather-migration /DATA/
sudo bash feather-import.sh --bundle /DATA/feather-migration --from-ssh root@old-server
```

The import:
1. checks bundle checksums, required tools, source directories, available space and destination collisions before copying app data;
2. copies each app data folder (with `rsync`, keeping permissions and times);
3. checks local image tags and verifies restored Docker volumes against the original archives. Conflicting non-empty volumes stop the import;
4. prepares the apps and shares for Migration Center;
5. keeps the database dumps in `/DATA/Backups/migration-dumps`.

The importer stages mapping files on the new server under
`/DATA/.feather-import/<bundle-id>/.feather-mapped`. It does not write to
the source bundle. If a transfer stops, repeat the same command with the
same bundle. Completed files are compared by checksum and retained. If a
destination already contains a different file, choose an unused destination
with `--map` before retrying. Keep source data stable while verifying it.
Changes on an active source can cause the final comparison to fail.

### Where data ends up

Feather keeps data under `/DATA`. Folders elsewhere are moved for you, and the
Compose files are updated to match:

| From | Moved to |
|---|---|
| Umbrel `~/umbrel/app-data` | `/DATA/AppData` |
| Unraid `/mnt/user/appdata`, `/mnt/user/…` | `/DATA/AppData`, `/DATA/…` |
| Synology `/volume1/docker`, `/volume1/…` | `/DATA/AppData`, `/DATA/…` |
| TrueNAS `/mnt/<pool>/…` | `/DATA/…` |
| CasaOS / ZimaOS `/DATA/…` | unchanged |

Add your own with `--map /old/path=/new/path` (repeatable).

## Step 3: import the apps in Migration Center

1. Open the dashboard → **Settings → Migration Center**.
2. Choose **Feather export bundle** and enter the path the import printed
   (it ends in `.feather-mapped`).
3. Click **Run read-only dry scan**. Every app is listed as *compatible*,
   *partial* (works, but check something, like privileged mode) or *manual*
   (needs a change first, like an app using Feather's own port 8080).
4. Click **Import**. Apps appear under **Apps**, stopped, so you can review
   each one before starting it. Shares from the old server are recreated.

Migration Center can also scan an old disk directly (without the scripts) for
CasaOS, ZimaOS, Umbrel, TrueNAS, Portainer, Dockge and plain Compose folders;
data and volumes then need copying yourself.

## Afterwards

- Start each app from **Apps** and check it.
- Recreate users and Samba passwords in **Settings → Users & access**
  (passwords can't be exported).
- Set up **Backup** on Feather before you reuse the old disk.

## Good to know

- Apps using ports **8080** or **8443** clash with Feather's dashboard: change
  the app's port in Migration Center before starting it.
- Ports **80** and **443** stay free on Feather, so reverse proxies move over as they are.
- GPU passthrough (`/dev/dri`) is kept; check the app has access after moving.
- Big media libraries copy at disk speed: plan an evening for several terabytes.
