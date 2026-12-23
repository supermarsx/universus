#!/bin/sh
# Puts the dump from before an upgrade in the place of the database. The database
# as it is now stays, as <name>_before_rollback; settling reads what happened since
# from it. PostgreSQL has to run and the services have to be stopped.
#   rollback-server.sh <address> --identity FILE [--dump FILE]
set -eu
. "$(dirname "$0")/common.sh"
here=$(cd "$(dirname "$0")" && pwd)
export PGHOST="${1:?the address of the server}" PGPORT=5432 PGUSER="${POSTGRES_USER:-postgres}" PGPASSWORD="${POSTGRES_PASSWORD:?}"
database=${POSTGRES_DB:-universus_rpg}
shift
identity= dump=
while [ $# -ge 2 ]; do
    case "$1" in
        --identity) identity=$2 ;;
        --dump) dump=$2 ;;
        *) fail "unknown option $1" ;;
    esac
    shift 2
done
[ -r "$identity" ] || fail "--identity must name a file that can be read"
ask() { psql -X -At -v ON_ERROR_STOP=1 -d "$1" -c "$2" </dev/null; }
pg_isready -q -t 60 -d postgres || fail "$PGHOST does not answer"
system=$(ask postgres "SELECT system_identifier FROM pg_control_system()")
if [ -z "$dump" ]; then
    for file in "$BACKUP_DIR/${BACKUP_SERVER_NAME:-main}/$system/before-migration/"*-"$database.dump.zst.age"; do
        # Taken between two tries of an upgrade, so half of it is in there.
        case "$file" in *Z-unfinished-step-*) continue ;; esac
        [ -f "$file" ] && dump=$file
    done
fi
[ -f "$dump" ] || fail "there is no dump from before an upgrade of $database"
stamp=$(basename "$dump" | cut -d- -f1)
at=$(echo "$stamp" | sed 's/^\(....\)\(..\)\(..\)T\(..\)\(..\)\(..\)Z$/\1-\2-\3T\4:\5:\6Z/')
seconds_of "$at" >/dev/null || fail "the name of $dump does not start with a time"
others=$(ask postgres "SELECT COUNT(*) FROM pg_stat_activity WHERE datname = '$database' AND usename = 'universus_service'")
[ "$others" = 0 ] || fail "$others connections of services are open; stop the services first"
old=${database}_before_rollback
if [ "$(ask postgres "SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname = '$old')")" = t ]; then
    if [ "$(ask "$database" "SELECT to_regclass('universus_recovery.restore') IS NOT NULL")" = t ] \
        && [ "$(ask "$database" "SELECT EXISTS (SELECT 1 FROM universus_recovery.restore WHERE released_at IS NULL)")" = t ]; then
        say "$database was rolled back already"
        exit 0
    fi
    fail "$old is left from an earlier rollback; delete it with recover.sh clean first"
fi
# Older ones belong to another upgrade.
[ $(($(date +%s) - $(seconds_of "$at"))) -lt 172800 ] \
    || fail "the newest dump is from $at; use recover.sh restore instead"

new=${database}_rolled_back
say "Restoring $dump"
ask postgres "DROP DATABASE IF EXISTS \"$new\"" >/dev/null 2>&1
ask postgres "CREATE DATABASE \"$new\" TEMPLATE template0 OWNER \"$PGUSER\"" >/dev/null
open_stored "$dump" "$identity" | pg_restore --exit-on-error -d "$new" || fail "the dump cannot be restored; nothing was changed"
psql -X -q -v ON_ERROR_STOP=1 -d "$new" -v to="$at" -v until="$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    -f "$here/mark-restored.sql" </dev/null
psql -X -q -v ON_ERROR_STOP=1 -d postgres -v now="$database" -v old="$old" -v new="$new" <<'SQL'
BEGIN;
ALTER DATABASE :"now" RENAME TO :"old";
ALTER DATABASE :"new" RENAME TO :"now";
SELECT 'ALTER ROLE universus_service NOLOGIN'
WHERE EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_service') \gexec
COMMIT;
SQL
say "$database is as it was at $at. The services stay locked out until recovery settle, check and release."
