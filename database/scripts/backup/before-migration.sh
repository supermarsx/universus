#!/bin/sh
# Runs before migrate-db.sh, as the owner. If the upgrade would change a database
# that is in use, a dump of it is stored first, and without one there is no upgrade
# (BKP-004). recover.sh rollback goes back to such a dump.
set -eu
. "$(dirname "$0")/common.sh"

ask() { psql -X -At -v ON_ERROR_STOP=1 -c "$1"; }
wait_seconds=${MIGRATION_WAIT_SECONDS:-60}
number MIGRATION_WAIT_SECONDS "$wait_seconds"
pg_isready -q -t "$wait_seconds" || fail "PostgreSQL does not answer"

[ "$(ask "SELECT to_regclass('public.universus_schema_migrations') IS NOT NULL")" = t ] || {
    say "A new database, nothing to keep"; exit 0; }
steps=${MIGRATION_SQL_DIR:-/opt/universus/database/sql/steps}
applied=$(ask "SELECT version FROM universus_schema_migrations ORDER BY version")
last=$(echo "$applied" | tail -n 1)
[ -n "$last" ] || { say "The first migration of this database did not finish; nothing to keep"; exit 0; }
pending=0
for file in "$steps"/*.sql; do
    version=$(basename "$file" | sed 's/_.*//; s/^0*//')
    # Without -q: that stops reading, and with pipefail the broken pipe of echo would
    # then count a step as pending that is applied.
    echo "$applied" | grep -x "${version:-0}" >/dev/null || pending=$((pending + 1))
done
[ "$pending" -gt 0 ] || { say "No step is pending"; exit 0; }

if [ "${MIGRATE_WITHOUT_BACKUP:-}" = "yes" ]; then
    say "WARNING: $pending steps follow without a dump, as MIGRATE_WITHOUT_BACKUP says"
    exit 0
fi
is_on || fail "$pending steps are pending and this database has data, but backups are not set up.
Set BACKUP_ENCRYPTION_RECIPIENT (docs/DEPLOYMENT.md, Backups). For a database that may be lost,
run this once with MIGRATE_WITHOUT_BACKUP=yes."

system=$(ask "SELECT system_identifier FROM pg_control_system()")
number "system identifier" "$system"
directory=$BACKUP_DIR/${BACKUP_SERVER_NAME:-main}/$system/before-migration
mkdir -p "$directory"
# A second try after an upgrade that stopped half way: keep this state too, but the
# way back leads to the dump from before the first try.
unfinished=
[ "$(ask "SELECT EXISTS (
        SELECT 1 FROM universus_schema_migration_attempts AS step
        JOIN universus_schema_migration_runs AS run USING (runner_id)
        WHERE step.status = 'applied' AND run.status <> 'applied'
          AND run.started_at > (SELECT COALESCE(max(started_at), '-infinity')
                                FROM universus_schema_migration_runs WHERE status = 'applied'))")" = f ] \
    || unfinished=unfinished-
name=$(date -u +%Y%m%dT%H%M%SZ)-${unfinished}step-$last-$PGDATABASE
say "$pending steps are pending. Storing $name first"
pg_dump -Fc | store "$directory/$name.dump.zst.age" || fail "the dump failed; nothing was changed"
say "Stored $directory/$name.dump.zst.age ($(stat -c %s "$directory/$name.dump.zst.age") bytes)"
