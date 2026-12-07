#!/usr/bin/env bash
# Feather OS migration: export everything from your current home server.
#
# Works on CasaOS, ZimaOS, Umbrel, TrueNAS SCALE (24.10+), Unraid, OpenMediaVault,
# Synology (Container Manager), Portainer / Dockge and plain Docker hosts.
#
#   sudo bash feather-export.sh /path/with/free/space/feather-migration
#
# It only READS your server. Nothing is stopped, changed or deleted.
# The folder it writes (the "bundle") holds:
#   compose/<project>/      every Docker Compose project (found from the
#                           containers' own compose labels, so it works on any
#                           system), with its .env and extra files
#   standalone/<name>.json  `docker inspect` of containers started without
#                           Compose (Unraid, Synology, `docker run`); Feather
#                           turns each into a compose file when you import
#   volumes/<name>.tar.gz   Docker named volumes
#   images/local-images.tar.gz  images that can't be downloaded again
#   databases/<container>.sql.gz  consistent dumps of Postgres / MySQL / MariaDB
#   shares/smb.conf         your Samba shares (Feather recreates them)
#   data-dirs.txt           folders your apps use (bind mounts) to copy over
#   platform.txt, SHA256SUMS
#
# Large data (photos, media, app data folders) isn't copied into the bundle:
# feather-import.sh copies it straight from the old disk or over the network.
set -Eeuo pipefail

OUT="${1:-}"
[[ -n "$OUT" ]] || { echo "usage: sudo bash $0 /path/to/feather-migration" >&2; exit 2; }
[[ $EUID -eq 0 ]] || { echo "run as root (sudo)" >&2; exit 1; }
command -v docker >/dev/null || { echo "docker isn't installed here" >&2; exit 1; }

log() { printf '\033[1;36m[feather-export]\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m[warn]\033[0m %s\n' "$*" >&2; }

mkdir -p "$OUT"/{compose,standalone,volumes,images,databases,shares}
cd "$OUT"

# --- Which system is this? ---------------------------------------------------
platform="docker"
[[ -d /var/lib/casaos ]] && platform="casaos"
grep -qi zimaos /etc/os-release 2>/dev/null && platform="zimaos"
[[ -d /home/umbrel/umbrel || -d /umbrel ]] && platform="umbrel"
[[ -d /mnt/.ix-apps || -f /etc/truenas_version ]] && platform="truenas"
[[ -d /boot/config/plugins/dockerMan ]] && platform="unraid"
[[ -d /etc/openmediavault ]] && platform="openmediavault"
[[ -d /usr/syno ]] && platform="synology"
echo "$platform" > platform.txt
log "1/7 This looks like: $platform"

# --- Compose projects, from the containers' own labels -----------------------
log "2/7 Collecting Docker Compose projects"
declare -A done_projects=()
while read -r cid; do
  project=$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project"}}' "$cid" 2>/dev/null || true)
  [[ -z "$project" || -n "${done_projects[$project]:-}" ]] && continue
  workdir=$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project.working_dir"}}' "$cid")
  files=$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project.config_files"}}' "$cid")
  done_projects[$project]=1
  dest="compose/$project"
  mkdir -p "$dest"
  IFS=',' read -ra list <<< "$files"
  first=1
  for f in "${list[@]}"; do
    [[ -f "$f" ]] || { warn "  $project: $f is gone"; continue; }
    if (( first )); then cp -a "$f" "$dest/docker-compose.yml"; first=0; else cp -a "$f" "$dest/"; fi
  done
  [[ -f "$workdir/.env" ]] && cp -a "$workdir/.env" "$dest/.env"
  # Small config files next to the compose file (not app data).
  find "$workdir" -maxdepth 1 -type f -size -1M \( -name '*.conf' -o -name '*.env' -o -name '*.toml' -o -name '*.ini' -o -name '*.json' -o -name '*.yaml' -o -name '*.yml' \) -exec cp -an {} "$dest/" \; 2>/dev/null || true
  echo "$workdir" > "$dest/.source-dir"
  log "  $project (from $workdir)"
