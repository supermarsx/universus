#!/bin/sh
# The backup service: a whole copy of every server each day, a trial restore of it,
# the list of erased accounts each minute, and what Prometheus needs to know on
# port 9187. `check.sh` answers whether all is well.
set -eu
. "$(dirname "$0")/common.sh"
here=$(cd "$(dirname "$0")" && pwd)
web=$(mktemp -d)
httpd -p 9187 -h "$web"
trap 'kill $(jobs -p) 2>/dev/null; exit 0' INT TERM

if ! is_on; then
    say "WARNING: BACKUP_ENCRYPTION_RECIPIENT is empty. NOTHING IS BACKED UP."
    printf '# TYPE universus_backup_enabled gauge\nuniversus_backup_enabled 0\n' >"$web/metrics"
    while :; do sleep 3600 & wait $!; done
fi
: "${BACKUP_DATABASE_PASSWORD:?}"
every=${BACKUP_INTERVAL_HOURS:-24}
number BACKUP_INTERVAL_HOURS "$every"
[ "$every" -ge 1 ] || fail "BACKUP_INTERVAL_HOURS must not be 0"
servers >/dev/null
mkdir -p "$STATUS_DIR"
export PGUSER=universus_backup PGPASSWORD="$BACKUP_DATABASE_PASSWORD" PGCONNECT_TIMEOUT=10

note() { echo "$3" >"$STATUS_DIR/$1.$2.partial" && mv "$STATUS_DIR/$1.$2.partial" "$STATUS_DIR/$1.$2"; }
known() { cat "$STATUS_DIR/$1.$2" 2>/dev/null || echo 0; }

# One line per erased account, in a new file whenever there is a new one.
erasures() {
    list=$(mktemp)
    for database in $(psql -X -At -v ON_ERROR_STOP=1 -d postgres \
        -c "SELECT datname FROM pg_database WHERE datallowconn AND NOT datistemplate"); do
        [ "$(psql -X -At -v ON_ERROR_STOP=1 -d "$database" \
            -c "SELECT to_regclass('public.privacy_erasure_executions') IS NOT NULL")" = t ] || continue
        psql -X -q -v ON_ERROR_STOP=1 -d "$database" -c "COPY (
            SELECT universe_id, user_id, request_id, EXTRACT(EPOCH FROM completed_at)::BIGINT
            FROM privacy_erasure_executions ORDER BY 1, 2) TO STDOUT WITH (FORMAT csv)" >>"$list" \
            || { rm -f "$list"; return 1; }
    done
    sum="$system $(digest <"$list")"
    if [ -s "$list" ] && [ "$(known "$name" erasures)" != "$sum" ]; then
        mkdir -p "$BACKUP_DIR/$name/$system/erasures"
        store "$BACKUP_DIR/$name/$system/erasures/$(date -u +%Y%m%dT%H%M%SZ).csv.zst.age" <"$list" \
            || { rm -f "$list"; return 1; }
        note "$name" erasures "$sum"
        say "$name: stored the list of $(wc -l <"$list") erased accounts"
    fi
    rm -f "$list"
}

# How many finished segments wait for the archive, whether the last try failed, when
# the last one succeeded, and how much the open segment holds. The last file can also
# be the history of a timeline, which is not a segment.
archive() {
    psql -X -At -F ' ' -v ON_ERROR_STOP=1 -d postgres -c "
        SELECT CASE WHEN last_archived_wal ~ '^[0-9A-F]{24}' THEN
                   GREATEST(0, (pg_current_wal_lsn() - '0/0')::BIGINT / size
                       - ('x' || substr(last_archived_wal, 9, 8))::BIT(32)::BIGINT * (4294967296 / size)
                       - ('x' || substr(last_archived_wal, 17, 8))::BIT(32)::BIGINT - 1)
               ELSE 0 END,
               (last_failed_time IS NOT NULL
                AND last_failed_time > COALESCE(last_archived_time, '-infinity'))::INT,
               COALESCE(EXTRACT(EPOCH FROM last_archived_time)::BIGINT, 0),
               (pg_current_wal_lsn() - '0/0')::BIGINT % size
        FROM pg_stat_archiver,
             (SELECT setting::BIGINT AS size FROM pg_settings WHERE name = 'wal_segment_size') AS wal"
}

# archive_timeout counts for nothing in the first five minutes after a start of
# PostgreSQL, so an open segment that is due is closed from here. A database where
# nothing happens writes a few hundred bytes, which are not worth a file.
close_segment() {
    [ $((now - archived)) -ge "${BACKUP_ARCHIVE_SECONDS:-60}" ] && [ "$open" -gt 16384 ] || return 0
    psql -X -At -v ON_ERROR_STOP=1 -d postgres -c "SELECT pg_switch_wal()" >/dev/null
}

