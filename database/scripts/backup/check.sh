#!/bin/sh
# Are the backups in order? Says what is wrong and then ends with 1. This is also
# the health check of the backup service.
set -eu
. "$(dirname "$0")/common.sh"
if ! is_on; then
    echo "Backups are off: BACKUP_ENCRYPTION_RECIPIENT is empty"
    [ "${1:-}" = "--container" ] && exit 0
    exit 1
fi
now=$(date +%s)
bad=0
wrong() { echo "$*"; bad=1; }
known() { cat "$STATUS_DIR/$1.$2" 2>/dev/null || echo 0; }
age() { echo $((now - $(known "$1" "$2"))); }
oldest=$((${BACKUP_INTERVAL_HOURS:-24} * 3600 + 7200))

[ "$(age service beat)" -lt 600 ] || wrong "The backup service does not run"
servers >/dev/null
for line in $(servers | tr ' ' ','); do
    name=${line%%,*}
    success=$(known "$name" success)
    if [ "$success" = 0 ]; then
        wrong "$name: there is no backup yet"
    elif [ "$(age "$name" success)" -gt "$oldest" ]; then
        wrong "$name: the last backup is $(($(age "$name" success) / 3600)) hours old"
    fi
    # The files themselves, not only what was noted about them.
    found=
    for base in "$BACKUP_DIR/$name"/*/base/*Z; do [ -f "$base/manifest" ] && found=$base; done
    [ "$success" = 0 ] || [ -n "$found" ] || wrong "$name: the files of the backup are gone"
    [ "$(known "$name" failure)" -le "$success" ] || wrong "$name: the last backup failed, see $STATUS_DIR/$name.log"
    [ "$(known "$name" verify-failure)" -le "$(known "$name" verified)" ] \
        || wrong "$name: the last trial restore failed, see $STATUS_DIR/$name.verify.log"
    behind=$(known "$name" archive-behind)
    [ "$behind" = 0 ] || [ $((now - behind)) -lt 300 ] \
        || wrong "$name: for $(((now - behind) / 60)) minutes changes have not reached the archive"
    [ "$(age "$name" seen)" -lt 600 ] || wrong "$name: the database does not answer"
    [ "$(known "$name" list-ok)" = 1 ] || wrong "$name: the list of erased accounts is not up to date"
done
[ "$bad" -ne 0 ] || echo "Backups are in order"
exit "$bad"
