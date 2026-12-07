#!/usr/bin/env bash
# Build a cryptographically signed RAUC A/B update bundle (.raucb) from the
# built Feather OS EROFS rootfs image.
#
# Signing keys MUST live outside the repository (offline or CI secrets):
#   FEATHER_RAUC_CERT=/path/to/release.cert.pem \
#   FEATHER_RAUC_KEY=/path/to/release.key.pem \
#   ./os-builder/mkosi/build-rauc-bundle.sh --version 0.2.0 --rootfs os-builder/dist/feather-system.erofs

set -Eeuo pipefail

VERSION=""
ROOTFS=""
OUT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/dist"
COMPATIBLE="feather-os-x86_64"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="${2:?}"; shift 2 ;;
    --rootfs) ROOTFS="${2:?}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:?}"; shift 2 ;;
    *) echo "Unknown arg: $1" >&2; exit 1 ;;
  esac
done

[[ -n "$VERSION" ]] || { echo "--version is required" >&2; exit 1; }
[[ -n "$ROOTFS" && -f "$ROOTFS" ]] || { echo "--rootfs PATH to EROFS image is required" >&2; exit 1; }
[[ -n "${FEATHER_RAUC_CERT:-}" && -f "$FEATHER_RAUC_CERT" ]] || { echo "Set FEATHER_RAUC_CERT to your signing certificate PEM" >&2; exit 1; }
[[ -n "${FEATHER_RAUC_KEY:-}" && -f "$FEATHER_RAUC_KEY" ]] || { echo "Set FEATHER_RAUC_KEY to your signing private key PEM" >&2; exit 1; }
command -v rauc >/dev/null || { echo "rauc is required (apt-get install rauc)" >&2; exit 1; }

WORK="$(mktemp -d /tmp/feather-rauc-XXXXXX)"
trap 'rm -rf "$WORK"' EXIT

mkdir -p "$WORK/bundle" "$OUT_DIR"
# RAUC picks the write method from the extension; .img is copied raw (the slot is EROFS).
cp "$ROOTFS" "$WORK/bundle/rootfs.img"

install -m755 "$(dirname "$0")/slot-hook" "$WORK/bundle/slot-hook"
cat > "$WORK/bundle/manifest.raucm" <<EOF
[update]
compatible=$COMPATIBLE
version=$VERSION
description=Feather OS $VERSION transactional A/B system image

[bundle]
format=verity

[hooks]
filename=slot-hook

[image.rootfs]
filename=rootfs.img
hooks=post-install
EOF

OUT_BUNDLE="$OUT_DIR/feather-os-${VERSION}-amd64.raucb"
rauc bundle \
  --cert="$FEATHER_RAUC_CERT" \
  --key="$FEATHER_RAUC_KEY" \
  "$WORK/bundle" \
  "$OUT_BUNDLE"

SHA="$(sha256sum "$OUT_BUNDLE" | awk '{print $1}')"
SIZE="$(stat -c%s "$OUT_BUNDLE")"
cat > "$OUT_DIR/release-index.json" <<EOF
{
  "compatible": "$COMPATIBLE",
  "channel": "stable",
  "version": "$VERSION",
  "bundle": "$(basename "$OUT_BUNDLE")",
  "sha256": "$SHA",
  "sizeBytes": $SIZE
}
EOF
echo "==> Signed RAUC bundle ready: $OUT_BUNDLE (sha256: $SHA)"
