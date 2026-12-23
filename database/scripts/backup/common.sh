# Shared by the scripts of this directory. They run in the database image.
#
# /backup/<server>/<system id>/wal/                 every change, archived within a minute
# /backup/<server>/<system id>/base/<time>/         one whole copy a day, with a dump per database
# /backup/<server>/<system id>/erasures/            who was erased, so that a restore repeats it
# /backup/<server>/<system id>/before-migration/    a dump from just before each upgrade
# /backup/status/                                   what the backup service last did
#
# Everything there is compressed and then encrypted with age. This machine needs
# only the public keys for that. A name without ".partial" is a finished file.

set -o pipefail
umask 077

BACKUP_DIR=${BACKUP_DIR:-/backup}
RECIPIENTS=${BACKUP_ENCRYPTION_RECIPIENT:-}
STATUS_DIR=$BACKUP_DIR/status

say() { echo "$(date -u +%Y-%m-%dT%H:%M:%SZ) $*"; }
fail() { say "ERROR: $*" >&2; exit 1; }

is_on() { [ -n "$RECIPIENTS" ]; }

valid_name() {
    case "$1" in ''|*[!a-z0-9-]*|-*) return 1 ;; esac
}

# stdin -> $1, which appears only when it is complete and on disk.
store() {
    target=$1
    set --
    old_ifs=$IFS
    IFS=', '
    for recipient in $RECIPIENTS; do set -- "$@" -r "$recipient"; done
    IFS=$old_ifs
    [ $# -gt 0 ] || { echo "BACKUP_ENCRYPTION_RECIPIENT is empty" >&2; return 1; }
    partial=$target.$$.partial
    if zstd -q -T0 -c | age "$@" >"$partial" && sync "$partial" \
        && mv "$partial" "$target" && sync "$(dirname "$target")"; then
        return 0
    fi
    rm -f "$partial"
    return 1
}

# $1 -> stdout, with the identity (private key) in $2.
# age says for every file that a quantum computer could open it; only what else it
# says is of interest.
open_stored() {
    said=$(mktemp)
    age -d -i "$2" "$1" 2>"$said" | zstd -q -d -c && set -- 0 || set -- 1
    grep -v 'pq-warning' "$said" >&2 || true
    rm -f "$said"
    return "$1"
}

digest() { sha256sum | cut -d' ' -f1; }

# A whole number, or the script ends.
number() {
    case "$2" in ''|*[!0-9]*) fail "$1 must be a whole number, not \"$2\"" ;; esac
}

field() { sed -n "s/^$2=//p" "$1" | head -n 1; }

# "main=database shard-2=database-shard-2:5433" -> lines "name host port"
servers() {
    for entry in $(echo "${BACKUP_SERVERS:-main=database}" | tr ',' ' '); do
        name=${entry%%=*}
        address=${entry#*=}
        valid_name "$name" && [ "$name" != status ] && [ "$address" != "$entry" ] \
            || fail "BACKUP_SERVERS must be a list like main=database,shard-2=database-shard-2"
        port=5432
        case "$address" in *:*) port=${address##*:}; address=${address%:*} ;; esac
        echo "$name $address $port"
    done
}

# "1/3000060" -> "0000000103000060", which sorts as text.
position_of() {
    IFS=/ read -r high low
    printf '%08X%08X\n' "0x$high" "0x$low"
}

is_before() { expr "x$1" \< "x$2" >/dev/null; }

# "2026-12-22T18:30:00Z", with or without a fraction -> seconds since 1970
seconds_of() {
    whole=$(echo "$1" | sed -n 's/^\([0-9]\{4\}-[0-9][0-9]-[0-9][0-9]\)T\([0-9][0-9]:[0-9][0-9]:[0-9][0-9]\)\(\.[0-9]*\)\{0,1\}Z$/\1 \2/p')
    [ -n "$whole" ] && date -u -d "$whole" +%s
}
