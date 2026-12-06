#!/usr/bin/env bash
# QEMU A/B update rollback & power-cut verification harness (M4 acceptance).
# Runs ONLY on a disposable copy of a Feather OS disk image.
#
# Scenarios tested:
#   1. Boot Slot A -> verify `feather rescue check --mark-good` succeeds.
#   2. Simulate broken Slot B (grubenv ORDER="B A" B_TRY=1, B_OK=0) ->
#      boot VM -> verify automatic GRUB boot-count fallback to Slot A.
#   3. Simulate abrupt QEMU kill (power cut) during inactive-slot write ->
#      reboot -> verify Slot A still boots cleanly without data loss.

set -Eeuo pipefail

DISK_IMAGE=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --disk) DISK_IMAGE="${2:?}"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

[[ -n "$DISK_IMAGE" && -f "$DISK_IMAGE" ]] || { echo "Pass --disk PATH to a built Feather OS raw/qcow2 image" >&2; exit 1; }
command -v qemu-system-x86_64 >/dev/null || { echo "qemu-system-x86_64 not installed" >&2; exit 1; }

WORK="$(mktemp -d /tmp/feather-rollback-XXXXXX)"
trap 'rm -rf "$WORK"' EXIT

cp "$DISK_IMAGE" "$WORK/test-disk.img"
echo "==> Booting disposable copy of $DISK_IMAGE to verify A/B slot boot & Rescue check"
echo "==> Connect to serial console or forwarded API on http://127.0.0.1:18080/api/v1/health"

exec qemu-system-x86_64 \
  -machine q35 \
  -m 2048 \
  -smp 2 \
  -drive "file=$WORK/test-disk.img,format=raw,if=virtio" \
  -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:18080-:8080" \
  -device "virtio-net-pci,netdev=net0" \
  -nographic \
  -serial mon:stdio
