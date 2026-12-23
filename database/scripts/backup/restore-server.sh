#!/bin/sh
# Restores one server from its backups into a directory. PostgreSQL must not run on
# that directory. recover.sh and recover.ps1 call this for every server.
#
#   --to 2026-12-22T18:30:00Z | newest   the moment, in UTC
#   --identity FILE     the private key
#   --directory DIR     default: where the database lives ($PGDATA)
#   --lost              a second copy for looking things up: takes no part in the
#                       archive and is not marked as restored
#   --lost-until TIME   when the services stopped; default: now
#   --discard-old       do not keep a copy of what is in the directory now
#   --timeline N        a history given up by an earlier restore; default: the last
#   --system ID         if the archive holds more than one database of this name
set -eu
. "$(dirname "$0")/common.sh"
here=$(cd "$(dirname "$0")" && pwd)

to= identity= directory=${PGDATA:-/var/lib/postgresql/data} is_lost= discard= timeline= system=
lost_until=$(date -u +%Y-%m-%dT%H:%M:%SZ)
while [ $# -gt 0 ]; do
    case "$1" in
        --lost) is_lost=1; shift; continue ;;
        --discard-old) discard=1; shift; continue ;;
    esac
    [ $# -ge 2 ] || fail "$1 needs a value"
    case "$1" in
        --to) to=$2 ;;
        --identity) identity=$2 ;;
        --directory) directory=$2 ;;
        --lost-until) lost_until=$2 ;;
        --timeline) timeline=$2 ;;
        --system) system=$2 ;;
        *) fail "unknown option $1" ;;
    esac
    shift 2
done
name=${BACKUP_SERVER_NAME:-main}
[ -r "$identity" ] || fail "--identity must name a file that can be read"
seconds_of "$lost_until" >/dev/null || fail "--lost-until must look like 2026-12-22T18:30:00Z"
if [ "$to" = newest ]; then
    limit=$(date +%s)
else
    limit=$(seconds_of "$to") || fail "--to must look like 2026-12-22T18:30:00Z, or be newest"
fi

if [ "$(id -u)" = 0 ]; then
    # Only the server user goes on, and only it can read its copy of the key.
    copy=$(mktemp -d)
    trap 'rm -rf "$copy"' EXIT
    cat "$identity" >"$copy/identity"
    mkdir -p "$directory" /scratch
    chown postgres:postgres "$copy" "$copy/identity" /scratch "$directory"
    set -- --to "$to" --identity "$copy/identity" --directory "$directory" --lost-until "$lost_until"
    [ -z "$is_lost" ] || set -- "$@" --lost
    [ -z "$discard" ] || set -- "$@" --discard-old
    [ -z "$timeline" ] || set -- "$@" --timeline "$timeline"
    [ -z "$system" ] || set -- "$@" --system "$system"
    gosu postgres "$0" "$@"
    exit
fi

# Everything is checked before anything is touched.
if [ -z "$system" ]; then
    for candidate in "$BACKUP_DIR/$name"/*/base/*Z; do
        [ -f "$candidate/manifest" ] || continue
        found=$(field "$candidate/manifest" system)
        [ -z "$system" ] || [ "$system" = "$found" ] \
            || fail "$name has backups of two databases, $system and $found; choose with --system"
        system=$found
    done
fi
[ -n "$system" ] || fail "there is no backup of $name in $BACKUP_DIR"
root=$BACKUP_DIR/$name/$system
export RESTORE_ARCHIVE="$root/wal" RESTORE_IDENTITY="$identity" RESTORE_OLD_WAL=

if [ -z "$timeline" ]; then
    timeline=1
    for file in "$root"/wal/*.history.zst.age "$root"/base/*Z/manifest; do
        [ -f "$file" ] || continue
        case "$file" in
            */manifest) number_found=$(field "$file" timeline) ;;
            *) number_found=$((0x$(basename "$file" .history.zst.age))) ;;
        esac
        [ "$number_found" -le "$timeline" ] || timeline=$number_found
    done
