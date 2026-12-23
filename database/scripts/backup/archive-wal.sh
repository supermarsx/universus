#!/bin/sh
# archive_command of PostgreSQL: $1 is the file, $2 its name. PostgreSQL keeps the
# file and asks again until this succeeds.
set -eu
. "$(dirname "$0")/common.sh"

system=$(pg_controldata "$PGDATA" | sed -n 's/^Database system identifier: *//p')
number "system identifier" "$system"
target=$BACKUP_DIR/${BACKUP_SERVER_NAME:-main}/$system/wal
mkdir -p "$target"
sum=$(digest <"$1")
if [ -f "$target/$2.zst.age" ]; then
    # After a crash PostgreSQL may not know that it was done already.
    [ "$(cat "$target/$2.sha256" 2>/dev/null)" = "$sum" ] && exit 0
    fail "$2 is archived already, with other content; two servers write to one place"
fi
echo "$sum" >"$target/$2.sha256.$$.partial"
mv "$target/$2.sha256.$$.partial" "$target/$2.sha256"
store "$target/$2.zst.age" <"$1"
