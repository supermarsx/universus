#!/bin/sh
# Does the newest backup really restore? verify.sh <name> <identity file>. Restores
# it with every archived change into /scratch, reads every row of every database,
# and compares the migrations with those noted when the backup was made (BKP-002).
set -eu
. "$(dirname "$0")/common.sh"
here=$(cd "$(dirname "$0")" && pwd)
name=$1 identity=$2
directory=/scratch/verify-$name
rm -rf "$directory" "$directory.reached"
socket=$(mktemp -d)
ends() {
    pg_ctl -D "$directory" -m immediate -w stop >/dev/null 2>&1 || true
    rm -rf "$directory" "$directory.reached" "$socket"
}
trap ends EXIT
trap 'exit 1' HUP INT TERM

base=
for candidate in "$BACKUP_DIR/$name"/*/base/*Z; do
    [ -f "$candidate/manifest" ] || continue
    [ -n "$base" ] && [ "$(field "$candidate/manifest" finished)" -le "$(field "$base/manifest" finished)" ] \
        || base=$candidate
done
[ -n "$base" ] || fail "$name has no backup"
BACKUP_SERVER_NAME=$name "$here/restore-server.sh" --lost --to newest --identity "$identity" \
    --directory "$directory" --system "$(field "$base/manifest" system)"
pg_ctl -D "$directory" -l "$socket/log" -w -o "-c listen_addresses= -c unix_socket_directories=$socket \
    -c hba_file=/etc/universus/pg_hba.conf -c archive_mode=off -c fsync=off" start >/dev/null
unset PGPASSWORD PGPORT
export PGHOST="$socket" PGUSER="${POSTGRES_USER:-postgres}"
while read -r database; do
    # Reads every row, and fails on a damaged page.
    pg_dump -Fc -Z0 -d "$database" </dev/null >/dev/null || fail "$name: $database cannot be read after a restore"
    # The dump on its own, which is the way back from an upgrade. It also finds rows
    # that break the rules of their table.
    psql -X -q -d postgres -c 'DROP DATABASE IF EXISTS trial_of_dump' -c 'CREATE DATABASE trial_of_dump TEMPLATE template0' \
        </dev/null 2>/dev/null
    open_stored "$base/$database.dump.zst.age" "$identity" | pg_restore --exit-on-error -d trial_of_dump \
        || fail "$name: the dump of $database cannot be restored"
done <"$base/databases"
while read -r database expected; do
    found=$(psql -X -At -d "$database" -c "SELECT COUNT(*) FROM universus_schema_migrations" </dev/null)
    [ "$found" -ge "$expected" ] || fail "$name: $database has $found migrations instead of $expected"
    accounts=$(psql -X -At -d "$database" -c "SELECT COUNT(*) FROM users" </dev/null)
    say "$name: $database restored to $(cat "$directory.reached"), $found migrations, $accounts accounts"
done <"$base/steps"
