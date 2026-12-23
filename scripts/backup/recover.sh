#!/bin/sh
# Brings the game back after a loss, or back from a failed upgrade. Run it where
# docker-compose.yml is, with the same .env. docs/DEPLOYMENT.md explains each step.
#
#   recover.sh restore --to 2026-12-22T18:30:00Z --identity backup-key.txt
#   recover.sh restore --to newest --identity backup-key.txt
#   recover.sh rollback --identity backup-key.txt
#         then
#   recover.sh settle      what happened after that moment: payments, mail, erased accounts
#   recover.sh release     compare directory and shards, and let the services in
#   docker compose up -d --wait
#   recover.sh clean       later: delete the copies of the old databases
#
# restore also takes --discard-old (keep no copy of the old files), --without-lost
# (do not restore a second time to look things up) and --timeline N.
#   --lost-until TIME   when the services stopped, if that was long before this command.
#                       Numbers for new accounts are skipped for the time in between.
#   --only NAME,NAME    if only these servers of BACKUP_SERVERS were lost. The others
#                       stay as they are. Give it to settle, release and clean as well.
set -eu
export MSYS_NO_PATHCONV=1

say() { echo "== $(date -u +%H:%M:%S) $*"; }
fail() { echo "ERROR: $*" >&2; exit 1; }

command=${1:-}
[ $# -eq 0 ] || shift
to= identity= discard= without_lost= timeline= lost_until= only=
while [ $# -gt 0 ]; do
    case "$1" in
        --discard-old) discard=1; shift ;;
        --without-lost) without_lost=1; shift ;;
        --to | --identity | --timeline | --lost-until | --only)
            [ $# -ge 2 ] || fail "$1 needs a value"
            case "$1" in --to) to=$2 ;; --identity) identity=$2 ;; --timeline) timeline=$2 ;;
                --lost-until) lost_until=$2 ;; --only) only=$2 ;; esac
            shift 2 ;;
        *) fail "unknown option $1" ;;
    esac
done

scripts=/opt/universus/database/scripts/backup
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
once() { docker compose run --rm --no-deps -T "$@" </dev/null; }

project=$(docker compose config --format json </dev/null | sed -n 's/^  "name": "\(.*\)",\{0,1\}$/\1/p' | head -n 1)
[ -n "$project" ] || fail "docker compose config names no project; run this where docker-compose.yml is"
scratch=${project}_recovery_scratch

read_plan() {
    once --entrypoint "$scripts/plan.sh" backup servers >"$work/servers" || fail "reading BACKUP_SERVERS"
    [ -s "$work/servers" ] || fail "BACKUP_SERVERS is empty"
    cp "$work/servers" "$work/all"
    [ -n "$only" ] || return 0
    : >"$work/servers"
    for name in $(echo "$only" | tr ',' ' '); do
        grep "^$name " "$work/all" >>"$work/servers" || fail "BACKUP_SERVERS has no $name"
    done
}
need_identity() {
    [ -n "$identity" ] && [ -s "$identity" ] || fail "--identity must name the file with the private key"
    identity=$(cd "$(dirname "$identity")" && (pwd -W 2>/dev/null || pwd))/$(basename "$identity")
}
# $1 = task, and "do_$1 <name> <service>" runs for all servers at once.
for_every_server() {
    while read -r name service; do
        ("do_$1" "$name" "$service" >"$work/$1.$name.log" 2>&1 && : >"$work/$1.$name.ok") &
    done <"$work/servers"
    wait
    failed=
    while read -r name service; do
        cat "$work/$1.$name.log"
        [ -f "$work/$1.$name.ok" ] || failed="$failed $name"
    done <"$work/servers"
    [ -z "$failed" ] || fail "$1 failed for:$failed"
}
lost_name() { echo "$project-$1-lost"; }
remove_lost() {
    while read -r _ service; do
        docker rm -f -v "$(lost_name "$service")" >/dev/null 2>&1 || true
    done <"$work/servers"
}

