#!/bin/sh
# Removes what is older than BACKUP_KEEP_DAYS: prune.sh <directory of a system id>.
# The newest base and all that belongs to it always stay, however old they are.
set -eu
. "$(dirname "$0")/common.sh"
root=$1
days=${BACKUP_KEEP_DAYS:-30}
number BACKUP_KEEP_DAYS "$days"
# Erased accounts live on in backups for this long; the privacy page promises it.
[ "$days" -ge 1 ] && [ "$days" -le 180 ] || fail "BACKUP_KEEP_DAYS must be between 1 and 180"
limit=$(($(date +%s) - days * 86400))

newest=
for base in "$root"/base/*Z; do [ -f "$base/manifest" ] && newest=$base; done
[ -n "$newest" ] || exit 0
oldest_wal=
for base in "$root"/base/*Z; do
    [ -f "$base/manifest" ] || continue
    if [ "$base" != "$newest" ] && [ "$(field "$base/manifest" finished)" -lt "$limit" ]; then
        rm -rf "$base"
        say "Removed $base"
        continue
    fi
    # Without the timeline in front: positions go on across timelines.
    wal=$(field "$base/manifest" first_wal | cut -c 9-)
    [ -n "$oldest_wal" ] || oldest_wal=$wal
done
[ -n "$oldest_wal" ] || fail "the newest base has no first_wal; nothing was removed from the archive"
removed=0
for file in "$root"/wal/*.zst.age; do
    [ -f "$file" ] || continue
    segment=$(basename "$file" .zst.age)
    # The history files tell which timeline came from which; they are tiny.
    case "$segment" in *.history) continue ;; esac
    position=$(echo "$segment" | cut -c 9-24)
    if is_before "$position" "$oldest_wal"; then
        rm -f "$file" "$root/wal/$segment.sha256"
        removed=$((removed + 1))
    fi
done
[ "$removed" -eq 0 ] || say "Removed $removed archived files older than the oldest base"

for file in "$root"/before-migration/*.age; do
    if [ -f "$file" ] && [ "$(stat -c %Y "$file")" -lt "$limit" ]; then
        rm -f "$file"
        say "Removed $file"
    fi
done
# A list repeats the earlier ones, unless there was a restore in between. That one
# has entered them again long before the earlier list goes.
last=
for file in "$root"/erasures/*.age; do [ -f "$file" ] && last=$file; done
for file in "$root"/erasures/*.age; do
    if [ -f "$file" ] && [ "$file" != "$last" ] && [ "$(stat -c %Y "$file")" -lt "$limit" ]; then
        rm -f "$file"
    fi
done
