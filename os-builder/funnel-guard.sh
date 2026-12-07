#!/usr/bin/env bash
# Keeps Tailscale Funnel (:8443) from taking Feather's port during restarts.
# Funnel listens on the Tailscale address, port 8443; Feather listens on every
# address, port 8443, and Linux only allows that when Feather starts first.
#   pre:  if Funnel serves :8443, remember that and switch it off
#   post: once Feather listens, switch Funnel back on
# Works with Tailscale on the host or in a container named "tailscale".
MARK=/var/lib/featheros/funnel-8443
if command -v tailscale >/dev/null 2>&1 && tailscale status >/dev/null 2>&1; then
  ts() { tailscale "$@"; }
elif command -v docker >/dev/null 2>&1 && docker ps --format '{{.Names}}' 2>/dev/null | grep -qx tailscale; then
  ts() { docker exec tailscale tailscale "$@"; }
else
  exit 0
fi
case "$1" in
  pre)
    if ts serve status --json 2>/dev/null | grep -q ':8443"'; then
      install -d /var/lib/featheros && touch "$MARK"
      ts funnel --https=8443 off >/dev/null 2>&1 || true
    fi ;;
  post)
    [[ -f "$MARK" ]] || exit 0
    for _ in $(seq 1 30); do
      ss -ltn 2>/dev/null | grep -qE '(\*|0\.0\.0\.0|\[::\]):8443 ' && break
      sleep 1
    done
    ts funnel --bg --https=8443 http://127.0.0.1:8080 >/dev/null 2>&1 && rm -f "$MARK" ;;
esac
exit 0