fi
number --timeline "$timeline"
# Lines "parent position": how far each earlier timeline belongs to this one.
history=
file=$root/wal/$(printf '%08X' "$timeline").history.zst.age
if [ -f "$file" ]; then
    history=$(open_stored "$file" "$identity" | sed -n 's/^\([0-9][0-9]*\)[[:space:]]*\([0-9A-F]*\/[0-9A-F]*\).*/\1 \2/p') \
        || fail "the private key does not open $file"
elif [ "$timeline" -gt 1 ]; then
    fail "the archive has no history of timeline $timeline"
fi

base=
for candidate in "$root"/base/*Z; do
    [ -f "$candidate/manifest" ] || continue
    [ "$(field "$candidate/manifest" finished)" -le "$limit" ] || continue
    from=$(field "$candidate/manifest" timeline)
    if [ "$from" != "$timeline" ]; then
        fork=$(echo "$history" | sed -n "s/^$from //p" | head -n 1)
        [ -n "$fork" ] || continue
        is_before "$(field "$candidate/manifest" end)" "$(echo "$fork" | position_of)" || continue
    fi
    base=$candidate
done
[ -n "$base" ] || fail "there is no base backup of $name from before $to"
say "$name: restoring to $to from $base, timeline $timeline"
(cd "$base" && sha256sum -c SHA256SUMS >/dev/null) || fail "$base is damaged"
open_stored "$base/roles.sql.zst.age" "$identity" >/dev/null 2>&1 \
    || fail "the private key does not open $base"

# PostgreSQL takes a file that is not there for the end of the archive, so a gap
# would pass as "the newest state".
last=
for position in $(ls "$root/wal" | sed -n 's/^[0-9A-F]\{8\}\([0-9A-F]\{16\}\)\.zst\.age$/\1/p' | sort -u); do
    ! is_before "$position" "$(field "$base/manifest" first_wal | cut -c 9-)" || continue
    segment=$((0x${position%????????} * 256 + 0x${position#????????}))
    if [ -n "$last" ] && [ "$segment" -ne $((last + 1)) ]; then
        said="$name: the archive has a gap before segment $position"
        [ "$to" != newest ] || fail "$said. Changes from after the gap cannot be used; choose a --to from before it"
        say "WARNING: $said" >&2
    fi
    last=$segment
done

if [ -f "$directory/PG_VERSION" ]; then
    old_system=$(pg_controldata "$directory" | sed -n 's/^Database system identifier: *//p')
    if [ -n "$is_lost" ]; then
        fail "$directory is in use"
    fi
    kept=/scratch/old-$name-$(date -u +%Y%m%dT%H%M%SZ)
    if [ -n "$discard" ]; then
        mkdir "$kept"
        [ ! -d "$directory/pg_wal" ] || cp -a "$directory/pg_wal" "$kept/"
    else
        cp -a "$directory" "$kept"
    fi
    sync
    say "$name: what was there is in $kept${discard:+ (only its last changes)}"
    [ "$old_system" != "$system" ] || RESTORE_OLD_WAL=$kept/pg_wal
elif [ -n "$is_lost" ] && [ -f "${PGDATA:-/nonexistent}/PG_VERSION" ] \
    && [ "$(pg_controldata "$PGDATA" | sed -n 's/^Database system identifier: *//p')" = "$system" ]; then
    # The volume survived, and with it what was not archived yet.
    RESTORE_OLD_WAL=$PGDATA/pg_wal
else
    # A repeated restore: the first one kept it.
    for candidate in /scratch/old-"$name"-*; do
        [ -d "$candidate/pg_wal" ] && RESTORE_OLD_WAL=$candidate/pg_wal
    done
fi
mkdir -p "$directory"
find "$directory" -mindepth 1 -delete
chmod 700 "$directory"
open_stored "$base/base.tar.zst.age" "$identity" | tar -xf - -C "$directory"
touch "$directory/recovery.signal"

