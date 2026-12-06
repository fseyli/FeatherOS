#!/usr/bin/env bash
# QEMU/KVM automated verification harness for Feather OS images & Installer.
# Runs ONLY against disposable virtual disks created in a temporary directory.
#
# Usage:
#   ./os-builder/tests/qemu-test.sh --image os-builder/dist/feather-installer_0.1.0.raw [--uefi|--bios|--secure-boot] [--headless]
#
# Requirements on Linux host:
#   qemu-system-x86_64, ovmf (for --uefi/--secure-boot), swtpm (for --secure-boot), curl

set -Eeuo pipefail

IMAGE=""
MODE="uefi"
HEADLESS=1
RAM_MB=4096
CPUS=2
PORT_FWD=18088

while [[ $# -gt 0 ]]; do
  case "$1" in
    --image) IMAGE="${2:?}"; shift 2 ;;
    --uefi) MODE="uefi"; shift ;;
    --bios) MODE="bios"; shift ;;
    --secure-boot) MODE="secure-boot"; shift ;;
    --gui) HEADLESS=0; shift ;;
    --headless) HEADLESS=1; shift ;;
    --port) PORT_FWD="${2:?}"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

[[ -n "$IMAGE" && -f "$IMAGE" ]] || { echo "Pass --image PATH to a built Feather image" >&2; exit 1; }
command -v qemu-system-x86_64 >/dev/null || { echo "qemu-system-x86_64 not installed" >&2; exit 1; }

WORK="$(mktemp -d /tmp/feather-qemu-XXXXXX)"
SWTPM_PID=""
cleanup() {
  [[ -n "$SWTPM_PID" ]] && kill "$SWTPM_PID" 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT

# Disposable virtual disks with deterministic serials (1 system SSD + 2 spare data HDDs)
qemu-img create -f qcow2 "$WORK/sys.qcow2" 32G >/dev/null
qemu-img create -f qcow2 "$WORK/data1.qcow2" 20G >/dev/null
qemu-img create -f qcow2 "$WORK/data2.qcow2" 20G >/dev/null

ARGS=(
  -machine q35
  -m "$RAM_MB"
  -smp "$CPUS"
  -drive "file=$IMAGE,format=raw,if=none,id=installer,readonly=on"
  -device "usb-ehci,id=ehci"
  -device "usb-storage,bus=ehci.0,drive=installer,serial=FEATHERUSB01"
  -drive "file=$WORK/sys.qcow2,format=qcow2,if=none,id=sysdisk"
  -device "virtio-blk-pci,drive=sysdisk,serial=FEATHERSYS01"
  -drive "file=$WORK/data1.qcow2,format=qcow2,if=none,id=data1"
  -device "virtio-blk-pci,drive=data1,serial=FEATHERDAT01"
  -drive "file=$WORK/data2.qcow2,format=qcow2,if=none,id=data2"
  -device "virtio-blk-pci,drive=data2,serial=FEATHERDAT02"
  -netdev "user,id=net0,hostfwd=tcp:127.0.0.1:${PORT_FWD}-:8088"
  -device "virtio-net-pci,netdev=net0"
)

if [[ -e /dev/kvm ]]; then
  ARGS+=(-enable-kvm -cpu host)
else
  ARGS+=(-cpu max)
fi

if [[ "$MODE" == "uefi" ]]; then
  OVMF_CODE="/usr/share/OVMF/OVMF_CODE_4M.fd"
  OVMF_VARS="/usr/share/OVMF/OVMF_VARS_4M.fd"
  cp "$OVMF_VARS" "$WORK/vars.fd"
  ARGS+=(
    -drive "if=pflash,format=raw,readonly=on,file=$OVMF_CODE"
    -drive "if=pflash,format=raw,file=$WORK/vars.fd"
  )
elif [[ "$MODE" == "secure-boot" ]]; then
  OVMF_CODE="/usr/share/OVMF/OVMF_CODE_4M.ms.fd"
  OVMF_VARS="/usr/share/OVMF/OVMF_VARS_4M.ms.fd"
  cp "$OVMF_VARS" "$WORK/vars.fd"
  mkdir -p "$WORK/tpm"
  swtpm socket --tpmstate "dir=$WORK/tpm" --ctrl "type=unixio,path=$WORK/tpm/sock" --tpm2 &
  SWTPM_PID=$!
  sleep 1
  ARGS+=(
    -drive "if=pflash,format=raw,readonly=on,file=$OVMF_CODE"
    -drive "if=pflash,format=raw,file=$WORK/vars.fd"
    -chardev "socket,id=chrtpm,path=$WORK/tpm/sock"
    -tpmdev "emulator,id=tpm0,chardev=chrtpm"
    -device "tpm-tis,tpmdev=tpm0"
  )
fi

if [[ $HEADLESS -eq 1 ]]; then
  ARGS+=(-nographic -serial mon:stdio)
fi

echo "==> Starting QEMU ($MODE) with installer API forwarded to http://127.0.0.1:${PORT_FWD}"
echo "==> Disposable disks: FEATHERSYS01 (32G), FEATHERDAT01 (20G), FEATHERDAT02 (20G)"
exec qemu-system-x86_64 "${ARGS[@]}"