done < <(docker ps -aq)

# --- Containers started without Compose ---------------------------------------
log "3/7 Recording containers started without Compose"
while read -r cid; do
  project=$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project"}}' "$cid")
  [[ -n "$project" ]] && continue
  name=$(docker inspect -f '{{.Name}}' "$cid" | sed 's#^/##')
  # Skip the old system's own helpers.
  case "$name" in casaos*|zimaos*|umbrel*|portainer_agent) continue ;; esac
  docker inspect "$cid" > "standalone/$name.json"
  log "  $name"
done < <(docker ps -aq)

# --- Folders the apps use (bind mounts) -----------------------------------------
docker inspect $(docker ps -aq) -f '{{range .Mounts}}{{if eq .Type "bind"}}{{.Source}}{{"\n"}}{{end}}{{end}}' 2>/dev/null \
  | grep -vE '^(/var/run|/run|/etc|/proc|/sys|/dev|/tmp|/lib|/usr)' | sort -u > data-dirs.txt || true
log "  $(wc -l < data-dirs.txt) app data folders listed in data-dirs.txt"

# --- Databases: consistent dumps without stopping anything ----------------------
log "4/7 Dumping databases"
while read -r cid; do
  name=$(docker inspect -f '{{.Name}}' "$cid" | sed 's#^/##')
  image=$(docker inspect -f '{{.Config.Image}}' "$cid")
  [[ "$(docker inspect -f '{{.State.Running}}' "$cid")" == "true" ]] || continue
  case "$image" in
    *postgres*|*postgis*|*timescale*)
      user=$(docker exec "$cid" sh -c 'echo ${POSTGRES_USER:-postgres}')
      docker exec "$cid" pg_dumpall -U "$user" 2>/dev/null | gzip -c > "databases/$name.sql.gz" && log "  $name (Postgres)" || warn "  $name: dump failed (the volume copy still has it)" ;;
    *mariadb*|*mysql*)
      docker exec "$cid" sh -c 'exec mysqldump --all-databases --single-transaction -uroot -p"${MYSQL_ROOT_PASSWORD:-$MARIADB_ROOT_PASSWORD}"' 2>/dev/null | gzip -c > "databases/$name.sql.gz" && log "  $name (MySQL/MariaDB)" || warn "  $name: dump failed (the volume copy still has it)" ;;
  esac
done < <(docker ps -q)

# --- Images that can't be pulled again --------------------------------------------
log "5/7 Saving local images"
mapfile -t local_images < <(docker images --format '{{.Repository}}:{{.Tag}} {{.ID}}' | while read -r ref id; do
  [[ "$ref" == "<none>:<none>" ]] && continue
  digests=$(docker image inspect -f '{{len .RepoDigests}}' "$id")
  [[ "$digests" == "0" ]] && echo "$ref"
done | sort -u)
if (( ${#local_images[@]} )); then
  docker save "${local_images[@]}" | gzip -c > images/local-images.tar.gz
  printf '  %s\n' "${local_images[@]}"
fi

# --- Named volumes ---------------------------------------------------------------
log "6/7 Archiving named volumes"
while read -r v; do
  mp=$(docker volume inspect -f '{{.Mountpoint}}' "$v" 2>/dev/null || true)
  [[ -d "$mp" ]] || continue
  tar -C "$mp" -czf "volumes/$v.tar.gz" . && log "  $v ($(du -sh "$mp" | cut -f1))"
done < <(docker volume ls -q)

# --- Shares -----------------------------------------------------------------------
[[ -f /etc/samba/smb.conf ]] && cp /etc/samba/smb.conf shares/smb.conf
[[ -d /var/lib/samba/usershares ]] && cp -a /var/lib/samba/usershares shares/ 2>/dev/null || true

log "7/7 Writing checksums"
find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS
log "Done. Bundle: $OUT ($(du -sh "$OUT" | cut -f1))"
log "Next, on Feather OS: sudo bash feather-import.sh --bundle $OUT  (see docs/MIGRATING.md)"
