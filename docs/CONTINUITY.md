# Keeping a household running through failures

These notes cover the Linux host in v0.4. Keep an independent [recovery copy](RECOVERY.md) and its keys off the server. A local application checkpoint shares the failure domain of the machine.

## After a shutdown

The daemon records scheduled claims before dispatch and stores a terminal result before sending it to clients. Startup marks leftover running jobs interrupted and unfinished backup or replication records partial. Treat an unknown outcome as a reason to inspect the destination before retrying. A scheduled backup already claimed in the current interval waits until the next interval.

Completed upload chunks are flushed to disk. A client can query the received offset after reboot. The final rename and its directory are flushed before acknowledgement on Linux. These guarantees depend on the storage device honoring flushes. A controlled shutdown follows the normal systemd path. UPS monitoring and hardware power settings remain site specific.

## Missing storage

Install the v0.4 agent and daemon together with the matching systemd units, Python 3, util-linux and rsync. A binary-only replacement of an older unit misses the boot guard. Start with the expected disks attached. Use UUID entries for persistent local mounts under `/DATA`. The agent can identify a disk missing on first boot only if its mount is declared.

The agent records mounted filesystem identities in `/var/lib/feather-agent/mounts.json`. It checks device UUID where available, filesystem type and root, and publishes the runtime view in `/run/feather/volumes.json`. A null entry blocks dependent operations. During service startup the guard covers missing or mismatched paths with empty read-only mounts before Docker and file sharing start. This also prevents autonomous container restarts from filling the underlying system directory. A container may still start with an inaccessible read-only path.

1. Stop applications using the affected disk. Compare the recorded identity with `lsblk -f`, `findmnt` and the intended filesystem. A guard mount has source `feather-unavailable`.
2. For a temporarily absent disk, reconnect it and reboot with the original mount configuration. Confirm that the recorded path is active before restarting dependent applications.
3. For a deliberate replacement, verify the data independently. In maintenance mode with the agent and dependent services stopped, back up the private inventory, remove only the replaced path's entry, update the matching fstab UUID and reboot with the verified disk attached. Preserve the other entries.

The periodic check refreshes mount status and share exports. It does not automatically adopt a different disk. This protection covers tracked paths under `/DATA`. Hot removal while an application already has open files can still lose writes.

## Storage pressure

SMART checks run shortly after startup and every six hours. Emergency copies prioritize folders classified as irreplaceable that are already covered by enabled local or USB jobs. The target must resolve to a different physical disk with a positive SMART result and enough measured free space. Unknown placement, pool destinations and suspect disks are skipped. An evacuation saves only the selected paths and skips pruning. Check the actual backup result before removing a disk. If there is no eligible target, make a separate recovery copy immediately.

The maintenance lock coordinates scrubs with evacuation. A degraded pool or a suspect member blocks a new scrub. Space checks leave 256 MiB of headroom for uploads, catalog downloads, checkpoints and backup staging where measured. This is a preflight check. Other writers and the size of a running backup can still exhaust free space. Job history keeps up to 300 recent jobs plus active jobs. Stored output is limited to 1 MiB and 20,000 lines per job.

## Network loss

Docker API negotiation retries independently after startup. Remote catalog imports switch to a new index and file generation together after a successful scan. Failures retain the previous catalog and schedule one retry per source with exponential delays from one minute to six hours. Two workers handle up to eight due sources per pass. Bundled icons remain local. New image pulls, external artwork and remote destinations still need their networks.

## Application upgrades

Use the existing Compose update operation. A successful deployment records the Compose file and optional environment in the daemon's private state. On an older installation the first managed edit captures the previous configuration. If files were changed outside Feather before the first capture, verify the deployed configuration manually.

The update pulls images before stopping the project. It records the previous image IDs and preserves local rollback tags. The agent copies stopped data to `/var/lib/feather-agent/app-checkpoints/<stack>`. It compares metadata and contents, then checks recognized SQLite databases, including committed WAL data, with an integrity check, schema fingerprint and user version. Supported storage includes exclusive writable directories beneath `/DATA/AppData/<stack>` and project-owned local Docker volumes in the default Docker data root. External writable mounts, nested mounts and other live container users prevent automatic checkpointing. Allow space for a complete checkpoint and a staged restore. Keep unrelated writers stopped.

Compose waits up to 120 seconds for readiness. Define meaningful health checks. Without one, a running process is the available signal. If startup fails, Feather stops the candidate, verifies the staged copies against the prior database fingerprints and exchanges directories before restarting the old images. The update remains failed even when service is restored. Check the job log and verify the original records. Failed data remains alongside its original directory under `.feather-failed-*` for review. Clean it up only after verifying recovery.

Exchanges are atomic per directory. A power cut between exchanges or an incomplete restore requires inspection of all directories, the checkpoint and the saved configuration in `/var/lib/featheros/upgrade/<stack>` before restarting. Protect these files as secrets. External databases and custom migration side effects need their own verified restore plan.

## Verification

The Household continuity workflow uses disposable Linux storage, Docker and a test database. It also runs with only loopback networking, advances the daemon clock by one day, exercises local sign-in, file sharing, ranged audio delivery and a verified scheduled backup restore, then checks that catalog recovery happens once. This accelerated check leaves a full 24-hour disconnected soak and real playback on household devices for hardware qualification.

The installer verification workflow boots disposable QEMU guests, exercises controlled poweroff and cuts guest power during an inactive-slot write. It checks previously acknowledged uploads and interrupted claims after both reboots. Physical UPS behavior, drive firmware and failing SMART devices require separate hardware tests.
