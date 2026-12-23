#!/bin/sh
# Creates or updates universus_backup, which reads everything and changes nothing.
# Runs after the migrations, as the owner of the tables.
set -eu
. "$(dirname "$0")/common.sh"
is_on || { say "Backups are off, so there is no role for them"; exit 0; }
: "${BACKUP_DATABASE_PASSWORD:?BACKUP_DATABASE_PASSWORD must be set when BACKUP_ENCRYPTION_RECIPIENT is}"
[ "${#BACKUP_DATABASE_PASSWORD}" -ge 16 ] || fail "BACKUP_DATABASE_PASSWORD must have at least 16 characters"
export BACKUP_DATABASE_PASSWORD

psql -X -q -v ON_ERROR_STOP=1 <<'SQL'
\getenv password BACKUP_DATABASE_PASSWORD
BEGIN;
SET client_min_messages = warning;
SELECT pg_advisory_xact_lock(hashtext('universus_backup')) \g /dev/null
SELECT 'CREATE ROLE universus_backup'
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_backup') \gexec
ALTER ROLE universus_backup LOGIN REPLICATION NOSUPERUSER NOCREATEDB NOCREATEROLE NOBYPASSRLS
    INHERIT PASSWORD :'password';
GRANT pg_read_all_data, pg_monitor TO universus_backup;
COMMIT;
-- Only to close a segment of the log in time. The service does it from here.
\connect postgres
GRANT EXECUTE ON FUNCTION pg_switch_wal() TO universus_backup;
SQL
say "Backups sign in as universus_backup"
