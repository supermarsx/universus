#!/bin/bash
# For the one update that replaces Redis by Valkey (service cache) and RabbitMQ by LavinMQ
# (service message-broker). Run it with the new version checked out, while the old one
# still runs: once before the build and once after it.
#
#   bash scripts/deploy/replace-services.sh --keep-images
#   docker compose build
#   bash scripts/deploy/replace-services.sh [--leave-queue-behind]
#   docker compose up -d --wait
#
# Options for docker compose, such as -f FILE, can follow in both calls.
#
# --keep-images gives the images of the old version a second name, with -before-valkey at
# the end of the tag, for the way back. It changes nothing else. After the build it would
# be too late: the new images take the names, and Docker may delete the old ones at once.
# Nobody but you removes the second names.
#
# The call without it does the rest.
# It stops the services of the game, lets the old worker store the usage events that still
# wait, copies the counts of the request limits, and removes the containers of Redis and
# RabbitMQ. If something is in the way, it starts again what it stopped and changes nothing.
# Their volumes stay in any case; this script never deletes one. A second run finds
# nothing to do.
#
# --leave-queue-behind goes on although events wait. They stay in the old volume, and
# nobody reads them any more. DRAIN_SECONDS is the time for the worker, 300 without it.
#
# It ends with
#   0  done, or nothing to do: start the new version
#   1  not done. Nothing was changed, and what ran before runs again
#   2  stopped half way: the message says what to do by hand
#   3  as 1, because events wait; --leave-queue-behind would go on
set -euo pipefail
export MSYS_NO_PATHCONV=1

say() { echo "== $(date -u +%H:%M:%S) $*"; }
leave=
keep=
case "${1:-}" in
--leave-queue-behind) leave=1; shift ;;
--keep-images) keep=1; shift ;;
-h | --help | help) sed -n '2,/^set /{/^set /d;s/^# \{0,1\}//;p;}' "$0"; exit 0 ;;
esac
compose_options=("$@")
compose() { docker compose ${compose_options[@]+"${compose_options[@]}"} "$@"; }
drain_seconds=${DRAIN_SECONDS:-300}
stopped=()

fail() {
    echo "ERROR: $*" >&2
    exit 1
}
events_wait() {
    echo "ERROR: $*" >&2
    exit 3
}
# Whatever goes wrong before the old containers are removed: the old version goes on.
back() {
    local result=$?
    # A command that failed has a number of its own.
    case $result in 0 | 3) ;; *) result=1 ;; esac
    if [ "$result" != 0 ] && [ "${#stopped[@]}" -gt 0 ]; then
        say "Starting again what was stopped. Nothing was changed" >&2
        if ! docker start "${stopped[@]}" >/dev/null; then
            echo "ERROR: not everything started again. Look at: docker ps -a" >&2
            result=2
        fi
    fi
    exit "$result"
}
trap back EXIT
trap 'exit 1' HUP INT TERM

project=$(compose config | sed -n 's/^name: //p')
[ -n "$project" ] || fail "Compose does not accept the settings"
# The containers of a service of this installation, whatever the files call it now.
containers() {
    docker ps -q "${@:2}" --filter "label=com.docker.compose.project=$project" --filter "label=com.docker.compose.oneoff=False" \
        --filter "label=com.docker.compose.service=$1"
}
has_volume() { docker volume inspect "${project}_$1" >/dev/null 2>&1; }

redis=$(containers redis -a)
rabbit=$(containers rabbitmq -a)
if [ -z "$redis$rabbit" ]; then
    if has_volume rabbitmq_data && ! has_volume message_broker_data && [ -z "$leave$keep" ]; then
        events_wait "the old version is not there any more, but its volume ${project}_rabbitmq_data is. Usage events may still
wait in it, and the new version could not read them. Start the old version once more, then run this script.
Or leave them behind with --leave-queue-behind; the volume stays"
    fi
    say "Neither Redis nor RabbitMQ is here: nothing to replace"
    exit 0
