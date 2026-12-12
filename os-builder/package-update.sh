#!/usr/bin/env bash
# Package Feather OS release binaries (feather-daemon with embedded Web UI,
# feather-agent, and feather CLI) into a cloud OTA update archive + SHA256SUMS.txt
# + manifest.json suitable for GitHub Releases, Cloudflare R2, or direct UI upload.
set -euo pipefail

VERSION=""
CHANNEL="stable"
ARCH="$(uname -m)"
BIN_DIR="backend/target/release"
OUT_DIR="dist-release"
BASE_URL=""
NOTES=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version) VERSION="$2"; shift 2 ;;
    --channel) CHANNEL="$2"; shift 2 ;;
    --arch) ARCH="$2"; shift 2 ;;
    --bin-dir) BIN_DIR="$2"; shift 2 ;;
    --out-dir) OUT_DIR="$2"; shift 2 ;;
    --base-url) BASE_URL="${2%/}"; shift 2 ;;
    --notes) NOTES="$2"; shift 2 ;;
    *) echo "Unknown flag: $1" >&2; exit 2 ;;
  esac
done

case "$ARCH" in
  x86_64|amd64) ARCH="amd64" ;;
  aarch64|arm64) ARCH="arm64" ;;
esac

if [[ -z "$VERSION" ]]; then
  if [[ -x "$BIN_DIR/feather-daemon" ]]; then
    VERSION="$("$BIN_DIR/feather-daemon" --version | awk '{print $NF}')"
  else
    VERSION="$(grep -m1 '^version = ' backend/Cargo.toml | sed -E 's/.*"([^"]+)".*/\1/')"
  fi
fi
VERSION="${VERSION#v}"

for bin in feather-daemon feather-agent feather; do
  [[ -x "$BIN_DIR/$bin" ]] || { echo "Missing executable: $BIN_DIR/$bin" >&2; exit 1; }
done

mkdir -p "$OUT_DIR"
ARCHIVE_NAME="feather-os-v${VERSION}-linux-${ARCH}.tar.gz"
ARCHIVE_PATH="${OUT_DIR}/${ARCHIVE_NAME}"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
install -m 0755 "$BIN_DIR/feather-daemon" "$STAGE/feather-daemon"
install -m 0755 "$BIN_DIR/feather-agent"  "$STAGE/feather-agent"
install -m 0755 "$BIN_DIR/feather"        "$STAGE/feather"

python3 "$(dirname "$0")/signing.py" payload "$STAGE" "${FEATHER_SIGNING_KEY:?Set FEATHER_SIGNING_KEY to the external Ed25519 private key path}" "$VERSION" "$ARCH"
tar -C "$STAGE" -czf "$ARCHIVE_PATH" feather-daemon feather-agent feather release.json release.json.sig

SHA256="$(sha256sum "$ARCHIVE_PATH" | awk '{print $1}')"
SIZE="$(stat -c%s "$ARCHIVE_PATH" 2>/dev/null || stat -f%z "$ARCHIVE_PATH")"
PUBLISHED_AT="$(date -u +"%Y-%m-%dT%H:%M:%SZ")"
ASSET_URL="${BASE_URL:+${BASE_URL}/${ARCHIVE_NAME}}"
[[ -z "$ASSET_URL" ]] && ASSET_URL="https://example.com/feather/${ARCHIVE_NAME}"

printf "%s  %s\n" "$SHA256" "$ARCHIVE_NAME" > "${OUT_DIR}/SHA256SUMS.txt"

python3 - "$VERSION" "$CHANNEL" "$ARCH" "$ARCHIVE_NAME" "$ASSET_URL" "$SHA256" "$SIZE" "$PUBLISHED_AT" "$NOTES" "${OUT_DIR}/manifest.json" <<'PY'
import json, sys
ver, chan, arch, name, url, sha, size, pub, notes, out = sys.argv[1:]
entry = {
    "version": ver,
    "channel": chan,
    "publishedAt": pub,
    "notes": notes or f"Feather OS v{ver} ({chan})",
    "assets": {
        arch: {
            "name": name,
            "url": url,
            "sha256": sha,
            "size": int(size),
        }
    },
}
with open(out, "w") as f:
    json.dump({chan: entry}, f, indent=2)
    f.write("\n")
PY

echo "Packaged: $ARCHIVE_PATH (${SIZE} bytes)"
echo "SHA-256:  $SHA256"
echo "Manifest: ${OUT_DIR}/manifest.json"
