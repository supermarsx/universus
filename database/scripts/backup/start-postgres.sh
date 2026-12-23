#!/bin/sh
# Starts PostgreSQL with archiving if backups are set up, and with TLS if there is
# a certificate. Further arguments go to postgres.
set -eu
. "$(dirname "$0")/common.sh"
umask 022

hba=/etc/universus/pg_hba.conf
set -- "$@" -c wal_level=replica -c max_wal_senders=5
if is_on; then
    valid_name "${BACKUP_SERVER_NAME:-main}" || fail "BACKUP_SERVER_NAME: lower case letters, digits and - only"
    seconds=${BACKUP_ARCHIVE_SECONDS:-60}
    number BACKUP_ARCHIVE_SECONDS "$seconds"
    [ "$seconds" -gt 0 ] || fail "BACKUP_ARCHIVE_SECONDS must not be 0"
    # wal_keep_size: a base backup must still find the changes made during it.
    set -- "$@" -c archive_mode=on -c "archive_timeout=$seconds" -c wal_keep_size=512MB \
        -c 'archive_command=/opt/universus/database/scripts/backup/archive-wal.sh "%p" "%f"'
else
    say "WARNING: BACKUP_ENCRYPTION_RECIPIENT is empty, so nothing is backed up" >&2
    set -- "$@" -c archive_mode=off
fi
if [ -n "${DATABASE_TLS_CERT_FILE:-}" ]; then
    # PostgreSQL insists on a key that belongs to it and that nobody else can read.
    install -d -o postgres -g postgres -m 700 /run/universus-tls
    install -o postgres -g postgres -m 600 "${DATABASE_TLS_KEY_FILE:?}" /run/universus-tls/server.key
    install -o postgres -g postgres -m 644 "$DATABASE_TLS_CERT_FILE" /run/universus-tls/server.crt
    hba=/etc/universus/pg_hba.tls.conf
    set -- "$@" -c ssl=on -c ssl_min_protocol_version=TLSv1.2 \
        -c ssl_cert_file=/run/universus-tls/server.crt -c ssl_key_file=/run/universus-tls/server.key
fi
exec docker-entrypoint.sh postgres -c "hba_file=$hba" "$@"
