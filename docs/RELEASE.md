# Release qualification

Feather OS distributes a live-build ISO, an update archive for Debian hosts,
a matching installer archive and two companion packages. The mkosi images
are qualified separately. A passing mkosi test provides no evidence about a
live-build ISO, or vice versa.

## Installation matrix

| Path | Packages and services | Acceptance check |
| --- | --- | --- |
| Live-build ISO | Docker CE, Compose plugin, restic, rsync, Python, nftables, NUT client, SMART, ZFS | Attach the exact ISO read-only. Use its Debian Installer kernel, initrd and payload with unattended answers on a disposable BIOS VM. Remove the media and boot the installed disk. |
| Existing Debian 13 amd64 | Same capabilities installed by `install.sh` | Use a checksum-verified Debian generic image with a new overlay disk. Run `get-feather.sh` against a private server containing the staged artifacts. |
| mkosi | Debian Docker and Compose, the same backup and storage tools, RAUC and the rescue image | Boot the separate test-signed image on UEFI. Check invalid media, update interruption and slot fallback. |

All paths check installed tools, daemon login, reboot, scheduled backup,
daemon restart, duplicate run prevention and the hash of a restored file.
The classic ISO harness bypasses interactive boot-menu selection. Physical
USB boot and Secure Boot remain separate hardware checks.

## Running the checks

From a clean checkout, run `python3 os-builder/tests/test_release.py` with
Python 3.11 or later. Run `os-builder/tests/migration.sh` only in the
disposable Debian container defined by the Linux CI workflow. This test
uses a read-only bind mount, real rsync, tar and a local Docker command
fixture. It checks collision refusal, interruption, retry, ownership,
content, mapped Samba paths and database dumps.

The Windows client suite runs with `cargo test --locked --lib` in
`windows-client/src-tauri` after building the web assets in `windows-client`.
Build the debug daemon and use `python os-builder/tests/companion.py` to set up
the complete temporary fixture, including the large-file test. Allow at least
6 GiB of free space for the source, receiver and temporary files.

## Rehearsal and publication

A manual **Feather OS Cloud Release** run defaults to verification only.
Use a tag such as `v0.2.0` or `v0.2.0-beta.1`. The rehearsal uses temporary
companion keys and cannot publish. The Android baseline in a rehearsal
is an earlier version number signed by the same temporary key. Production
instead tries to upgrade the APK from the latest public release. The
Windows check upgrades the previous public NSIS package in a disposable
runner directory.

For production, the checkout must be the selected version tag. Use a
trusted release commit. The workflow stamps versions in the build tree,
builds each candidate once, and seals the Linux artifacts before the
two installation jobs. It checks that the manifest, checksums and expected
assets agree after downloading them again. Publication first stages a
draft and only makes it public after every upload succeeds. If upload
fails, inspect the draft before retrying. No release is created when a
required build or test fails.

Configure signing credentials through the repository's Actions secrets.
Keep private keys and passwords out of the checkout, artifacts and logs.

| Platform | Secrets |
| --- | --- |
| Windows | `WINDOWS_PFX_BASE64`, `WINDOWS_PFX_PASSWORD` |
| Android | `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEY_ALIAS`, `ANDROID_STORE_PASSWORD`, `ANDROID_KEY_PASSWORD` |

The v0.1.0 Android package was built in debug mode. A production signer
may be incompatible with that installation. The production upgrade gate
must remain closed if the emulator rejects an in-place upgrade. A
rehearsal cannot establish signing continuity with a historical APK.

## Backup accounting

The Windows watcher stores the most recent attempt, its result and the
last successful time separately. The existing completion timestamp is
cleared before starting work and restored only on full success. Excluded
paths, read errors and failed uploads remain distinct from unchanged files.
Windows uses the resumable chunk endpoint for all file sizes. The older
single-file endpoint retains its 128 MiB limit.

See [recovery qualification](RECOVERY.md) for the test matrix, database
coverage, offline materials and replacement-host procedure.

## Pre-stable maintenance policy

The proposed maintenance window starts with the first signed v0.5 release.
This is a planning target, with no guaranteed response time.