export PGDATA="$directory" PGUSER="${POSTGRES_USER:-postgres}"
socket=$(mktemp -d)
log=$socket/log
# Nobody can connect from outside until this script is done.
set -- -c listen_addresses= -c "unix_socket_directories=$socket" -c hba_file=/etc/universus/pg_hba.conf \
    -c "restore_command='$here/restore-wal.sh \"%f\" \"%p\"'" -c "recovery_target_timeline=$timeline" \
    -c recovery_target_action=promote -c max_wal_senders=5
if [ "$to" != newest ]; then
    # This setting knows no "Z".
    set -- "$@" -c "recovery_target_time='$(echo "$to" | sed 's/T/ /; s/Z$/+00/')'"
fi
if [ -z "$is_lost" ] && is_on; then
    set -- "$@" -c archive_mode=on -c "archive_command='$here/archive-wal.sh \"%p\" \"%f\"'"
else
    set -- "$@" -c archive_mode=off
fi
ends() {
    pg_ctl -D "$directory" -m fast -w stop >/dev/null 2>&1 || true
    rm -rf "$socket"
}
trap ends EXIT
trap 'exit 1' HUP INT TERM
unreached() {
    tail -n 15 "$log" >&2
    ends_at=$(sed -n 's/.*last completed transaction was at log time //p' "$log" | tail -n 1)
    fail "$name: the recovery did not reach $to. The last change in its archive is from ${ends_at:-an unknown time}; choose a moment before that"
}
unset PGPASSWORD PGHOST PGPORT
ask() { psql -X -At -v ON_ERROR_STOP=1 -h "$socket" -d "$1" -c "$2" </dev/null; }
pg_ctl -D "$directory" -l "$log" -w -t 86400 -o "$*" start >/dev/null || unreached
until [ "$(ask postgres "SELECT NOT pg_is_in_recovery()" 2>/dev/null)" = t ]; do
    pg_ctl -D "$directory" status >/dev/null || unreached
    sleep 1
done
reached=$(ask postgres "SELECT to_char(pg_last_xact_replay_timestamp() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')")
[ -n "$reached" ] || reached=$(date -u -d "@$(field "$base/manifest" finished)" +%Y-%m-%dT%H:%M:%SZ)

# The password may have been another one at that time.
[ -n "$is_lost" ] || : "${POSTGRES_PASSWORD:?}"
export POSTGRES_PASSWORD="${POSTGRES_PASSWORD:-}"
psql -X -q -v ON_ERROR_STOP=1 -h "$socket" -d postgres -v owner="$PGUSER" <<'SQL'
\getenv password POSTGRES_PASSWORD
SELECT format('ALTER ROLE %I PASSWORD %L', :'owner', :'password') WHERE :'password' <> '' \gexec
SELECT 'ALTER ROLE universus_service NOLOGIN'
WHERE EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_service') \gexec
SQL
if [ -n "$is_lost" ]; then
    # app-admin-api asks for it: what came after that is not known.
    for database in $(ask postgres "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate"); do
        ask "$database" "CREATE SCHEMA IF NOT EXISTS universus_recovery;
            CREATE TABLE IF NOT EXISTS universus_recovery.reached (at TIMESTAMPTZ NOT NULL);
            TRUNCATE universus_recovery.reached;
            INSERT INTO universus_recovery.reached VALUES ('$reached')" >/dev/null
    done
    echo "$reached" >"$directory.reached"
    say "$name: the newest state that can be restored is from $reached"
    exit 0
fi

erased=$socket/erased
: >"$erased"
for file in "$root"/erasures/*.age; do
    [ -f "$file" ] || continue
    open_stored "$file" "$identity" >>"$erased"
done
sort -u "$erased" >"$erased.once"
[ "$to" != newest ] || to=$reached
for database in $(ask postgres "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate"); do
    [ "$(ask "$database" "SELECT to_regclass('public.universus_schema_migrations') IS NOT NULL")" = t ] || continue
    psql -X -q -v ON_ERROR_STOP=1 -h "$socket" -d "$database" -v to="$to" -v until="$lost_until" \
        -f "$here/mark-restored.sql" <"$erased.once"
done
say "$name: restored to $to (last change $reached). The services stay locked out until recovery settle, check and release."
