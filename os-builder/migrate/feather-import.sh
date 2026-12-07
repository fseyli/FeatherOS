#!/usr/bin/env bash
# Feather OS migration: bring a bundle from feather-export.sh into Feather OS.
#
#   sudo bash feather-import.sh --bundle DIR --from-disk /mnt/old  [--dry-run] [--map OLD=NEW]...
#   sudo bash feather-import.sh --bundle DIR --from-ssh root@old-server [--dry-run] [--map OLD=NEW]...
#
#   --bundle     the folder feather-export.sh wrote (copy it over, or mount the old disk)
#   --from-disk  the old server's data disk, mounted (read-only is fine): app data
#                folders are copied from here
#   --from-ssh   copy app data over the network instead (rsync over SSH)
#   --map        move a folder to a new place, e.g. --map /mnt/user/appdata=/DATA/AppData
#                (common ones for Umbrel, TrueNAS, Unraid and Synology are added for you)
#   --dry-run    show what would happen; change nothing
#
# Then open Feather → Settings → Migration Center, choose "Feather export
# bundle" and the path it prints, review, and import your apps. Nothing on the
# old server is touched at any point.
set -Eeuo pipefail

log() { printf '\033[1;32m[feather-import]\033[0m %s\n' "$*"; }
warn() { printf '\033[1;33m[warn]\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31m[error]\033[0m %s\n' "$*" >&2; exit 1; }

BUNDLE="" FROM_DISK="" FROM_SSH="" DRY=0
MAPS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --bundle) BUNDLE="$2"; shift 2 ;;
    --from-disk) FROM_DISK="$2"; shift 2 ;;
    --from-ssh) FROM_SSH="$2"; shift 2 ;;
    --map) MAPS+=("$2"); shift 2 ;;
    --dry-run) DRY=1; shift ;;
    -h|--help) sed -n '2,20p' "$0"; exit 0 ;;
    *) die "unknown option $1" ;;
  esac
done
[[ $EUID -eq 0 ]] || die "run as root (sudo)"
[[ -d "$BUNDLE" && -f "$BUNDLE/SHA256SUMS" ]] || die "--bundle must be the folder feather-export.sh wrote"
run() { if (( DRY )); then echo "  would run: $*"; else "$@"; fi; }

log "1/6 Checking the bundle is complete"
( cd "$BUNDLE" && sha256sum -c SHA256SUMS --quiet ) || die "the bundle is damaged or incomplete; export it again"
platform=$(cat "$BUNDLE/platform.txt" 2>/dev/null || echo docker)
log "  bundle from: $platform"

# Folder moves for systems that keep data elsewhere than /DATA.
case "$platform" in
  umbrel) MAPS+=("/home/umbrel/umbrel/app-data=/DATA/AppData" "/umbrel/app-data=/DATA/AppData") ;;
  unraid) MAPS+=("/mnt/user/appdata=/DATA/AppData" "/mnt/user=/DATA" "/mnt/cache/appdata=/DATA/AppData") ;;
  synology) MAPS+=("/volume1/docker=/DATA/AppData" "/volume1=/DATA") ;;
  truenas)
    while read -r d; do
      [[ "$d" =~ ^/mnt/([^/.][^/]*)/ ]] && MAPS+=("/mnt/${BASH_REMATCH[1]}=/DATA")
    done < "$BUNDLE/data-dirs.txt" ;;
