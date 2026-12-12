#!/usr/bin/env bash
# Feather OS provisioner for Debian 13 (Trixie).
#
# Turns a minimal Debian 13 install into Feather OS: Docker Engine + Compose,
# OpenZFS, Samba, NFS, Caddy, SMART tools, FFmpeg, WireGuard and Tailscale,
# the /DATA layout used by ZimaOS/CasaOS apps, the root feather-agent and the
# unprivileged feather-daemon web service on ports 8080/8443.
#
# --binary points at feather-daemon; feather-agent and feather (the CLI) are
# taken from the same folder.
#
#   sudo ./install.sh [--binary PATH] [--manage-network] [--no-tailscale]
#   sudo ./install.sh --image          # inside a live-build chroot (no apt, no service starts)
#
# Safe to run again: every step checks what is already in place.

set -Eeuo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BINARY=""
MANAGE_NETWORK=0
IMAGE_MODE=0
WITH_TAILSCALE=1
FEATHER_VERSION="0.5.0"

log()  { printf '\033[1;36m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m!!\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[1;31mxx\033[0m %s\n' "$*" >&2; exit 1; }
trap 'die "failed at line $LINENO: $BASH_COMMAND"' ERR

usage() {
  sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'
  exit 0
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --binary) BINARY="${2:?--binary needs a path}"; shift 2 ;;
    --manage-network) MANAGE_NETWORK=1; shift ;;
    --image) IMAGE_MODE=1; MANAGE_NETWORK=1; shift ;;
    --no-tailscale) WITH_TAILSCALE=0; shift ;;
    -h|--help) usage ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
done

[[ $EUID -eq 0 ]] || die "run as root (sudo $0)"

# shellcheck disable=SC1091
. /etc/os-release
if [[ "${ID:-}" != "debian" || "${VERSION_CODENAME:-}" != "trixie" ]]; then
  warn "Feather OS targets Debian 13 (trixie); this is ${PRETTY_NAME:-unknown}. Continuing anyway."
fi
ARCH="$(dpkg --print-architecture)"
case "$ARCH" in
  amd64|arm64) ;;
  *) die "unsupported architecture: $ARCH (amd64 and arm64 are supported)" ;;
esac

export DEBIAN_FRONTEND=noninteractive
APT_OPTS=(-y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold)

# ---------------------------------------------------------------------------
# Packages
# ---------------------------------------------------------------------------

enable_contrib() {
  # OpenZFS lives in "contrib". Handle both deb822 and classic sources.
  local changed=0
  if [[ -f /etc/apt/sources.list.d/debian.sources ]]; then
    if ! grep -qE '^Components:.*\bcontrib\b' /etc/apt/sources.list.d/debian.sources; then
      sed -i -E 's/^(Components:.*\bmain\b)(.*)$/\1 contrib\2/' /etc/apt/sources.list.d/debian.sources
      changed=1
    fi
  fi
  if [[ -f /etc/apt/sources.list ]] && grep -qE '^deb .* main' /etc/apt/sources.list; then
    if ! grep -qE '^deb .* main.*\bcontrib\b' /etc/apt/sources.list; then
      sed -i -E '/^deb /{/\bcontrib\b/!s/\bmain\b/main contrib/}' /etc/apt/sources.list
      changed=1
    fi
  fi
  [[ $changed -eq 1 ]] && log "enabled the contrib archive area (needed for OpenZFS)"
  return 0
}

add_repo() { # name key_url list_line
  local name="$1" key_url="$2" line="$3"
  install -d -m 0755 /etc/apt/keyrings
  local ext=asc
  if [[ "$key_url" == *.gpg ]]; then ext=gpg; fi
  if [[ ! -s "/etc/apt/keyrings/$name.$ext" ]]; then
    curl -fsSL "$key_url" -o "/etc/apt/keyrings/$name.$ext"
    chmod 0644 "/etc/apt/keyrings/$name.$ext"
  fi
  echo "$line" > "/etc/apt/sources.list.d/$name.list"
}

install_packages() {
  log "installing base tools"
  apt-get update
  apt-get install "${APT_OPTS[@]}" ca-certificates curl gnupg

  enable_contrib

  log "adding the Docker repository"
  add_repo docker https://download.docker.com/linux/debian/gpg \
    "deb [arch=$ARCH signed-by=/etc/apt/keyrings/docker.asc] https://download.docker.com/linux/debian trixie stable"
  if [[ $WITH_TAILSCALE -eq 1 ]]; then
    log "adding the Tailscale repository"
    add_repo tailscale https://pkgs.tailscale.com/stable/debian/trixie.noarmor.gpg \
      "deb [signed-by=/etc/apt/keyrings/tailscale.gpg] https://pkgs.tailscale.com/stable/debian trixie main"
  fi

  apt-get update
  # zfs-dkms shows a licence notice; acknowledge it non-interactively.
  echo "zfs-dkms zfs-dkms/note-incompatible-licenses note true" | debconf-set-selections

  local packages=(
    docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
    "linux-headers-$ARCH" zfs-dkms zfsutils-linux
    samba smbclient nfs-kernel-server
    caddy smartmontools ffmpeg libvips-tools mesa-va-drivers unzip wireguard-tools
    restic nftables nut-client openssl rsync python3
    avahi-daemon systemd-resolved
    util-linux iproute2 parted sudo openssh-server acl
  )
  [[ $WITH_TAILSCALE -eq 1 ]] && packages+=(tailscale)

  log "installing Feather OS dependencies (this can take a while: OpenZFS is compiled for your kernel)"
  apt-get install "${APT_OPTS[@]}" "${packages[@]}"
  modprobe zfs 2>/dev/null || warn "the zfs module will load after the next reboot"
}

