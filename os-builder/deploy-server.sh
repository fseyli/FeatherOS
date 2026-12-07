#!/usr/bin/env bash
# Update Feather OS on this server from a source package built on the dev PC.
#
# Usage (on the server, as root):
#   sudo bash /tmp/deploy-server.sh /tmp/feather-server-src.tar.gz
#
# The package holds backend/ (no target/), frontend/dist and os-builder/.
# Steps:
#   1. unpack it over the server's build tree (the warm cargo cache is kept)
#   2. cargo build --release --workspace (feather-daemon, feather-agent, feather)
#   3. keep the running binaries as a rollback copy
#   4. install the new binaries, restart feather-agent then featheros
#   5. check /api/v1/health for 40 s; if it fails, put the old binaries back
# Database migrations run automatically when feather-daemon starts. Config,
# data, apps and /DATA are not touched.
set -Eeuo pipefail

ARCHIVE="${1:-/tmp/feather-server-src.tar.gz}"
SRC="${FEATHER_SRC:-/home/feather/feather-src}"
CARGO="${CARGO:-/home/feather/.cargo/bin/cargo}"
ROLLBACK_DIR=/var/lib/featheros/updates/rollback-server
BINS=(feather-daemon feather-agent feather)

log() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mxx\033[0m %s\n' "$*" >&2; exit 1; }

[[ $EUID -eq 0 ]] || die "run as root: sudo bash $0 $ARCHIVE"
[[ -f "$ARCHIVE" ]] || die "package not found: $ARCHIVE"
[[ -x "$CARGO" ]] || die "cargo not found at $CARGO"
install -d -o feather -g feather "$SRC"

log "unpacking the source into $SRC"
tmp="$(mktemp -d)"
tar -xzf "$ARCHIVE" -C "$tmp"
[[ -f "$tmp/backend/Cargo.toml" && -f "$tmp/frontend/dist/index.html" ]] || die "package is missing backend/ or frontend/dist"
# Replace sources but keep backend/target (the build cache).
for d in backend/src backend/crates backend/migrations; do
  rm -rf "${SRC:?}/$d"
done
mkdir -p "$SRC/backend" "$SRC/frontend"
cp -a "$tmp/backend/." "$SRC/backend/"
rm -rf "$SRC/frontend/dist"
cp -a "$tmp/frontend/dist" "$SRC/frontend/dist"
[[ -d "$tmp/os-builder" ]] && { rm -rf "$SRC/os-builder"; cp -a "$tmp/os-builder" "$SRC/os-builder"; }
rm -rf "$tmp"
chown -R feather:feather "$SRC"
touch "$SRC/backend/src/assets.rs"

log "building (incremental; the first build after a big change can take a few minutes)"
sudo -u feather env CARGO_HOME=/home/feather/.cargo RUSTUP_HOME=/home/feather/.rustup \
  "$CARGO" build --release --workspace --manifest-path "$SRC/backend/Cargo.toml"
for b in "${BINS[@]}"; do
  [[ -x "$SRC/backend/target/release/$b" ]] || die "build did not produce $b"
done
"$SRC/backend/target/release/feather-daemon" --version >/dev/null || die "the new feather-daemon does not run"

# Media engine extras (libvips, VA-API drivers, GeoNames). Optional: a failure only warns.
if [[ -f "$SRC/os-builder/media-extras.sh" && ! -f /usr/share/feather/geonames/cities1000.txt ]]; then
  log "installing media engine extras"
  bash "$SRC/os-builder/media-extras.sh" || true
fi
install -d /etc/systemd/system/featheros.service.d
cat > /etc/systemd/system/featheros.service.d/media.conf <<'UNIT'
[Service]
# GPU render node for hardware video encoding (Gallery, Movies).
SupplementaryGroups=render video
UNIT

# Remote access (Tailscale Funnel on :8443) listens on the Tailscale address,
# port 8443. Feather listens on every address, port 8443, and Linux only allows
# that when Feather starts first. So around every Feather start: switch the
# Funnel off (remembering that it was on), start Feather, then switch it back.
install -D -m 0755 "$SRC/os-builder/funnel-guard.sh" /usr/local/lib/feather/funnel-guard.sh
cat > /etc/systemd/system/featheros.service.d/remote-access.conf <<'UNIT'
[Service]
# Keep Tailscale Funnel (:8443) from taking Feather's port during restarts.
ExecStartPre=+-/usr/local/lib/feather/funnel-guard.sh pre
ExecStartPost=+-/usr/local/lib/feather/funnel-guard.sh post
UNIT
systemctl daemon-reload

# Keep logs across restarts ("Why did my server restart?").
if [[ ! -f /etc/systemd/journald.conf.d/feather.conf ]]; then
  install -d -m 2755 -g systemd-journal /var/log/journal 2>/dev/null || install -d -m 2755 /var/log/journal
  install -d /etc/systemd/journald.conf.d
  printf '[Journal]
Storage=persistent
SystemMaxUse=500M
' > /etc/systemd/journald.conf.d/feather.conf
  systemctl restart systemd-journald || true
fi

log "keeping the current binaries for rollback in $ROLLBACK_DIR"
install -d -m 0700 "$ROLLBACK_DIR"
for b in "${BINS[@]}"; do
  [[ -f "/usr/local/bin/$b" ]] && cp -p "/usr/local/bin/$b" "$ROLLBACK_DIR/$b"
done

log "installing"
for b in "${BINS[@]}"; do
  install -m 0755 "$SRC/backend/target/release/$b" "/usr/local/bin/$b.new"
  mv -f "/usr/local/bin/$b.new" "/usr/local/bin/$b"
done
systemctl restart feather-agent.service
systemctl restart featheros.service

log "checking health"
for _ in $(seq 1 40); do
  if curl -fsS -m 2 http://127.0.0.1:8080/api/v1/health >/dev/null 2>&1; then
    # Still up a few seconds later? (A crash right after start can answer once.)
    sleep 8
    if ! systemctl is-active --quiet featheros.service || ! curl -fsS -m 2 http://127.0.0.1:8080/api/v1/health >/dev/null 2>&1; then
      sleep 1
      continue
    fi
    log "done: $(/usr/local/bin/feather-daemon --version)"
    log "open http://$(hostname -I | awk '{print $1}'):8080 and hard-refresh (Ctrl+F5)"
    exit 0
  fi
  sleep 1
done

printf '\033[1;31mxx\033[0m health check failed; restoring the previous binaries\n' >&2
for b in "${BINS[@]}"; do
  [[ -f "$ROLLBACK_DIR/$b" ]] && install -m 0755 "$ROLLBACK_DIR/$b" "/usr/local/bin/$b"
done
systemctl restart feather-agent.service
systemctl restart featheros.service
journalctl -u featheros.service -n 30 --no-pager || true
exit 1
