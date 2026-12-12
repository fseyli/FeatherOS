#!/usr/bin/env bash
# One-command Feather OS install on an existing Debian 13 (Trixie) machine:
#
#   curl -fsSL https://raw.githubusercontent.com/fseyli/FeatherOS/main/os-builder/get-feather.sh | sudo bash
#
# Downloads the latest release, checks its SHA-256, and runs install.sh
# (Docker, ZFS, Samba, the /DATA layout and the Feather services).
# Pass a version to pin one:  ... | sudo bash -s -- v0.2.0
set -Eeuo pipefail

REPO="${FEATHER_REPO:-fseyli/FeatherOS}"
VERSION="${1:-latest}"
ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"

say() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mxx\033[0m %s\n' "$*" >&2; exit 1; }

[[ $EUID -eq 0 ]] || die "run as root: curl -fsSL … | sudo bash"
grep -q 'VERSION_CODENAME=trixie' /etc/os-release 2>/dev/null || die "Feather OS needs Debian 13 (trixie). For a new machine, use the installer USB from the Releases page instead."
[[ "$ARCH" == "amd64" ]] || die "only amd64 (x86-64) is built today; your machine is $ARCH"
command -v curl >/dev/null || { apt-get update && apt-get install -y curl ca-certificates; }

if [[ "$VERSION" == "latest" ]]; then
  VERSION="$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" | sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' | head -1)"
  [[ -n "$VERSION" ]] || die "couldn't find the latest release of $REPO"
fi
BASE="${FEATHER_RELEASE_BASE:-https://github.com/$REPO/releases/download/$VERSION}"
NAME="feather-os-v${VERSION#v}-linux-${ARCH}.tar.gz"
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

say "downloading Feather OS $VERSION"
curl -fSL --progress-bar -o "$WORK/$NAME" "$BASE/$NAME"
curl -fsSL -o "$WORK/SHA256SUMS.txt" "$BASE/SHA256SUMS.txt"
( cd "$WORK" && grep " $NAME\$" SHA256SUMS.txt | sha256sum -c - ) || die "checksum mismatch: the download is damaged"

say "getting the installer"
if [[ $VERSION == v0.1.0 ]]; then
  # Legacy releases did not bundle the provisioner.
  curl -fsSL -o "$WORK/src.tar.gz" "https://github.com/$REPO/archive/refs/tags/$VERSION.tar.gz"
  mkdir "$WORK/src"
  tar -xzf "$WORK/src.tar.gz" --strip-components=1 -C "$WORK/src"
else
  curl -fsSL -o "$WORK/feather-install.tar.gz" "$BASE/feather-install.tar.gz"
  ( cd "$WORK" && grep -F '  feather-install.tar.gz' SHA256SUMS.txt | sha256sum -c - ) || die "installer checksum mismatch"
  mkdir "$WORK/src"
  tar -xzf "$WORK/feather-install.tar.gz" -C "$WORK/src"
fi
SRC="$WORK/src"
mkdir -p "$WORK/bin"
tar -xzf "$WORK/$NAME" -C "$WORK/bin"

say "installing (this takes a few minutes)"
bash "$SRC/os-builder/install.sh" --binary "$WORK/bin/feather-daemon"

IP="$(hostname -I | awk '{print $1}')"
say "done. Open http://$IP:8080 from a computer on the same network to create your account."
