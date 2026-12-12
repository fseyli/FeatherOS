# Recovering a Feather OS home server

The unit of recovery is a restic snapshot identified by its full ID. A successful
transfer, a repository check and a verified restore answer different questions.
An installation can pass one and fail another.

## Materials to keep off the server

1. Include the desired household directories, application bind mounts and
   `/var/lib/featheros` in an app-aware backup. The latter includes the account
   database and managed Compose projects on a standard installation. Check the
   paths on systems with custom storage.
2. Save the encrypted Recovery Bundle after changing configuration. Keep its
   passphrase separately. The v0.3 bundle contains settings, share paths and
   access rules, proxy routes and their enabled state, backup job definitions,
   destinations and key identifiers. It can contain sensitive configuration.
3. Save each repository passphrase separately, or escrow the matching
   `/var/lib/feather-agent/backup-keys/<key_id>.key` on owner-controlled media.
   Also retain any SFTP, object storage, disk encryption, TLS, external identity
   and application secrets needed on the new host. A key identifier alone cannot
   open a repository. User databases and application files require snapshots.
4. Keep an independent copy offline. For example, finish and verify an encrypted
   backup on removable storage, safely eject it and store it disconnected. Rotate
   another drive for newer backups. An owner-controlled machine can instead pull
   a quiescent repository into storage the server has no permission to modify.
   Record the snapshot ID, host, date, included paths and sample hashes with
   the recovery materials. Test that independent copy with the server offline.

## Staging on a replacement machine

Use a clean host with restic, Python 3.11 or newer, argon2-cffi and cryptography.
The Debian packages used for the Python dependencies are `python3-argon2` and
`python3-cryptography`. Use a writable working copy of the repository and
enough free space for the entire restored tree. Protect the output like the
original server. Run as root on an isolated machine to preserve numeric ownership.

```sh
restic -r /mnt/working/repo --password-file /media/owner/repository.key snapshots
/usr/bin/python3 tools/restore-home.py \
  --bundle /media/owner/feather-recovery-bundle.json \
  --destination offline --repository /mnt/working/repo \
  --key /media/owner/repository.key --snapshot "$SNAPSHOT_ID" \
  --output /mnt/replacement/recovery
```

Set `SNAPSHOT_ID` to the full 64-character ID from the saved inventory or
`restic snapshots --json`. Use the destination name recorded in the bundle.
The tool prompts for the bundle passphrase or reads a protected file supplied
with `--bundle-key`. It requires a v0.3 inventory. Earlier bundles may lack
share and proxy records. Existing repositories remain readable with restic.

The output must be a new directory. A successful run creates `tree/`, a
decrypted `inventory.json` and a final `verified.json` report. An interrupted
run may leave an incomplete private tree. Resume recovery using a fresh output
directory. The command never starts services or replaces live files.

- Compare the recovered files, paths, ownership, group IDs, modes and hashes with
  the saved records. Reconcile the inventory with the snapshot date. Check share
  permissions and user identities before enabling network access.
- For SQLite, use the integrity-checked export mapped to each original path in
  `verified.json`. Restore while the consuming service is stopped. Keep old
  journals, WAL and SHM files separate from the export. Restore ownership and
  permissions. Open the restored database and check a known record. This also
  applies to `feather.db`.
- For PostgreSQL, use `pg_restore --exit-on-error` against a fresh, isolated
  database with compatible roles and extensions. Check known records and
  application startup before switching over. Treat database archives as
  executable input and use only trusted backups.
- Review recovered Compose files, mount points and credentials. Reconnect each
  repository with its matching key, check access and test a fresh backup and
  restore before retiring the old machine. Record elapsed time and the age of
  the newest recovered write.

## What v0.3 verifies

The agent embeds its Python helper at build time. Private exports are staged
under the agent's recovery directory and removed after backup. The archive maps
each export to its source in
`var/lib/feather-agent/recovery/<key_id>/exports/manifest.json` on standard
installations. The job records a full snapshot ID and repository identity only
after restic succeeds. Retention updates the recorded snapshot set. The map
counts one original plus copies evidenced on distinct known disks. Unresolved
storage, virtual devices and a remote address alone earn no extra physical copy.
A remote destination can still qualify as off-site.

An app-aware job recognizes SQLite headers in regular `.db`, `.sqlite` and
`.sqlite3` files. It uses SQLite's online backup API and integrity check. The
supported PostgreSQL profile is a running container labeled
`dev.featheros.backup=postgres`, with a bind mount at
`/var/lib/postgresql/data` inside the selected sources. It exports the
`postgres` database with `pg_dump -Fc` as the postgres user. The test uses
PostgreSQL 16. Other databases, roles and external volumes need separate
coverage. Only recorded exports have application consistency evidence. Raw
files remain part of the filesystem snapshot. Independent exports can represent
different points in time.

The scheduler attempts a sample every 30 days per eligible destination within
the configured window. Without a window record the default is 02:00–05:00 UTC.
A disabled window removes the time restriction. Claims survive restarts. Failed
attempts wait a day before retrying. The sample rotates through nonempty regular
files of at most 512 MiB, skipping unsafe filter characters. It uses a private
temporary directory, reserves free space, limits execution time and compares
the restored file's SHA-256 with a separate read of that snapshot. A sample
credits just that file. Manual drills still restore and verify the full snapshot.
The [monthly exercise](../.github/workflows/recovery.yml) restores a synthetic
household on a second runner. Household-specific exercises still require
owner-held materials.

Windows reads and sends 8 MiB chunks. An acknowledged offset belongs to the
file path and SHA-256. A changed source cannot commit a mix of versions.
Android checks cached entries against the server while respecting media and
metered-network settings. Recorded Feather deletions, moves and trash entries
suppress automatic repair. An out-of-band deletion or a purge predating the
deletion records may be indistinguishable from lost data. Legacy servers
without repair evidence retain the previous behavior for cached entries.
