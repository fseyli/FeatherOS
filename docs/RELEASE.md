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