daily() {
    note "$name" tried "$(date +%s)"
    say "$name: whole backup"
    if "$here/base-backup.sh" "$name" "$PGHOST" "$PGPORT" >"$STATUS_DIR/$name.log" 2>&1; then
        directory=$(tail -n 1 "$STATUS_DIR/$name.log")
        note "$name" success "$(date +%s)"
        note "$name" bytes "$(field "$directory/manifest" bytes)"
        note "$name" timeline "$(field "$directory/manifest" system) $(field "$directory/manifest" timeline)"
        say "$name: stored $directory"
        "$here/prune.sh" "$(dirname "$(dirname "$directory")")" || note "$name" failure "$(date +%s)"
    else
        note "$name" failure "$(date +%s)"
        say "ERROR: $name: the backup failed: $(tail -n 5 "$STATUS_DIR/$name.log")" >&2
        return 0
    fi
    [ -n "${BACKUP_VERIFY_IDENTITY_FILE:-}" ] && [ -s "$BACKUP_VERIFY_IDENTITY_FILE" ] || return 0
    say "$name: trial restore"
    if "$here/verify.sh" "$name" "$BACKUP_VERIFY_IDENTITY_FILE" >"$STATUS_DIR/$name.verify.log" 2>&1; then
        note "$name" verified "$(date +%s)"
        tail -n 1 "$STATUS_DIR/$name.verify.log"
    else
        note "$name" verify-failure "$(date +%s)"
        say "ERROR: $name: the trial restore failed: $(tail -n 8 "$STATUS_DIR/$name.verify.log")" >&2
    fi
}

metric() { echo "universus_backup_$1{server=\"$name\"} $2"; }

# Exists while a daily run is under way. A finished child still counts as a process.
busy=$web.busy
while :; do
    now=$(date +%s)
    {
        for each in enabled last_success_timestamp_seconds last_failure_timestamp_seconds \
            verify_enabled last_verified_timestamp_seconds last_verify_failure_timestamp_seconds \
            last_archived_timestamp_seconds archive_waiting_segments archive_failing \
            reachable erasure_list_ok size_bytes; do
            echo "# TYPE universus_backup_$each gauge"
        done
        echo "universus_backup_enabled 1"
        echo "universus_backup_verify_enabled $([ -s "${BACKUP_VERIFY_IDENTITY_FILE:-/nonexistent}" ] && echo 1 || echo 0)"
    } >"$web/new"
    due=
    servers >"$web/servers"
    while read -r name PGHOST PGPORT; do
        export PGHOST PGPORT
        if state=$(archive) && system_line=$(psql -X -At -F ' ' -d postgres -c \
            "SELECT system_identifier, timeline_id FROM pg_control_system(), pg_control_checkpoint()"); then
            read -r waiting failing archived open <<END
$state
END
            close_segment || say "ERROR: $name: the open segment could not be closed" >&2
            system=${system_line% *}
            reachable=1
            # Bursts are normal; what counts is that it does not go down again.
            if [ "$failing" = 1 ] || [ "$waiting" -ge 3 ]; then
                [ "$(known "$name" archive-behind)" != 0 ] || note "$name" archive-behind "$now"
            else
                note "$name" archive-behind 0
            fi
            if erasures; then listed=1; else listed=0; say "ERROR: $name: the list of erased accounts was not stored" >&2; fi
            note "$name" list-ok "$listed"
            # A database that was restored or replaced starts a new history.
            if [ "$(known "$name" timeline)" != "$system_line" ] \
                || [ $((now - $(known "$name" success))) -ge $((every * 3600)) ]; then
                [ $((now - $(known "$name" tried))) -lt 600 ] && [ "$(known "$name" timeline)" = "$system_line" ] \
                    || [ $((now - $(known "$name" tried))) -lt 60 ] || due="$due $name=$PGHOST:$PGPORT"
            fi
        else
            say "ERROR: $name: the database did not answer" >&2
            reachable=0 waiting=0 failing=0 archived=0 listed=0
        fi
        [ "$reachable" = 0 ] || note "$name" seen "$now"
        {
            metric reachable "$reachable"
            metric last_success_timestamp_seconds "$(known "$name" success)"
            metric last_failure_timestamp_seconds "$(known "$name" failure)"
            metric last_verified_timestamp_seconds "$(known "$name" verified)"
            metric last_verify_failure_timestamp_seconds "$(known "$name" verify-failure)"
            metric last_archived_timestamp_seconds "$archived"
            metric archive_waiting_segments "$waiting"
            metric archive_failing "$failing"
            metric erasure_list_ok "$listed"
            metric size_bytes "$(known "$name" bytes)"
        } >>"$web/new"
    done <"$web/servers"
    mv "$web/new" "$web/metrics"
    note service beat "$now"
    if [ -n "$due" ] && [ ! -e "$busy" ]; then
        : >"$busy"
        (
            trap 'rm -f "$busy"' EXIT
            for entry in $due; do
                name=${entry%%=*} address=${entry#*=}
                export PGHOST="${address%:*}" PGPORT="${address##*:}"
                daily
            done
        ) &
    fi
    sleep "${BACKUP_LOOP_SECONDS:-60}" &
    wait $! || true
done