| Line | Maintenance target |
| --- | --- |
| `main` | Development and qualification. No fixed maintenance period for individual commits. |
| `release/0.5` when cut | Security, data integrity and upgrade fixes until 90 days after the next minor release. |
| v0.4 | Upgrade and rollback compatibility baseline through 90 days after the first signed v0.5 release. No general feature backports. |
| Earlier lines and beta builds | No independent maintenance period. |

Record actual dates with the release notes and review the window before 1.0.
The v0.4 baseline is commit `bdf6c2450c171aafeb4ecee55b2516e1c62112b0`.
See [Household access](PRIVACY.md) before migrating member devices.

## Signing and verification

Use a dedicated Ed25519 key pair. Keep the private PEM outside the repository
and provide its single-line base64 encoding in the Actions secret
`FEATHER_RELEASE_KEY_B64`. Set the repository variable
`FEATHER_RELEASE_PUBLIC_KEY_B64` to the single-line base64 public PEM from a
trusted source. Production jobs check the pair. Restrict publishing and
access to the signer to trusted release tags. Local packaging takes the
private key path in `FEATHER_SIGNING_KEY`. A verification-only run uses
disposable keys and cannot establish production trust.

The Linux update contains signed `release.json` with version, architecture
and hashes of the three binaries. The agent checks this signature against
`/etc/feather-release-keys/*.pem` and verifies each binary before execution.
The release workflow also signs `manifest.json` and `SHA256SUMS.txt`. The
final signed checksum list covers the ISO, update, installer, companion
packages, public key, manifest, manifest signature and `sbom.cdx.json`.
The CycloneDX 1.5 build inventory includes Cargo and npm lockfile entries
across targets, including build and development dependencies, and explicit
Android Maven coordinates. It excludes the base OS package list and does
not resolve Android transitive dependencies.

Obtain the public key independently or confirm its SHA-256 fingerprint
through a separate trusted channel before relying on a downloaded key.
Use a clean directory with the complete release set and a separately
trusted key to verify the assets before writing any installation media.

```sh
set -e
for file in manifest.json SHA256SUMS.txt
do
  openssl pkeyutl -verify -pubin -rawin -inkey /trusted/release.pem \
    -in "$file" -sigfile "$file.sig"
done
sha256sum --check --strict SHA256SUMS.txt
```

Provision the key on older hosts before using the signed updater. For
the first transition from a legacy updater, verify the signed assets
independently before installation. Older updater code cannot enforce
the new signature check. The live-build ISO carries the release key.
RAUC uses its own image trust chain.

### Rotation rehearsal

1. Generate the next pair outside the source tree. Back up the signer securely.
2. Verify the new fingerprint independently and provision `next.pem` beside
   the current public key on each host. Check a package from each signer.
3. Switch the production signer and public pin together. Verify a newly
   signed package and confirm it reaches all hosts before retiring the old key.
4. Remove the retired public key from all trust directories. Confirm the
   old package fails and the new package still passes. Replace old installation
   media or refresh its trust directory before updates.
5. Run `python3 os-builder/tests/test_trust.py` to repeat the overlap and
   retirement checks with throwaway keys. For suspected compromise, revoke
   the affected key immediately and distribute a replacement independently.

## Database rollback

v0.4 and v0.5 share schema 27. The compatibility workflow restarts the actual
previous server against the upgraded database and verifies client identities
and backup restores. An agent-managed rollback compares SQLite schema objects
and SQLx migration history with the saved fingerprint and checks database
health. An incompatible or unreadable database blocks the binary rollback.

Before migrating a populated older schema the daemon creates and checks a
private SQLite copy in `migration-backups/schema-<old>-to-<new>-<id>.sqlite`
under the data directory. Insufficient space or a failed check stops migration.
Keep these copies confidential. They contain credentials and personal data.
Keep a separate [offline recovery set](RECOVERY.md) as well.

If rollback is blocked, isolate the host, stop both services and preserve
the current database with its WAL and SHM files. Work on a separate copy
of the matching checkpoint. Check `PRAGMA integrity_check` and the migration
history, then test the matching server on an isolated host. Restore the
verified copy with the original database ownership and permissions while
the services are stopped. Keep stale WAL and SHM files away from that copy.
Reconcile later account changes, revoke lost devices again, invalidate stale
sessions and links, and verify a backup restore before reconnecting. Retain
the saved database until recovery is confirmed.