fi
[ "$(wc -w <<<"$redis")" -le 1 ] && [ "$(wc -w <<<"$rabbit")" -le 1 ] || fail "more than one Redis or RabbitMQ belongs to $project"

# ── The old images ───────────────────────────────────────────────
images=$(docker ps -aq --filter "label=com.docker.compose.project=$project" --filter "label=com.docker.compose.oneoff=False" \
    | xargs docker inspect -f '{{.Image}} {{.Config.Image}}' | sort -u) || fail "the images of the old version could not be read"
missing=
while read -r id name; do
    name=${name%%@*}
    # A colon after the last slash begins the tag; one before it is a port. The tag stays
    # part of the new name, so that taking away the ending gives the old name back.
    case ${name##*/} in *:*) ;; *) name=$name:latest ;; esac
    kept=$(docker image inspect -f '{{.Id}}' "$name-before-valkey" 2>/dev/null) || kept=
    if [ -n "$keep" ]; then
        # A container of the new version must not take the name from the old image.
        [ -z "$kept" ] || [ "$kept" = "$id" ] || fail "$name-before-valkey is another image already. If you do not need that
one for a way back, remove its name with: docker image rm $name-before-valkey"
        docker tag "$id" "$name-before-valkey" || fail "the image of $name is not there any more. Was the new version built already?"
    elif [ "$kept" != "$id" ]; then
        missing=1
    fi
done <<<"$images"
if [ -n "$keep" ]; then
    say "The images of the old version have a second name, with -before-valkey at the end of the tag"
    exit 0
fi
[ -z "$missing" ] || say "NOTE: not every image of the old version was kept. To go back, you would have to build it anew"

# Docker would make a directory in the place of a file that is missing.
while IFS= read -r file; do
    [ -f "$file" ] || fail "$file is missing. Make it with scripts/deploy/internal-tls.sh"
done < <(compose config | sed -n 's/^ *source: \(.*\/\(cache\|message-broker\)\.\(crt\|key\)\)$/\1/p')

for old in $rabbit $redis; do
    if [ "$(docker inspect -f '{{.State.Running}}' "$old")" != true ]; then
        [ -n "$leave" ] || fail "$(docker inspect -f '{{.Name}}' "$old") does not run. Start the old version, then run this script again"
    fi
done
running() { [ -n "$1" ] && [ "$(docker inspect -f '{{.State.Running}}' "$1")" = true ]; }

# ── Everybody who sends events or counts requests ────────────────
stop() {
    [ $# -gt 0 ] || return 0
    stopped+=("$@")
    docker stop "$@" >/dev/null
}
mapfile -t senders < <(docker ps --filter "label=com.docker.compose.project=$project" --filter "label=com.docker.compose.oneoff=False" \
    --format '{{.ID}} {{.Label "com.docker.compose.service"}}' | awk '$2 ~ /^rust-/ && $2 != "rust-analytics-worker" { print $1 }')
say "Stopping the services of $project, except the one that stores usage events"
stop ${senders[@]+"${senders[@]}"}

# ── The events that wait ─────────────────────────────────────────
waiting() {
    # Also those that the worker has in hand.
    local answer
    answer=$(docker exec "$rabbit" rabbitmqctl -s list_queues messages) || return 1
    awk '!/^[0-9]+$/ { bad = 1 } { sum += $1 } END { if (bad) exit 1; print sum + 0 }' <<<"${answer:-0}"
}
left=0
if running "$rabbit"; then
    left=$(waiting) || fail "RabbitMQ does not say how many events wait"
    say "$left usage events wait in RabbitMQ"
    deadline=$((SECONDS + drain_seconds))
    while [ "$left" != 0 ] && [ -z "$leave" ]; do
        [ "$SECONDS" -lt "$deadline" ] || events_wait "$left usage events still wait after $drain_seconds seconds. Look at the log of
rust-analytics-worker, or leave them behind with --leave-queue-behind"
        sleep 2
        left=$(waiting) || fail "RabbitMQ does not say how many events wait"
    done
    mapfile -t workers < <(containers rust-analytics-worker)
    stop ${workers[@]+"${workers[@]}"}
    # Nobody sends and nobody reads now, so this is the last word.
    left=$(waiting) || fail "RabbitMQ does not say how many events wait"
    [ "$left" = 0 ] || [ -n "$leave" ] || events_wait "$left usage events came back while the worker stopped. Run this script again"
    [ "$left" = 0 ] && say "All usage events are stored"
fi

# ── The counts of the request limits ─────────────────────────────
# Without them everybody could start a new count. The file format of this Redis is
# closed to Valkey, so they go over as commands. All of them, and nothing else: the
# rankings are made again from the database.
if running "$redis"; then
    say "Copying the counts of the request limits"
    # shellcheck disable=SC2016
    counts='local out = {}
local function command(...)
    local words = {...}
    out[#out + 1] = "*" .. #words .. "\r\n"
    for _, word in ipairs(words) do out[#out + 1] = "$" .. #word .. "\r\n" .. word .. "\r\n" end
end
for _, key in ipairs(redis.call("KEYS", "universus:limit:*")) do
    local entries = redis.call("ZRANGE", key, 0, -1, "WITHSCORES")
    local ends = redis.call("PEXPIRETIME", key)
    for i = 1, #entries, 2 do command("ZADD", key, entries[i + 1], entries[i]) end
    if ends > 0 then command("PEXPIREAT", key, string.format("%.0f", ends)) end
end
return table.concat(out)'
    # shellcheck disable=SC2016
    old_cli='if [ "$(redis-cli ping 2>/dev/null)" = PONG ]; then exec redis-cli "$@"; fi
exec redis-cli --tls --cacert /run/internal-tls/ca.crt -h redis "$@"'
    # Without a network and before the cache itself runs for the first time. Nothing but
    # /data can be written to in this container.
    # shellcheck disable=SC2016
    new='valkey-server /usr/local/etc/valkey/valkey.conf --port 0 --unixsocket /data/copy.sock >/data/copy.log 2>&1 &
server=$!
cli() { valkey-cli -s /data/copy.sock "$@"; }
n=0
until [ "$(cli ping 2>/dev/null)" = PONG ]; do
    n=$((n + 1))
    if [ $n -ge 300 ] || ! kill -0 $server 2>/dev/null; then cat /data/copy.log >&2; exit 1; fi
    sleep 0.2
done
cli --pipe
echo "counts: $(cli --raw eval "return #redis.call(\"KEYS\", \"universus:limit:*\")" 0)"
cli shutdown save
wait $server
rm -f /data/copy.log'
    docker exec "$redis" sh -c "$old_cli" sh --raw EVAL "$counts" 0 \
        | compose run --rm -T --no-deps --entrypoint sh cache -ec "$new" \
        || fail "the counts could not be copied"
fi

# ── Making room ──────────────────────────────────────────────────
# The volume says to a later run that this one is through.
compose run --rm -T --no-deps --entrypoint true message-broker
if [ "$left" != 0 ] || { [ -n "$rabbit" ] && ! running "$rabbit"; }; then
    say "Events may be left in the volume ${project}_rabbitmq_data. To read them, start the same image of RabbitMQ on it
with --hostname $(docker inspect -f '{{.Config.Hostname}}' "$rabbit")"
fi
trap - EXIT HUP INT TERM
half_way() {
    echo "ERROR: everything is copied, but the old containers are not all removed. Do it by hand, without -v, and start
the new version:  docker rm -f" $rabbit $redis >&2
    exit 2
}
trap half_way HUP INT TERM
for old in $rabbit $redis; do docker stop "$old" >/dev/null || half_way; done
# Without -v: no volume goes.
# shellcheck disable=SC2086
docker rm $rabbit $redis >/dev/null || half_way
say "Redis and RabbitMQ are gone, their volumes ${project}_redis_data and ${project}_rabbitmq_data stay.
The game stands still until the new version starts"
