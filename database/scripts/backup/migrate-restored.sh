#!/bin/sh
# Brings every restored database of this server to the steps of this image.
set -eu
. "$(dirname "$0")/common.sh"
export PGHOST="${1:?the address of the server}" PGPORT=5432 PGUSER="${POSTGRES_USER:-postgres}" PGPASSWORD="${POSTGRES_PASSWORD:?}"
ask() { psql -X -At -v ON_ERROR_STOP=1 -d "$1" -c "$2" </dev/null; }
pg_isready -q -t 60 -d postgres || fail "$PGHOST does not answer"
found=
for database in $(ask postgres "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate"); do
    [ "$(ask "$database" "SELECT to_regclass('universus_recovery.restore') IS NOT NULL")" = t ] || continue
    [ "$(ask "$database" "SELECT EXISTS (SELECT 1 FROM universus_recovery.restore WHERE released_at IS NULL)")" = t ] || continue
    found=1
    PGDATABASE=$database "$(dirname "$0")/../migrate-db.sh" | tail -n 1
done
[ -n "$found" ] || fail "no database on $PGHOST waits after a restore"