restore_server() {
    service=$1
    shift
    [ -z "$timeline" ] || set -- "$@" --timeline "$timeline"
    once -v "$scratch:/scratch" -v "$identity:/run/identity:ro" --entrypoint "$scripts/restore-server.sh" \
        "$service" --identity /run/identity --lost-until "$lost_until" "$@"
}
do_lost() {
    # Left over from an earlier attempt.
    once -v "$scratch:/scratch" --entrypoint rm "$2" -rf "/scratch/lost-$1" "/scratch/lost-$1.reached"
    restore_server "$2" --lost --to newest --directory "/scratch/lost-$1"
}
do_restore() { restore_server "$2" --to "$to" ${discard:+--discard-old}; }
do_start_lost() {
    docker compose run -d --no-deps -T --name "$(lost_name "$2")" -v "$scratch:/scratch" \
        -e PGDATA="/scratch/lost-$1" -e BACKUP_ENCRYPTION_RECIPIENT= "$2" </dev/null
}
do_migrate() { once --entrypoint "$scripts/migrate-restored.sh" "$2" "$2"; }
do_rollback() {
    once -v "$identity:/run/identity:ro" --entrypoint "$scripts/rollback-server.sh" "$2" "$2" --identity /run/identity
}
# Those that were not restored too: the settling and the comparison need all.
start_databases() { docker compose up -d --no-deps --wait $(cut -d' ' -f2 "$work/all") </dev/null; }
recovery() {
    SHARD_OWNER_DATABASES=$(once --entrypoint "$scripts/plan.sh" database-migrate owners) || fail "reading SHARD_OWNER_DATABASES"
    DIRECTORY_OWNER_DATABASE_URL=$(once --entrypoint "$scripts/plan.sh" database-migrate directory) || fail "reading DIRECTORY_OWNER_DATABASE_URL"
    export SHARD_OWNER_DATABASES DIRECTORY_OWNER_DATABASE_URL
    once -e SHARD_OWNER_DATABASES -e DIRECTORY_OWNER_DATABASE_URL -e LOST_HOST_FORMAT -e LOST_DATABASE_FORMAT rust-admin-api recovery "$1"
}

case "$command" in
restore)
    need_identity
    [ -n "$to" ] || fail "--to must be a time in UTC like 2026-12-22T18:30:00Z, or newest"
    [ "$to" != newest ] || [ -z "$without_lost" ] || fail "--to newest needs the second restore that --without-lost leaves out"
    read_plan
    case "$lost_until" in
        "" | [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]T[0-9][0-9]:[0-9][0-9]:[0-9][0-9]Z) ;;
        *) fail "--lost-until must be a time in UTC like 2026-12-22T18:30:00Z" ;;
    esac
    say "Stopping everything"
    remove_lost
    docker compose stop </dev/null
    now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
    lost_until=${lost_until:-$now}
    if [ -z "$without_lost" ]; then
        say "Restoring the newest state next to it, to look up what happened after the chosen moment"
        for_every_server lost
        while read -r name service; do
            once -v "$scratch:/scratch" --entrypoint cat "$service" "/scratch/lost-$name.reached"
        done <"$work/servers" | tr -d '\r' | sort | head -n 1 >"$work/newest"
        # The last moment that every server has; whole seconds, so just before it.
        newest=$(sed 's/\.[0-9]*Z$/Z/' "$work/newest")
        [ -n "$newest" ] || fail "no server says how far it can be restored"
        [ "$to" != newest ] || to=$newest
        # Checked while the databases are still as they were.
        [ "$(printf '%s\n' "$to" "$newest" | sort | tail -n 1)" = "$newest" ] \
            || fail "the backups of all servers reach only to $newest, not to $to. The databases are unchanged, the services are stopped. Use --to newest or an earlier time"
    fi
    # Both have one length, so the order of the text is that of the time.
    [ "$(printf '%s\n' "$to" "$lost_until" "$now" | LC_ALL=C sort | tr '\n' ' ')" = "$to $lost_until $now " ] \
        || fail "--lost-until must be between --to and now. The databases are unchanged, the services are stopped"
    say "Restoring to $to"
    for_every_server restore
    say "Emptying Redis and RabbitMQ, which speak of a time that is gone"
    once --user root --entrypoint sh redis -c 'find /data -mindepth 1 -delete'
    once --user root --entrypoint sh rabbitmq -c 'find /var/lib/rabbitmq -mindepth 1 -delete'
    start_databases
    [ -n "$without_lost" ] || for_every_server start_lost
    say "Restored to $to. Next: recover.sh settle${only:+ --only $only}"
    ;;
