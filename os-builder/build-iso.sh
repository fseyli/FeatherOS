#!/usr/bin/env bash
# Build the Feather OS installer ISO with Debian live-build.
#
# Run on a Debian 13 (trixie) machine or VM, as root:
#
#   sudo apt-get install live-build curl
#   sudo ./build-iso.sh --binary ../backend/target/release/feather-daemon
#
# Output: dist/feather-os-<version>-amd64.iso (+ .sha256). Write it to a USB
# stick (e.g. with balenaEtcher or `dd`), boot the target PC from it and choose
# "Install Feather OS". The Debian installer asks for the disk, a user and a
# password; everything else is preconfigured. After the reboot the console
# shows the address of the web desktop.

set -Eeuo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
VERSION="0.5.0"
ARCH="amd64"
BINARY=""
WORK_DIR="$SCRIPT_DIR/build"
OUT_DIR="$SCRIPT_DIR/dist"
WITH_TAILSCALE=1

log()  { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
die()  { printf '\033[1;31mxx\033[0m %s\n' "$*" >&2; exit 1; }
trap 'die "failed at line $LINENO: $BASH_COMMAND"' ERR

while [[ $# -gt 0 ]]; do
  case "$1" in
    --binary) BINARY="${2:?}"; shift 2 ;;
    --work-dir) WORK_DIR="${2:?}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?}"; shift 2 ;;
    --no-tailscale) WITH_TAILSCALE=0; shift ;;
    -h|--help) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option: $1" ;;
  esac
done

[[ $EUID -eq 0 ]] || die "live-build needs root: sudo $0 $*"
command -v lb >/dev/null || die "live-build is not installed (apt-get install live-build)"
command -v curl >/dev/null || die "curl is not installed"
[[ -n "$BINARY" ]] || BINARY="$SCRIPT_DIR/../backend/target/release/feather-daemon"
[[ -x "$BINARY" ]] || die "feather-daemon binary not found at $BINARY (cargo build --release --workspace in backend/)"
BINARY="$(realpath "$BINARY")"
file "$BINARY" 2>/dev/null | grep -q 'x86-64' || log "note: make sure $BINARY is built for x86-64 Linux"

log "preparing $WORK_DIR"
rm -rf "$WORK_DIR"
mkdir -p "$WORK_DIR" "$OUT_DIR"
cd "$WORK_DIR"

lb config \
  --mode debian \
  --distribution trixie \
  --architectures "$ARCH" \
  --archive-areas "main contrib non-free-firmware" \
  --binary-images iso-hybrid \
  --bootloaders "grub-efi syslinux" \
  --debian-installer live \
  --debian-installer-gui false \
  --debian-installer-distribution trixie \
  --linux-packages "linux-image linux-headers" \
  --debootstrap-options "--include=ca-certificates" \
  --iso-application "Feather OS" \
  --iso-publisher "Feather OS" \
  --iso-volume "FEATHER_OS_${VERSION//./_}" \
  --image-name "feather-os-$VERSION" \
  --bootappend-live "boot=live components quiet splash hostname=feather" \
  --memtest none \
  --apt-recommends false \
  --security true \
  --updates true

# --- Packages ---------------------------------------------------------------

cat > config/package-lists/feather.list.chroot <<'EOF'
# Base system
sudo
openssh-server
ca-certificates
curl
gnupg
util-linux
iproute2
parted
avahi-daemon
acl
systemd-resolved
firmware-linux-free
firmware-realtek
firmware-misc-nonfree
# Storage
zfs-dkms
zfsutils-linux
smartmontools
restic
nftables
nut-client
openssl
rsync
python3
qemu-guest-agent
# Sharing, media, networking
samba
smbclient
nfs-kernel-server
ffmpeg
libvips-tools
mesa-va-drivers
unzip
caddy
wireguard-tools
# Containers (from the Docker repository)
docker-ce
docker-ce-cli
containerd.io
docker-buildx-plugin
docker-compose-plugin
EOF
[[ $WITH_TAILSCALE -eq 1 ]] && echo "tailscale" >> config/package-lists/feather.list.chroot

