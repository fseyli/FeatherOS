#!/usr/bin/env bash
# Build on Debian 13 with mkosi, erofs-utils, OpenSSL and the Feather toolchain.
set -Eeuo pipefail
ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
MKOSI_DIR="$ROOT_DIR/os-builder/mkosi"
DIST_DIR="$ROOT_DIR/os-builder/dist"
: "${FEATHER_RAUC_CERT:?Set the path to the public release certificate}"
: "${FEATHER_RAUC_KEY:?Set the path to the matching external private key}"
case "${1:-}" in
  "") (cd "$ROOT_DIR/frontend" && npm ci && npm run build)
      (cd "$ROOT_DIR/backend" && cargo build --locked --release --workspace);;
  --skip-build) ;;
  *) echo "Usage: $0 [--skip-build]" >&2; exit 2;;
esac
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$DIST_DIR" "$WORK/system" "$WORK/rescue" "$WORK/installer" "$WORK/roots" "$WORK/live"
install -Dm644 "$FEATHER_RAUC_CERT" "$WORK/base/etc/rauc/feather-release.pem"
install -Dm755 "$MKOSI_DIR/state-initramfs" "$WORK/base/etc/initramfs-tools/scripts/local-bottom/feather-state"
install -Dm755 "$MKOSI_DIR/state-hook" "$WORK/base/etc/initramfs-tools/hooks/feather-state"
mkdir -p "$WORK/base/feather-state" "$WORK/base/DATA" "$WORK/base/efi"
cp "$MKOSI_DIR/mkosi.conf" "$WORK/system/mkosi.conf"
install -m755 "$MKOSI_DIR/mkosi.postinst" "$WORK/system/mkosi.postinst.chroot"
cp "$MKOSI_DIR/rescue.conf" "$WORK/rescue/mkosi.conf"
for part in system rescue; do
  mkosi -C "$WORK/$part" --format=directory --output="$part" --image-version= --bootable=no \
    --output-directory="$WORK/roots" --build-sources="$ROOT_DIR" --extra-tree="$WORK/base" --force build
  tree="$WORK/roots/$part"
  kernels=("$tree"/boot/vmlinuz-*)
  [[ ${#kernels[@]} = 1 && -f "${kernels[0]}" ]]
  version=$(basename "${kernels[0]}" | cut -c9-)
  # The extra-tree hooks must be present in the initrd, including on cached builds.
  chroot "$tree" update-initramfs -u -k "$version"
  suffix=""
  image=feather-system.erofs
  if [[ $part = rescue ]]; then suffix=-recovery; image=feather-recovery.erofs; fi
  install -m644 "${kernels[0]}" "$DIST_DIR/vmlinuz$suffix"
  install -m644 "$tree/boot/initrd.img-$version" "$DIST_DIR/initrd$suffix.img"
  mkfs.erofs -zlz4hc "$WORK/$image" "$tree"
  mv "$WORK/$image" "$DIST_DIR/$image"
done
[[ $(stat -c %s "$DIST_DIR/feather-system.erofs") -le 4294967296 ]]
[[ $(stat -c %s "$DIST_DIR/feather-recovery.erofs") -le 1610612736 ]]
payloads=(feather-system.erofs feather-recovery.erofs vmlinuz initrd.img vmlinuz-recovery initrd-recovery.img)
(cd "$DIST_DIR" && sha256sum "${payloads[@]}" > SHA256SUMS)
openssl dgst -sha256 -sign "$FEATHER_RAUC_KEY" -out "$DIST_DIR/SHA256SUMS.sig" "$DIST_DIR/SHA256SUMS"
mkdir -p "$WORK/live/etc/feather-installer" "$WORK/live/usr/share/feather-image"
openssl x509 -in "$FEATHER_RAUC_CERT" -pubkey -noout > "$WORK/live/etc/feather-installer/release.pub"
openssl dgst -sha256 -verify "$WORK/live/etc/feather-installer/release.pub" -signature "$DIST_DIR/SHA256SUMS.sig" "$DIST_DIR/SHA256SUMS"
for file in "${payloads[@]}" SHA256SUMS SHA256SUMS.sig; do install -m644 "$DIST_DIR/$file" "$WORK/live/usr/share/feather-image/"; done
profile="$MKOSI_DIR/mkosi.profiles/installer"
cp "$profile/mkosi.conf" "$WORK/installer/mkosi.conf"
install -m755 "$profile/mkosi.postinst" "$WORK/installer/mkosi.postinst.chroot"
mkosi -C "$WORK/installer" --build-sources="$ROOT_DIR" --extra-tree="$WORK/live" --force \
  --output=feather-installer --image-version= --output-directory="$DIST_DIR" build
(cd "$DIST_DIR" && sha256sum feather-installer.raw > feather-installer.raw.sha256)
