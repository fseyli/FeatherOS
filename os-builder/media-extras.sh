#!/usr/bin/env bash
# Media engine extras for Feather Gallery, Movies and Music.
#
#   - libvips-tools: fast previews for HEIC, AVIF, TIFF and camera RAW photos
#   - VA-API drivers: hardware video encoding on Intel and AMD graphics
#   - GeoNames gazetteer (CC BY 4.0, https://www.geonames.org): offline place
#     names for geotagged photos. Coordinates never leave the server.
#
# Safe to run again. Every step is optional: when one fails (for example
# without internet access) the media engine keeps working without it and
# Settings → Media engine shows what is missing.
#
# Usage (as root): bash media-extras.sh [--no-packages] [--no-geonames]
set -uo pipefail

GEONAMES_DIR="${GEONAMES_DIR:-/usr/share/feather/geonames}"
GEONAMES_URL="${GEONAMES_URL:-https://download.geonames.org/export/dump}"
WITH_PACKAGES=1
WITH_GEONAMES=1
for arg in "$@"; do
  case "$arg" in
    --no-packages) WITH_PACKAGES=0 ;;
    --no-geonames) WITH_GEONAMES=0 ;;
  esac
done

log() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*" >&2; }

[[ $EUID -eq 0 ]] || { warn "run as root"; exit 1; }

unzip_one() {
  if command -v unzip >/dev/null; then unzip -o -q "$1" "$2" -d "$3"
  elif command -v python3 >/dev/null; then python3 -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extract(sys.argv[2], sys.argv[3])' "$1" "$2" "$3"
  elif command -v bsdtar >/dev/null; then bsdtar -xf "$1" -C "$3" "$2"
  else return 1
  fi
}

if [[ $WITH_PACKAGES -eq 1 ]]; then
  log "installing media packages (libvips, VA-API drivers)"
  packages=(libvips-tools mesa-va-drivers vainfo unzip)
  # Intel drivers exist only on x86.
  if [[ "$(dpkg --print-architecture)" == "amd64" ]]; then
    packages+=(intel-media-va-driver i965-va-driver)
  fi
  if ! DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${packages[@]}"; then
    apt-get update -qq || true
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "${packages[@]}" \
      || warn "could not install ${packages[*]}; HEIC/RAW previews and hardware encoding stay off"
  fi
fi

# The web service needs the GPU render node for hardware encoding.
if id feather >/dev/null 2>&1; then
  for group in render video; do
    getent group "$group" >/dev/null && usermod -aG "$group" feather
  done
fi

if [[ $WITH_GEONAMES -eq 1 ]]; then
  log "installing the offline GeoNames place list into $GEONAMES_DIR"
  tmp="$(mktemp -d)"
  if curl -fsSL --retry 2 -m 300 -o "$tmp/cities1000.zip" "$GEONAMES_URL/cities1000.zip" \
    && curl -fsSL --retry 2 -m 60 -o "$tmp/admin1CodesASCII.txt" "$GEONAMES_URL/admin1CodesASCII.txt" \
    && curl -fsSL --retry 2 -m 60 -o "$tmp/countryInfo.txt" "$GEONAMES_URL/countryInfo.txt" \
    && unzip_one "$tmp/cities1000.zip" cities1000.txt "$tmp" \
    && [[ $(wc -l < "$tmp/cities1000.txt") -gt 100000 ]]; then
    install -d -m 0755 "$GEONAMES_DIR"
    install -m 0644 "$tmp/cities1000.txt" "$tmp/admin1CodesASCII.txt" "$tmp/countryInfo.txt" "$GEONAMES_DIR/"
    cat > "$GEONAMES_DIR/README" <<'EOF'
Place names for Feather Gallery come from GeoNames (https://www.geonames.org),
licensed under Creative Commons Attribution 4.0 (CC BY 4.0).
Files: cities1000.txt, admin1CodesASCII.txt, countryInfo.txt.
EOF
    log "GeoNames installed ($(wc -l < "$GEONAMES_DIR/cities1000.txt") places)"
  else
    warn "could not download GeoNames; photos keep coordinates without place names"
  fi
  rm -rf "$tmp"
fi
