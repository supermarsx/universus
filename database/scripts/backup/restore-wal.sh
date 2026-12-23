#!/bin/sh
# restore_command: writes the archived file $1 to $2. An exit code of 1 says that
# there is none, which ends a recovery to the newest state; anything that looks
# damaged ends PostgreSQL instead (code above 125), so that no gap goes unnoticed.
set -u
. "$(dirname "$0")/common.sh"

stored=$RESTORE_ARCHIVE/$1
if [ -f "$stored.zst.age" ]; then
    open_stored "$stored.zst.age" "$RESTORE_IDENTITY" >"$2" || exit 200
    [ "$(digest <"$2")" = "$(cat "$stored.sha256")" ] || exit 201
    exit 0
fi
# The last minute may not have been archived but still be in the old directory.
if [ -n "${RESTORE_OLD_WAL:-}" ] && [ -f "$RESTORE_OLD_WAL/$1" ]; then
    cp "$RESTORE_OLD_WAL/$1" "$2" || exit 202
    exit 0
fi
exit 1
