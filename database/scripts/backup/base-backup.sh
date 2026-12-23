#!/bin/sh
# One whole copy of one server: base-backup.sh <name> <host> <port>. The last line
# it prints is the directory it made. After a failure there is none.
set -eu
. "$(dirname "$0")/common.sh"
name=$1
export PGHOST="$2" PGPORT="$3" PGUSER=universus_backup PGPASSWORD="${BACKUP_DATABASE_PASSWORD:?}"

ask() { psql -X -At -F ' ' -v ON_ERROR_STOP=1 -d "$1" -c "$2" </dev/null; }
system=$(ask postgres "SELECT system_identifier FROM pg_control_system()")
number "system identifier" "$system"
stamp=$(date -u +%Y%m%dT%H%M%SZ)
parent=$BACKUP_DIR/$name/$system/base
work=$parent/$stamp.partial
mkdir -p "$parent"
rm -rf "$parent"/*.partial
mkdir "$work"
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM

started=$(date +%s)
# What is needed from the archive starts here or later.
first_wal=$(ask postgres "SELECT pg_walfile_name(pg_current_wal_lsn())")
timeline=$(ask postgres "SELECT timeline_id FROM pg_control_checkpoint()")
pg_basebackup -D - -Ft -X fetch -c fast --no-password | store "$work/base.tar.zst.age"
# It can be restored to any time after this moment by the clock of the server.
finished=$(ask postgres "SELECT CEIL(EXTRACT(EPOCH FROM clock_timestamp()))::BIGINT")
end=$(ask postgres "SELECT pg_current_wal_lsn()" | position_of)

pg_dumpall --roles-only --no-role-passwords --no-password | store "$work/roles.sql.zst.age"
ask postgres "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate ORDER BY 1" \
    >"$work/databases"
: >"$work/steps"
while read -r database; do
    pg_dump -Fc --no-password -d "$database" </dev/null | store "$work/$database.dump.zst.age"
    if [ "$(ask "$database" "SELECT to_regclass('public.universus_schema_migrations') IS NOT NULL")" = t ]; then
        echo "$database $(ask "$database" "SELECT COUNT(*) FROM universus_schema_migrations")" >>"$work/steps"
    fi
done <"$work/databases"
(cd "$work" && sha256sum ./*.age >SHA256SUMS)
cat >"$work/manifest" <<END
server=$name
system=$system
timeline=$timeline
first_wal=$first_wal
end=$end
started=$started
finished=$finished
bytes=$(du -sk "$work" | awk '{print $1 * 1024}')
END
sync
mv "$work" "$parent/$stamp"
trap - EXIT
echo "$parent/$stamp"
