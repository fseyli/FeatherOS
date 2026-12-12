# Household access in v0.5

An account owns its device backup directories. The device name identifies a
directory, while the server checks the authenticated account on each request.
A bearer token must also have the necessary scope. An administrator using a
read-only token cannot perform an administrative operation.

| Operation | Administrator | Member | Viewer |
| --- | --- | --- | --- |
| Browse or download files directly | All server files under the configured root | Own backup trees | Own existing backup trees |
| Check, resume or upload a sync | Own device IDs | Own device IDs | Denied |
| General file changes, trash, snapshots and public link management | Allowed | Denied | Denied |
| Browse media | Own libraries, shared libraries and granted items | Same | Same |
| Register a new media library | Private or shared | Private, under an owned backup tree | Denied |
| Manage network shares, system jobs, server backups or updates | Allowed | Denied | Denied |
| Pair a companion | Admin scopes | Read and files | Read |

Direct file access requires the read scope. Sync writes require files.
Administrative APIs require an admin session or admin role and admin scope.
Media grants do not grant direct file access. Review existing library roots
before upgrading. The upgrade preserves existing library and album grants.
SMB and NFS clients use the permissions of the exported share. A public link
grants its holder access to the linked file until expiry, revocation or its
download limit. Treat the link as a credential.

## Upgrading an existing household

Back up the database and data first. A v0.4 directory can lack an owner.
Verify the account and exact directory name independently before allowing
clients to sync. An admin's first sync can claim an unassigned directory.
A member cannot claim an existing directory by supplying its name. To keep
a member's existing backup, stop the daemon and have a trusted administrator
record ownership in the offline database. For example, for user `sam` and
directory `/DATA/Backups/sam-phone` on Linux, use SQLite on a verified
working copy of `/var/lib/featheros/feather.db` first.

```sql
INSERT INTO settings(key, value)
SELECT 'sync_owner:sam-phone', CAST(id AS TEXT) FROM users WHERE username='sam'
ON CONFLICT(key) DO NOTHING;
SELECT u.username FROM settings s JOIN users u ON s.value=CAST(u.id AS TEXT)
WHERE s.key='sync_owner:sam-phone';
```

Confirm the query returns exactly the intended owner. Stop on any mismatch.
Repeat on the offline live database, restart and check sync and restore.
Use the directory name as stored, lowercased on Windows. Use a fresh device
name if ownership cannot be verified. A new directory is assigned to the
first authorized syncing account.

## Lost phones

Mark a missing phone lost before pairing a replacement. While lost, its
credential can check device status and acknowledge a wipe. Revocation or
wipe acknowledgement ends that access. A device that stays offline cannot
confirm a wipe. Revoke it directly if no acknowledgement is needed.
Sign in on the replacement with the same account and issue a fresh token.
Check that the old token and its temporary media links fail after restart.
Refresh temporary media links issued before v0.5 through the signed-in client.

## Exports and qualification

Support diagnostics omit raw logs, private paths and credential-bearing
fields. Review a bundle before sharing it. An encrypted recovery inventory
is private household material. It includes source paths, share permissions,
repository key identifiers and selected settings. Remote targets with
embedded credentials or query strings are redacted, and sensitive proxy
upstreams are omitted. Keep those details and the repository passwords
separately as described in [Recovery](RECOVERY.md).

The [compatibility workflow](../.github/workflows/compatibility.yml) runs
on pull requests. It exercises a populated v0.4 database with real Linux
daemons, privileged agents and restic, plus current and previous companion
clients. Use only disposable runners for the privileged fixtures. See
[Release qualification](RELEASE.md) for trust and rollback procedures.