esac
mapfile -t MAPS < <(printf '%s\n' "${MAPS[@]}" | awk 'NF && !seen[$0]++')
target_of() {
  local p="$1" m
  for m in "${MAPS[@]}"; do
    local from="${m%%=*}" to="${m#*=}"
    if [[ "$p" == "$from" || "$p" == "$from/"* ]]; then echo "$to${p#"$from"}"; return; fi
  done
  echo "$p"
}
(( ${#MAPS[@]} )) && { log "  folder moves:"; printf '    %s\n' "${MAPS[@]}"; }

log "2/6 Copying app data folders"
[[ -n "$FROM_DISK$FROM_SSH" ]] || warn "  no --from-disk or --from-ssh: app data folders are NOT copied (apps will start empty)"
free_kb=$(df -Pk /DATA 2>/dev/null | awk 'NR==2{print $4}')
while read -r src; do
  [[ -z "$src" ]] && continue
  dst=$(target_of "$src")
  if [[ -n "$FROM_DISK" ]]; then
    [[ -e "$FROM_DISK$src" ]] || { warn "  missing on the old disk: $src"; continue; }
    log "  $src -> $dst ($(du -sh "$FROM_DISK$src" 2>/dev/null | cut -f1))"
    run mkdir -p "$(dirname "$dst")"
    run rsync -aHAX --info=progress2 "$FROM_DISK$src/" "$dst/"
  elif [[ -n "$FROM_SSH" ]]; then
    log "  $FROM_SSH:$src -> $dst"
    run mkdir -p "$dst"
    run rsync -aHAX --info=progress2 -e ssh "$FROM_SSH:$src/" "$dst/"
  fi
done < "$BUNDLE/data-dirs.txt"
[[ -n "$free_kb" ]] && log "  free space on /DATA before copying: $((free_kb / 1024 / 1024)) GB"

log "3/6 Loading images that can't be downloaded again"
if [[ -f "$BUNDLE/images/local-images.tar.gz" ]]; then
  if (( DRY )); then echo "  would load $(du -h "$BUNDLE/images/local-images.tar.gz" | cut -f1) of images"; else gzip -dc "$BUNDLE/images/local-images.tar.gz" | docker load; fi
fi

log "4/6 Restoring Docker volumes"
for f in "$BUNDLE"/volumes/*.tar.gz; do
  [[ -e "$f" ]] || continue
  v=$(basename "$f" .tar.gz)
  if docker volume inspect "$v" >/dev/null 2>&1 && [[ -n "$(ls -A "$(docker volume inspect -f '{{.Mountpoint}}' "$v")" 2>/dev/null)" ]]; then
    warn "  $v already exists and isn't empty; left as it is"; continue
  fi
  log "  $v"
  run docker volume create "$v" >/dev/null
  (( DRY )) || tar -C "$(docker volume inspect -f '{{.Mountpoint}}' "$v")" -xzf "$f"
done

log "5/6 Preparing the apps for Migration Center (with the folder moves applied)"
OUT="$BUNDLE/.feather-mapped"
run rm -rf "$OUT"
run mkdir -p "$OUT/compose" "$OUT/standalone" "$OUT/shares"
if (( ! DRY )); then
  cp -a "$BUNDLE/compose/." "$OUT/compose/" 2>/dev/null || true
  cp -a "$BUNDLE/standalone/." "$OUT/standalone/" 2>/dev/null || true
  cp -a "$BUNDLE/shares/." "$OUT/shares/" 2>/dev/null || true
  for m in "${MAPS[@]}"; do
    from="${m%%=*}" to="${m#*=}"
    grep -rlF "$from" "$OUT" 2>/dev/null | while read -r file; do sed -i "s#${from}#${to}#g" "$file"; done
  done
fi
ls "$BUNDLE/compose" 2>/dev/null | sed 's/^/  compose: /'
ls "$BUNDLE/standalone" 2>/dev/null | sed 's/\.json$//; s/^/  container: /'

log "6/6 Database dumps"
if compgen -G "$BUNDLE/databases/*.sql.gz" >/dev/null; then
  run mkdir -p /DATA/Backups/migration-dumps
  run cp -a "$BUNDLE"/databases/*.sql.gz /DATA/Backups/migration-dumps/
  log "  kept in /DATA/Backups/migration-dumps (the volumes already hold the data; these are a safety copy)"
fi

log "Done."
log "Now open Feather → Settings → Migration Center → \"Feather export bundle\" → path: $OUT"
log "Review each app, import, and start them from Apps. Your old server is unchanged."
