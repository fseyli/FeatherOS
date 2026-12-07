#!/usr/bin/env bash
# Deploy a new Feather web UI build to this server.
#
# Usage (on the server, as root):
#   sudo bash /tmp/deploy-ui.sh /tmp/feather-ui-dist.tar.gz
#
# What it does:
#   1. unpacks the built web UI (frontend/dist) into the server's source tree
#   2. rebuilds feather-daemon, which embeds the UI
#   3. keeps the running binary as a rollback copy and swaps in the new one
#   4. restarts featheros.service and checks /api/v1/health for 30 s
#   5. if the health check fails, puts the previous binary back
# Nothing else is touched: no backend source, no config, no data.
set -Eeuo pipefail

ARCHIVE="${1:-/tmp/feather-ui-dist.tar.gz}"
SRC="${FEATHER_SRC:-/home/feather/feather-src}"
CARGO="${CARGO:-/home/feather/.cargo/bin/cargo}"
BIN=/usr/local/bin/feather-daemon
ROLLBACK_DIR=/var/lib/featheros/updates/rollback-ui

log() { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
die() { printf '\033[1;31mxx\033[0m %s\n' "$*" >&2; exit 1; }

[[ $EUID -eq 0 ]] || die "run as root: sudo bash $0 $ARCHIVE"
[[ -f "$ARCHIVE" ]] || die "archive not found: $ARCHIVE"
[[ -d "$SRC/backend" && -d "$SRC/frontend" ]] || die "source tree not found at $SRC"
[[ -x "$CARGO" ]] || die "cargo not found at $CARGO"

log "unpacking the web UI into $SRC/frontend/dist"
tmp="$(mktemp -d)"
tar -xzf "$ARCHIVE" -C "$tmp"
[[ -f "$tmp/dist/index.html" ]] || die "archive does not contain dist/index.html"
rm -rf "$SRC/frontend/dist.previous"
[[ -d "$SRC/frontend/dist" ]] && mv "$SRC/frontend/dist" "$SRC/frontend/dist.previous"
mv "$tmp/dist" "$SRC/frontend/dist"
rm -rf "$tmp"
chown -R feather:feather "$SRC/frontend/dist"
touch "$SRC/backend/src/assets.rs"

log "building feather-daemon (incremental, usually under a minute)"
sudo -u feather env CARGO_HOME=/home/feather/.cargo RUSTUP_HOME=/home/feather/.rustup \
  "$CARGO" build --release --bin feather-daemon --manifest-path "$SRC/backend/Cargo.toml"
NEW="$SRC/backend/target/release/feather-daemon"
"$NEW" --version >/dev/null || die "the new binary does not run"

log "keeping the current binary for rollback in $ROLLBACK_DIR"
install -d -m 0700 "$ROLLBACK_DIR"
cp -p "$BIN" "$ROLLBACK_DIR/feather-daemon"

log "installing the new binary"
install -m 0755 "$NEW" "$BIN.new"
mv -f "$BIN.new" "$BIN"
systemctl restart featheros.service

log "checking health"
for _ in $(seq 1 30); do
  if curl -fsS -m 2 http://127.0.0.1:8080/api/v1/health >/dev/null 2>&1; then
    log "done — open http://$(hostname -I | awk '{print $1}'):8080 and hard-refresh (Ctrl+F5)"
    exit 0
  fi
  sleep 1
done

printf '\033[1;31mxx\033[0m health check failed; restoring the previous binary\n' >&2
install -m 0755 "$ROLLBACK_DIR/feather-daemon" "$BIN"
if [[ -d "$SRC/frontend/dist.previous" ]]; then
  rm -rf "$SRC/frontend/dist"
  mv "$SRC/frontend/dist.previous" "$SRC/frontend/dist"
fi
systemctl restart featheros.service
exit 1
