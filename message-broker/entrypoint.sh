#!/bin/sh
# Starts LavinMQ with exactly one account, the one in the environment.
#
# LavinMQ keeps its accounts in users.json and reads the settings for the first one
# only while that file is missing. So the file is made anew at each start: a changed
# password counts after a restart, a name that was used before is gone, and the
# account guest, which every LavinMQ has without settings, never exists. The queues
# are in other files and stay.
set -eu
data=/var/lib/lavinmq

fail() {
    echo "message broker: $*" >&2
    exit 1
}

# The names of before are read for one more release.
for name in USER PASSWORD PORT MANAGEMENT_PORT; do
    eval "new=\${MESSAGE_BROKER_$name:-} old=\${RABBITMQ_$name:-}"
    [ -n "$old" ] || continue
    if [ -z "$new" ]; then
        echo "message broker: WARNING: RABBITMQ_$name is now called MESSAGE_BROKER_$name. The old name stops working in the next release" >&2
        eval "MESSAGE_BROKER_$name=\$old"
    elif [ "$new" != "$old" ]; then
        fail "MESSAGE_BROKER_$name and RABBITMQ_$name are both set and differ. Delete RABBITMQ_$name"
    fi
done
user=${MESSAGE_BROKER_USER:-}
password=${MESSAGE_BROKER_PASSWORD:-}
[ -n "$user" ] || fail "MESSAGE_BROKER_USER must be set"
[ -n "$password" ] || fail "MESSAGE_BROKER_PASSWORD must be set"
unset MESSAGE_BROKER_PASSWORD RABBITMQ_PASSWORD new old
[ -w "$data" ] || fail "$data must belong to user $(id -u)"

# Four random bytes, then SHA-256 over them and the password. It is never on a
# command line, where other processes could read it.
salt=$(mktemp)
head -c 4 /dev/urandom >"$salt"
hash=$({
    cat "$salt"
    { cat "$salt"; printf '%s' "$password"; } | openssl dgst -sha256 -binary
} | openssl base64 -A)
rm -f "$salt"
unset password
[ "${#hash}" = 48 ] || fail "the password could not be hashed"
export LAVINMQ_DEFAULT_USER="$user" LAVINMQ_DEFAULT_PASSWORD="$hash"
rm -f "$data/users.json" "$data/users.json.tmp"

if [ -n "${MESSAGE_BROKER_TLS_CERT_FILE:-}" ]; then
    key=${MESSAGE_BROKER_TLS_KEY_FILE:?MESSAGE_BROKER_TLS_KEY_FILE must be set too}
    for file in "$MESSAGE_BROKER_TLS_CERT_FILE" "$key"; do
        [ -r "$file" ] || fail "user $(id -u) cannot read $file. scripts/deploy/internal-tls.sh gives it the key"
    done
    # Nothing without TLS any more, the management pages included.
    set -- --cert="$MESSAGE_BROKER_TLS_CERT_FILE" --key="$key" \
        --amqp-port=-1 --amqps-port=5671 --http-port=-1 --https-port=15672 "$@"
else
    set -- --amqp-port=5672 --amqps-port=-1 --http-port=15672 --https-port=-1 "$@"
fi

# A queue that nobody reads must not fill the disk. At 1 GB, some millions of events, it
# refuses new messages; it never drops old ones. LavinMQ takes this only while it runs.
# healthy.sh fails until it is there.
(
    until lavinmqctl set_policy --apply-to queues queue-limit '.*' \
        '{"max-length-bytes": 1073741824, "overflow": "reject-publish"}' >/dev/null 2>&1; do
        sleep 0.5
    done
) &
# The third protocol of LavinMQ, MQTT, is not used and stays closed.
exec /usr/bin/lavinmq --config=/etc/lavinmq/lavinmq.ini --bind=0.0.0.0 \
    --default-user-only-loopback=false --mqtt-port=-1 --mqtts-port=-1 "$@"