# ---------------------------------------------------------------------------
# Layout and services
# ---------------------------------------------------------------------------

keep_logs() {
  # Logs survive restarts, so Feather can explain why the server last restarted.
  install -d -m 2755 -g systemd-journal /var/log/journal 2>/dev/null || install -d -m 2755 /var/log/journal
  systemd-tmpfiles --create --prefix /var/log/journal >/dev/null 2>&1 || true
  install -d /etc/systemd/journald.conf.d
  printf '[Journal]
Storage=persistent
SystemMaxUse=500M
' > /etc/systemd/journald.conf.d/feather.conf
  systemctl restart systemd-journald 2>/dev/null || true
}

create_data_layout() {
  log "creating /DATA (ZimaOS/CasaOS compatible layout)"
  install -d -m 0755 /DATA
  local dir
  for dir in AppData Media "Media/Movies" "Media/TV Shows" "Media/Music" Gallery Documents Downloads Backups Inbox; do
    install -d -m 0775 "/DATA/$dir"
  done
  # Apps run as PUID/PGID 1000, the first user Debian creates.
  if getent passwd 1000 >/dev/null; then
    chown 1000:1000 /DATA/Media /DATA/Media/* /DATA/Gallery /DATA/Documents /DATA/Downloads /DATA/Backups 2>/dev/null || true
  fi
}

install_daemon() {
  local src="$BINARY"
  if [[ -z "$src" ]]; then
    for candidate in "$SCRIPT_DIR/feather-daemon" "$SCRIPT_DIR/../backend/target/release/feather-daemon" /usr/local/bin/feather-daemon; do
      if [[ -x "$candidate" ]]; then src="$candidate"; break; fi
    done
  fi
  [[ -n "$src" && -x "$src" ]] || die "feather-daemon binary not found; build it (cargo build --release) or pass --binary PATH"
  local bindir
  bindir="$(dirname "$(realpath "$src")")"

  local name
  for name in feather-daemon feather-agent feather; do
    local from="$bindir/$name"
    [[ $name == feather-daemon ]] && from="$src"
    [[ -x "$from" ]] || die "$name not found next to $src (cargo build --release --workspace)"
    if [[ "$(realpath "$from")" != "/usr/local/bin/$name" ]]; then
      log "installing $name"
      install -m 0755 "$from" "/usr/local/bin/$name"
    fi
  done

  # The web service runs as this account; only root and it may use the agent.
  if ! getent group feather >/dev/null; then
    groupadd --system feather
  fi
  if ! getent passwd feather >/dev/null; then
    useradd --system --gid feather --no-create-home --home-dir /var/lib/featheros --shell /usr/sbin/nologin feather
  fi
  # Docker access is routed via feather-agent's policy-enforcing proxy
  # (/run/feather/docker-proxy.sock); do not grant root-equivalent `docker` group.
  if id -nG feather 2>/dev/null | grep -qw docker; then
    gpasswd -d feather docker
  fi
  if [[ -f "$SCRIPT_DIR/avahi-feather.service" ]]; then
    install -d -m 0755 /etc/avahi/services
    install -m 0644 "$SCRIPT_DIR/avahi-feather.service" /etc/avahi/services/feather.service
  fi
  # The file manager and app data live in /DATA; give the service access
  # without changing existing owners (default ACLs cover new files too).
  if command -v setfacl >/dev/null; then
    setfacl -R -m u:feather:rwX -m d:u:feather:rwX /DATA || warn "could not set ACLs on /DATA"
  else
    warn "setfacl missing: the web service may not be able to write to /DATA"
  fi

  install -d -m 0755 /etc/featheros
  if [[ ! -f /etc/featheros/config.toml ]]; then
    install -m 0644 "$SCRIPT_DIR/config.example.toml" /etc/featheros/config.toml
  fi
  install -m 0644 "$SCRIPT_DIR/featheros.service" /etc/systemd/system/featheros.service
  install -m 0644 "$SCRIPT_DIR/feather-agent.service" /etc/systemd/system/feather-agent.service
  # Keep Tailscale Funnel (:8443) from taking Feather's port during restarts.
  [[ "$SCRIPT_DIR/funnel-guard.sh" -ef /usr/local/lib/feather/funnel-guard.sh ]] || install -D -m 0755 "$SCRIPT_DIR/funnel-guard.sh" /usr/local/lib/feather/funnel-guard.sh
  install -d /etc/systemd/system/featheros.service.d
  printf '[Service]
ExecStartPre=+-/usr/local/lib/feather/funnel-guard.sh pre
ExecStartPost=+-/usr/local/lib/feather/funnel-guard.sh post
' > /etc/systemd/system/featheros.service.d/remote-access.conf
  # Older installs ran the daemon as root in socket-less mode; switch them over.
  if ! grep -q '^\[agent\]' /etc/featheros/config.toml; then
    printf '\n[agent]\nmode = "socket"\n' >> /etc/featheros/config.toml
  fi
}

configure_caddy() {
  log "configuring Caddy for routes managed by Feather"
  # Feather publishes routes through Caddy's admin API; --resume makes Caddy
  # come back with the last configuration after a restart instead of the
  # packaged Caddyfile.
  install -d -m 0755 /etc/systemd/system/caddy.service.d
  cat > /etc/systemd/system/caddy.service.d/feather.conf <<'EOF'
[Service]
ExecStart=
ExecStart=/usr/bin/caddy run --environ --resume
ExecReload=
EOF
}

configure_shares() {
  install -d -m 0755 /etc/exports.d
  if [[ -f /etc/samba/smb.conf ]] && ! grep -q 'feather-shares.conf' /etc/samba/smb.conf; then
    touch /etc/samba/feather-shares.conf
    printf '\n# Added by Feather OS\ninclude = /etc/samba/feather-shares.conf\n' >> /etc/samba/smb.conf
  fi
}

configure_network() {
  [[ $MANAGE_NETWORK -eq 1 ]] || return 0
  log "handing the network to systemd-networkd (so Feather can manage addresses)"
  install -d -m 0755 /etc/systemd/network
  # DHCP on every wired interface by default; Feather writes per-interface
  # files (10-feather-<name>.network) that take precedence.
  cat > /etc/systemd/network/90-feather-wired.network <<'EOF'
# Default for wired interfaces on Feather OS. Edit addresses in the web interface.
[Match]
Name=en* eth*

[Network]
DHCP=yes
MulticastDNS=no
EOF
  if [[ -f /etc/network/interfaces ]] && grep -qE '^\s*(auto|allow-hotplug|iface)\s+(en|eth)' /etc/network/interfaces; then
    cp /etc/network/interfaces /etc/network/interfaces.feather-backup
    cat > /etc/network/interfaces <<'EOF'
# Interfaces are managed by systemd-networkd (Feather OS).
# The previous file is kept as interfaces.feather-backup.
auto lo
iface lo inet loopback
EOF
  fi
  systemctl enable systemd-networkd systemd-resolved >/dev/null 2>&1 || true
  if [[ $IMAGE_MODE -eq 0 ]]; then
    ln -sf /run/systemd/resolve/stub-resolv.conf /etc/resolv.conf
    systemctl restart systemd-networkd systemd-resolved || warn "restart networking or reboot to apply"
  fi
}

configure_console() {
  log "writing the console welcome screen"
  # agetty expands \4 to the IPv4 address of the default interface.
  cat > /etc/issue <<'EOF'

  Feather OS \r  (\n)

  Open the web desktop from any browser on your network:

      http://\4:8080

  Press Enter if the address above is missing; it appears once the network is up.

EOF
  cat > /etc/motd <<'EOF'

  Feather OS — manage this server from the web desktop on port 8080.

EOF
}

enable_services() {
  log "enabling services"
  local units=(docker containerd feather-agent featheros caddy smbd nmbd nfs-server smartmontools avahi-daemon zfs-import-cache zfs-mount zfs-zed)
  [[ $WITH_TAILSCALE -eq 1 ]] && units+=(tailscaled)
  systemctl daemon-reload 2>/dev/null || true
  local unit
  for unit in "${units[@]}"; do
    systemctl enable "$unit" >/dev/null 2>&1 || warn "could not enable $unit"
  done
  if [[ $IMAGE_MODE -eq 0 ]]; then
    systemctl restart caddy || warn "caddy did not start"
    systemctl restart feather-agent
    systemctl restart featheros
  fi
}

# ---------------------------------------------------------------------------

main() {
  log "Feather OS $FEATHER_VERSION installer ($ARCH, $( [[ $IMAGE_MODE -eq 1 ]] && echo image || echo host ) mode)"
  if [[ $IMAGE_MODE -eq 0 ]]; then
    install_packages
  fi
  create_data_layout
  keep_logs
  install_daemon
  configure_caddy
  configure_shares
  configure_network
  configure_console
  # Offline place names and GPU access for the media engine (optional, best effort).
  [[ -f "$SCRIPT_DIR/media-extras.sh" ]] && { bash "$SCRIPT_DIR/media-extras.sh" --no-packages || warn "media extras were not installed"; }
  enable_services

  if [[ $IMAGE_MODE -eq 0 ]]; then
    local ip
    ip="$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for (i=1;i<=NF;i++) if ($i=="src") print $(i+1)}' | head -n1)"
    log "done. Open http://${ip:-<server-ip>}:8080 to create your administrator account."
  else
    log "image prepared"
  fi
}

main "$@"
