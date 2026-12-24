#!/bin/sh
# Starts Valkey, with TLS if a certificate is given, and then only with TLS.
set -eu

fail() {
    echo "cache: $*" >&2
    exit 1
}

# The name of before is read for one more release.
if [ -n "${REDIS_PORT:-}" ]; then
    if [ -z "${CACHE_PORT:-}" ]; then
        echo "cache: WARNING: REDIS_PORT is now called CACHE_PORT. The old name stops working in the next release" >&2
    elif [ "$CACHE_PORT" != "$REDIS_PORT" ]; then
        fail "CACHE_PORT and REDIS_PORT are both set and differ. Delete REDIS_PORT"
    fi
fi
[ -w /data ] || fail "/data must belong to user $(id -u)"

if [ -n "${CACHE_TLS_CERT_FILE:-}" ]; then
    key=${CACHE_TLS_KEY_FILE:?CACHE_TLS_KEY_FILE must be set too}
    for file in "$CACHE_TLS_CERT_FILE" "$key"; do
        [ -r "$file" ] || fail "user $(id -u) cannot read $file. scripts/deploy/internal-tls.sh gives it the key"
    done
    # Clients show no certificate, so no authority for them is needed.
    set -- --port 0 --tls-port 6379 --tls-auth-clients no \
        --tls-cert-file "$CACHE_TLS_CERT_FILE" --tls-key-file "$key" "$@"
fi
exec valkey-server /usr/local/etc/valkey/valkey.conf "$@"
