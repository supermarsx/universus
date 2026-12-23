#!/bin/bash
# What the sharding worker runs when staff ask for the migrations of a shard. The
# worker names the database in PG*. A dump is stored first, as at an upgrade, and
# without one nothing is changed (BKP-004).
set -eu
cd "$(dirname "$0")"
. ./common.sh

# The backups of a server have a name; it is the one with this address.
BACKUP_SERVER_NAME=
while read -r name host port; do
    if [ "$host" = "$PGHOST" ] && [ "$port" = "${PGPORT:-5432}" ]; then BACKUP_SERVER_NAME=$name; fi
done <<EOF
$(servers)
EOF
if [ -z "$BACKUP_SERVER_NAME" ] && [ "${MIGRATE_WITHOUT_BACKUP:-}" != yes ]; then
    fail "BACKUP_SERVERS does not name $PGHOST:${PGPORT:-5432}, so its dump has no place. Nothing was changed."
fi
export BACKUP_SERVER_NAME

bash ./before-migration.sh
sh ../migrate-db.sh
