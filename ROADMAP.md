# Feather OS roadmap

**Proposed engineering plan · December 2026**

Based on a source review of [fccaebd](https://github.com/fseyli/FeatherOS/commit/fccaebd05b0ae2f1d1e13516d31a75349e4bcb05). The milestones below describe future work. Version labels indicate sequence. They do not set release dates or report test results.

## What would make Feather the best home server OS?

A household should be able to trust years of family photos, documents and services to a spare PC. The strongest proof is a recovery exercise. Start with a blank replacement machine, a backup and the owner's saved recovery materials. Recover the files, permissions, databases and services without the original server or a vendor account. Measure what was recovered, how long it took and how much recent work was lost.

**Scope boundary.** Preserve the current UI, UX and design across the web dashboard, installer, Windows and Android. Keep screens, copy, navigation, visuals, interactions, setup steps and user workflows unchanged. Preserve existing client and API contracts. Work here covers engines, services, packaging, infrastructure, automated tests and technical documentation. Any proposal requiring a change to the user experience needs a separate decision.

## How to judge progress

Use the same fixtures and hardware profiles for every release. Record observed results alongside the build digest. The targets below are proposals. Baseline measurements are still pending.

| Household need | Evidence required for stable release |
| --- | --- |
| Trust every backup | Every file in a known test set is accounted for. Restored files match their source hashes. No failed, excluded or incomplete file is credited as successfully copied. |
| Replace a dead server | Restore a documented household dataset on a clean host, check ownership and access rules, open the restored database and read a known record. Record recovery time and the age of the newest recovered write. |
| Update without losing data | Every distributed installation path passes a clean install, reboot, upgrade and its supported rollback procedure. Interrupted updates preserve the test data. |
| Stay useful offline | With the internet disconnected for 24 hours, local sign-in, file sharing, local media playback, scheduled local backups and restores continue. Reconnection does not duplicate work. |
| Run well on a spare PC | Pass a seven-day mixed workload on a 4 GB x86-64 reference machine without an out-of-memory kill, growing backlog or lost writes. Measure idle watts, memory, disk activity and response times. |
| Keep ownership of data | Read ordinary files outside Feather and recover an encrypted backup with documented tools and owner-held materials. No Feather-hosted service is required. |

## v0.2 · Make installation, migration and releases dependable

**Release blockers**

1. **Test what ships.** The [release workflow](.github/workflows/release.yml) publishes a live-build ISO. [VM verification](.github/workflows/release-verification.yml) exercises a separate mkosi image with RAUC updates. Build each candidate once, verify the exact production artifacts in disposable guests, then promote the same digests. Keep test signing keys isolated. Verify the Debian installation script separately. Test A/B slot rollback only where the installation supports it.
2. **Publish complete releases.** Remove optional failure handling for required artifacts. Stage the release until all required builds, installation checks and checksums pass. Derive daemon, installer, update manifest and companion versions from one release tag. Use production signing for companion packages and verify that installed clients can upgrade in place.
3. **Align dependencies.** Define a package and capability matrix for the ISO, existing Debian hosts and mkosi. Check for working restic, rsync, firewall tooling, Docker Compose and storage utilities on the installed machine. The ISO's image mode skips the host package installation step.
4. **Keep migrations read-only at the source.** The [migration guide](docs/MIGRATING.md) mounts the old disk read-only, while the [import script](os-builder/migrate/feather-import.sh) creates `.feather-mapped` inside the bundle. Stage generated files on the destination. Preflight space, dependencies, collisions and missing paths before copying. Resume interrupted imports without overwriting unrelated data. Verify files, shares, ownership and volumes.
5. **Stop false backup success immediately.** Keep attempt times separate from successful completion. Record ignored paths, read failures and incomplete transfers in durable job results. A failed run must preserve the last known good point. Apply this before extending transfer support in v0.3.

**Exit test.** Force a required build to fail and verify that no release is published. Run the documented two-disk migration from a read-only source, interrupt it, resume, then compare source and destination manifests. Boot each supported installer and verify a scheduled backup and restore after restart.

## v0.3 · Prove recoverability

- **Finish large transfers.** The [Windows folder scanner](windows-client/src-tauri/src/backup_watcher.rs) skips files above 128 MiB. Reuse the [chunked sync protocol](backend/src/api/sync.rs) with bounded memory, durable offsets, source-change detection and final hash verification. Reconcile Android's local index with the server so a missing server copy can be detected. Preserve intentional deletion and exclusion rules.
- **Count independent copies.** Use completed snapshot evidence per path and repository. Deduplicate jobs sharing a destination, distinguish copies on the same physical disk and treat unknown placement conservatively. Keep transfer, repository verification and actual restore evidence separate. Use full time-window queries for the 30-day history and 35-day drill checks instead of the latest 40 runs.
- **Make application backups consistent.** The [backup service](backend/src/api/backups.rs) stores the app-aware flag but does not pass it through the execution path. Start with a tested SQLite snapshot and one supported database container. Verify restoration under concurrent writes. Never credit plain file copies as application-consistent without evidence.
- **Schedule the advertised restore drills.** Extend the [scheduler](backend/src/scheduler.rs) with durable monthly claims, maintenance windows, free-space checks, timeouts and cleanup. Verify an isolated restore against a known manifest. A sample proves only the tested paths. Rotate coverage and run periodic full recovery exercises on a separate host.
- **Survive loss of the system disk.** Inventory what the encrypted recovery bundle actually contains. Test recovery with the original machine unavailable, including repository credentials, configuration, shares, application data and keys stored separately by the owner. Keep a recoverable copy outside the server's normal write access.

**Exit test.** Include zero-byte files, files immediately below and above 128 MiB, a multi-gigabyte video, unreadable files, two jobs targeting one repository, a missing USB disk and a full destination. Interrupt transfers, restart both ends and restore to a clean host. Verify hashes, database records and access permissions.

## v0.4 · Keep the household running through failures

| Failure | Engineering work | Pass condition |
| --- | --- | --- |
| Power loss or UPS shutdown | Make job claims and writes restart-safe. Exercise abrupt power cuts and controlled shutdowns on disposable systems. | Completed writes survive. Interrupted work resumes or ends with an accurate failure record. |
| Data disk missing at boot | Check mount identity before starting dependent containers, shares and backup jobs. | No application populates an empty mount point on the system disk. Unaffected services continue. |
| Disk degradation or low space | Coordinate SMART checks, scrubs, evacuation and available capacity. Reserve space for system state. | Critical data is prioritized. Evacuation targets a different healthy device. Logs and queues stay bounded. |
| Internet, DNS or catalog outage | Isolate optional network calls, bound retries and retain usable local metadata. | Local workloads pass the offline test and delayed tasks recover once. |
| Bad application upgrade | Save the prior image digest, Compose configuration and a compatible data recovery point. Test database migration compatibility before rollback. | Restore a working service with its original records after a failed upgrade. |

## v0.5 · Protect privacy and make upgrades sustainable

- Test household separation across files, media, shares, jobs and companion devices using an explicit role and access matrix. Include revoked devices, expired shares and recovery after replacing a phone.
- Preserve the daemon and privileged agent split. Add regression tests for allowed operations, service permissions and redaction of credentials and private paths from diagnostic exports.
- Sign release metadata, verify artifacts before installation, publish checksums and a software bill of materials, and rehearse signing-key rotation. Document supported release branches and maintenance periods before stable release.
- Test upgrades from the previous supported release with populated databases, older clients and existing backups. Check the rollback path against the actual database schema. Keep a verified recovery point before incompatible migrations.
- Expand API contract coverage first for authentication, synchronization, backups, jobs and updates. Run compatibility tests for Windows and Android on pull requests.

**Exit test.** Existing clients keep working across a server upgrade. Revoked identities stay revoked after restart. A modified package is rejected before installation. Recovery and diagnostic fixtures contain no unintended secrets.

## v0.6 · Get more from modest hardware

- Establish a 4 GB spare-PC baseline, an 8 GB mini PC with integrated graphics and a multi-disk NAS. Record CPU, disks, network speed, firmware, filesystem and power measurement method for repeatable comparisons.
- Replay a photo import, local video stream, file transfer and scheduled backup together. Measure p95 local request latency, throughput, peak memory, idle power, disk wakeups and queue age. Set budgets from the first reproducible baseline and investigate regressions above 10% under identical conditions.
- Coordinate indexing, thumbnail generation, transcoding, backup verification and scrubs. Bound worker concurrency and temporary storage. Let foreground file and media traffic take priority.
- Exercise 100,000 media items and one million small files. Profile incremental rescans, duplicate detection, metadata queries and change tracking. Verify that unchanged files do not trigger repeated full-library processing.
- Compare software and hardware video processing on supported machines. Check fallback after a device becomes unavailable and clean up abandoned temporary media.

**Exit test.** Complete the seven-day workload, publish repeatable measurements and compare against the baseline. Retain correctness checks throughout performance testing.

## v0.9 to v1.0 · Earn the stable label

1. **Every pull request** runs relevant Rust, shell, migration, protocol and companion tests. Include the installer and release scripts in automated checks.
2. **Nightly builds** exercise disposable VMs with interrupted transfers, reboot, insufficient storage, missing mounts, offline operation and restore drills.
3. **Release candidates** repeat the full installation and recovery matrix on physical hardware. Track UEFI, legacy boot and Secure Boot separately. Document tested storage controllers, network adapters and firmware. Record unsupported and untested combinations explicitly.
4. **Stable release** requires the acceptance evidence above, no unresolved data-loss or false-success defects, a tested upgrade from the prior supported version and a documented bare-machine recovery exercise. Publish the results, limitations and recovery instructions alongside the exact release.

## First implementation sequence after approval

Begin with reproducible failing tests for Windows backup accounting, read-only migration and incomplete release publication. Fix each independently, then run the exact-artifact installation tests. Follow with resumable Windows transfers and the clean-host recovery exercise. Use the results to prioritize subsequent work.

This roadmap proposes future work. It does not authorize implementation or a product release.