rollback)
    need_identity
    read_plan
    say "Stopping the services"
    remove_lost
    docker compose stop </dev/null
    start_databases
    for_every_server rollback
    once --user root --entrypoint sh redis -c 'find /data -mindepth 1 -delete'
    once --user root --entrypoint sh rabbitmq -c 'find /var/lib/rabbitmq -mindepth 1 -delete'
    say "Rolled back. Next, with the images of the earlier version: recover.sh settle"
    ;;
settle)
    read_plan
    say "Bringing the databases to the steps of this version"
    for_every_server migrate
    export LOST_HOST_FORMAT= LOST_DATABASE_FORMAT=
    first=$(head -n 1 "$work/servers" | cut -d' ' -f2)
    if [ -n "$(docker ps -q --filter "name=^$(lost_name "$first")\$")" ]; then
        LOST_HOST_FORMAT="$project-{}-lost"
        while read -r _ service; do
            for try in $(seq 1 60); do
                docker exec "$(lost_name "$service")" pg_isready -q -h 127.0.0.1 </dev/null && continue 2
                sleep 1
            done
            fail "$(lost_name "$service") does not answer"
        done <"$work/servers"
    elif [ "$(once --entrypoint sh "$first" -c "PGPASSWORD=\$POSTGRES_PASSWORD psql -X -At -h $first -U \"\$POSTGRES_USER\" -d postgres -c \"SELECT EXISTS (SELECT 1 FROM pg_database WHERE datname LIKE '%\\_before\\_rollback')\"")" = t ]; then
        LOST_DATABASE_FORMAT='{}_before_rollback'
    else
        say "There is no copy of the lost state, so everything unclear is held back"
    fi
    recovery settle || fail "not settled yet; solve what is marked and repeat recover.sh settle"
    say "Settled. Read \"todo\" above. Next: recover.sh release${only:+ --only $only}"
    ;;
release)
    read_plan
    export LOST_HOST_FORMAT= LOST_DATABASE_FORMAT=
    recovery check || fail "directory and shards do not fit; nothing was released"
    recovery release || fail "not released"
    remove_lost
    while read -r name service; do
        ! docker volume inspect "$scratch" >/dev/null 2>&1 \
            || once -v "$scratch:/scratch" --entrypoint rm "$service" -rf "/scratch/lost-$name"
    done <"$work/servers"
    say "Released. Next: docker compose up -d --wait"
    say "The old files hold personal data: recover.sh clean within 30 days"
    ;;
clean)
    read_plan
    remove_lost
    while read -r name service; do
        once --entrypoint sh "$service" -c "PGPASSWORD=\$POSTGRES_PASSWORD psql -X -q -v ON_ERROR_STOP=1 -h $service -U \"\$POSTGRES_USER\" -d postgres -c \"DROP DATABASE IF EXISTS \\\"\${POSTGRES_DB}_before_rollback\\\" WITH (FORCE)\""
    done <"$work/servers"
    ! docker volume inspect "$scratch" >/dev/null 2>&1 || docker volume rm "$scratch" >/dev/null
    say "The copies of the old databases are gone"
    ;;
*)
    sed -n '2,/^set -eu/p' "$0" | sed '$d; s/^# \{0,1\}//'
    exit 2
    ;;
esac
