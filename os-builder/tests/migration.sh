#!/usr/bin/env bash
# Run in a disposable Debian container with its own tmpfs /DATA, never on a server.
set -Eeuo pipefail
[[ -f /.dockerenv && $(findmnt -n -o FSTYPE /DATA) == tmpfs && ! -e /DATA/AppData ]]
groupadd --system feather
work=$(mktemp -d)
old="$work/old"
bundle="$old/DATA/bundle"
mkdir -p "$bundle"/{compose/photos,volumes,shares,standalone,databases} "$old/volume1/docker/photos" "$old/volume1/data"
echo synology > "$bundle/platform.txt"
printf '/volume1/docker/photos\n/volume1/data\n' > "$bundle/data-dirs.txt"
echo '  - /volume1/docker/photos:/photos' > "$bundle/compose/photos/docker-compose.yml"
echo 'path = /volume1/data' > "$bundle/shares/smb.conf"
echo 'family' > "$old/volume1/docker/photos/family album"
chown 1234:1235 "$old/volume1/docker/photos/family album"
echo 'other' > "$old/volume1/data/next"
(cd "$bundle" && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS)
mount --bind "$old" "$old"
mount -o remount,bind,ro "$old"
trap 'umount "$old"' EXIT
import=(bash os-builder/migrate/feather-import.sh --bundle "$bundle" --from-disk "$old")
"${import[@]}" --dry-run
[[ -z $(ls -A /DATA) ]]
mkdir -p /DATA/data
echo unrelated > /DATA/data/next
if "${import[@]}"; then exit 1; fi
[[ $(cat /DATA/data/next) == unrelated && ! -d /DATA/AppData ]]
mv /DATA/data/next /DATA/untouched
# Interrupt after the first data copy, then retry with the real rsync.
mkdir "$work/bin"
cat > "$work/bin/rsync" <<'STUB'
#!/bin/bash
/usr/bin/rsync "$@" || exit $?
[[ " $* " == *" --dry-run "* ]] || exit 23
STUB
chmod +x "$work/bin/rsync"
if PATH="$work/bin:$PATH" "${import[@]}"; then exit 1; fi
file="/DATA/AppData/photos/family album"
[[ -f $file && ! -f /DATA/data/next ]]
inode=$(stat -c%i "$file")
"${import[@]}"
"${import[@]}"
[[ $inode == "$(stat -c%i "$file")" && $(stat -c%u:%g "$file") == 1234:1235 ]]
cmp "$file" "$old/volume1/docker/photos/family album"
cmp /DATA/data/next "$old/volume1/data/next"
mapped=(/DATA/.feather-import/*/.feather-mapped)
grep -F '/DATA/AppData/photos:/photos' "${mapped[0]}/compose/photos/docker-compose.yml"
grep -F '/DATA/data' "${mapped[0]}/shares/smb.conf"
(cd "$bundle" && sha256sum -c SHA256SUMS)
[[ ! -e $bundle/.feather-mapped && $(cat /DATA/untouched) == unrelated ]]
echo "Read-only migration, collision protection and resume passed"