# The installer itself needs these to install the live system to disk.
cat > config/package-lists/installer.list.binary <<'EOF'
grub-efi-amd64
grub-pc-bin
EOF

# --- Third-party repositories (Docker, Tailscale) ----------------------------

log "fetching repository keys"
curl -fsSL https://download.docker.com/linux/debian/gpg -o config/archives/docker.key.chroot
cp config/archives/docker.key.chroot config/archives/docker.key.binary
echo "deb [arch=$ARCH] https://download.docker.com/linux/debian trixie stable" > config/archives/docker.list.chroot
cp config/archives/docker.list.chroot config/archives/docker.list.binary
if [[ $WITH_TAILSCALE -eq 1 ]]; then
  curl -fsSL https://pkgs.tailscale.com/stable/debian/trixie.noarmor.gpg -o config/archives/tailscale.key.chroot
  cp config/archives/tailscale.key.chroot config/archives/tailscale.key.binary
  echo "deb https://pkgs.tailscale.com/stable/debian trixie main" > config/archives/tailscale.list.chroot
  cp config/archives/tailscale.list.chroot config/archives/tailscale.list.binary
fi

# --- Feather files -------------------------------------------------------------

log "adding Feather OS"
INC=config/includes.chroot
if [[ -n "${FEATHER_RELEASE_PUBLIC_KEY:-}" ]]; then
  install -D -m 0644 "$FEATHER_RELEASE_PUBLIC_KEY" "$INC/etc/feather-release-keys/release.pem"
fi
install -D -m 0755 "$BINARY" "$INC/usr/local/bin/feather-daemon"
for extra in feather-agent feather; do
  [[ -x "$(dirname "$BINARY")/$extra" ]] || die "$extra not found next to $BINARY (cargo build --release --workspace)"
  install -D -m 0755 "$(dirname "$BINARY")/$extra" "$INC/usr/local/bin/$extra"
done
install -D -m 0644 "$SCRIPT_DIR/feather-agent.service" "$INC/usr/local/lib/feather/feather-agent.service"
install -D -m 0755 "$SCRIPT_DIR/install.sh" "$INC/usr/local/lib/feather/install.sh"
install -D -m 0644 "$SCRIPT_DIR/featheros.service" "$INC/usr/local/lib/feather/featheros.service"
install -D -m 0644 "$SCRIPT_DIR/config.example.toml" "$INC/usr/local/lib/feather/config.example.toml"
install -D -m 0755 "$SCRIPT_DIR/funnel-guard.sh" "$INC/usr/local/lib/feather/funnel-guard.sh"
install -D -m 0755 "$SCRIPT_DIR/media-extras.sh" "$INC/usr/local/lib/feather/media-extras.sh"
install -D -m 0644 "$SCRIPT_DIR/avahi-feather.service" "$INC/usr/local/lib/feather/avahi-feather.service"
install -D -m 0644 /dev/stdin "$INC/etc/hostname" <<< "feather"

install -D -m 0755 "$SCRIPT_DIR/live/9000-feather.hook.chroot" config/hooks/normal/9000-feather.hook.chroot

# --- Installer -------------------------------------------------------------------

install -D -m 0644 "$SCRIPT_DIR/live/preseed.cfg" config/includes.installer/preseed.cfg
# Splash text shown by the boot menu.
install -D -m 0644 /dev/stdin config/includes.binary/isolinux/splash.txt <<EOF
Feather OS $VERSION — choose "Install" to put Feather OS on this computer.
EOF

# --- Build -----------------------------------------------------------------------

log "building the image (this takes 15-40 minutes and needs ~15 GB free)"
lb build 2>&1 | tee "$WORK_DIR/build.log"

iso="$(ls -1 "$WORK_DIR"/*.iso 2>/dev/null | head -n1 || true)"
[[ -n "$iso" ]] || die "no ISO was produced; see $WORK_DIR/build.log"
target="$OUT_DIR/feather-os-$VERSION-$ARCH.iso"
mv "$iso" "$target"
(cd "$OUT_DIR" && sha256sum "$(basename "$target")" > "$(basename "$target").sha256")
log "done: $target ($(du -h "$target" | cut -f1))"
