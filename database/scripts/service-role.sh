#!/bin/sh
# Creates or updates universus_service, the login role of the services. It is a
# member of universus_app, so it owns no table: it cannot change the staff audit
# log, a table or a migration record. Run it after the migrations, as the owner:
#
#   DATABASE_SERVICE_PASSWORD=... PGDATABASE=... PGUSER=... database/scripts/service-role.sh
#
# It can run any number of times; the password is then the new one.
set -eu

role=universus_service
: "${DATABASE_SERVICE_PASSWORD:?DATABASE_SERVICE_PASSWORD must be set}"
export DATABASE_SERVICE_PASSWORD
case "$DATABASE_SERVICE_PASSWORD" in
    *[!A-Za-z0-9._~-]*)
        echo "DATABASE_SERVICE_PASSWORD may contain letters, digits and . _ ~ - only, because it becomes part of an address" >&2
        exit 1
        ;;
esac
if [ "${#DATABASE_SERVICE_PASSWORD}" -lt 16 ]; then
    echo "DATABASE_SERVICE_PASSWORD must have at least 16 characters" >&2
    exit 1
fi
if [ "${PGUSER:-}" = "$role" ]; then
    echo "run this as the owner of the tables, not as $role" >&2
    exit 1
fi

# scripts/backup/recover.sh opens the game again after a restore.
ask() { psql -X -At -v ON_ERROR_STOP=1 -c "$1"; }
waiting=$(ask "SELECT to_regclass('universus_recovery.restore') IS NOT NULL")
if [ "$waiting" = t ]; then
    waiting=$(ask "SELECT EXISTS (SELECT 1 FROM universus_recovery.restore WHERE released_at IS NULL)")
fi
if [ "$waiting" != f ]; then
    echo "This database was restored and is not settled yet, so no service may use it: payments and" >&2
    echo "mails could be made twice, and erased accounts are back. Go on with scripts/backup/recover.sh" >&2
    exit 1
fi

psql -X -q -v ON_ERROR_STOP=1 -v role="$role" <<'SQL'
\getenv password DATABASE_SERVICE_PASSWORD
BEGIN;
SET client_min_messages = warning;
SELECT pg_advisory_xact_lock(hashtext('universus_service')) \g /dev/null
SELECT format('CREATE ROLE %I', :'role')
WHERE NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = :'role') \gexec
-- Without a superuser PostgreSQL refuses even to name these rights. So they are only
-- named if the role has one; whoever may not take it away then fails here.
SELECT format('ALTER ROLE %I NOSUPERUSER NOCREATEDB NOREPLICATION NOBYPASSRLS', rolname)
FROM pg_roles
WHERE rolname = :'role' AND (rolsuper OR rolcreatedb OR rolreplication OR rolbypassrls) \gexec
ALTER ROLE :"role" LOGIN NOCREATEROLE INHERIT PASSWORD :'password';
GRANT universus_app TO :"role";
COMMIT;
SQL
echo "The services sign in as $role"
