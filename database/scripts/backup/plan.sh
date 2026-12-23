#!/bin/sh
# For recover.sh and recover.ps1.
#   plan.sh servers    a line "name service" for every server
#   plan.sh owners     the databases of the shards, as the owner of the tables
set -eu
. "$(dirname "$0")/common.sh"
encoded() { printf '%s' "$1" | od -An -v -tx1 | tr -d ' \n' | sed 's/../%&/g'; }
case "${1:-}" in
    servers) servers | cut -d' ' -f1,2 ;;
    owners)
        if [ -n "${SHARD_OWNER_DATABASES:-}" ]; then
            echo "$SHARD_OWNER_DATABASES"
        else
            echo "${SHARD_ID:-shard-1}=postgres://$(encoded "$PGUSER"):$(encoded "$PGPASSWORD")@$PGHOST:$PGPORT/$PGDATABASE${DATABASE_URL_OPTIONS:-}"
        fi
        ;;
    *) fail "usage: plan.sh servers|owners" ;;
esac
