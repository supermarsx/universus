#!/bin/sh
# Makes an authority of your own and certificates for PostgreSQL, the cache and the
# message broker, for docker-compose.tls.yml. Runs again before they expire (two years),
# with the same authority if ca.key is still there, and otherwise a new one.
#
#   scripts/deploy/internal-tls.sh secrets/internal-tls [more names of the servers ...]
#
# Afterwards keep ca.key somewhere else: whoever has it can pose as any of the three.
set -eu
export MSYS_NO_PATHCONV=1
[ $# -ge 1 ] || { sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2; }
umask 077
mkdir -p "$1"
directory=$(cd "$1" && (pwd -W 2>/dev/null || pwd))
shift
# Any image with OpenSSL would do; this one belongs to the game anyway.
image=$(docker build -q "$(dirname "$0")/../../message-broker")
docker run --rm -i --network none --user "$(id -u):$(id -g)" -v "$directory:/out" -w /out \
    --entrypoint sh "$image" -s -- "$@" <<'INSIDE'
set -eu
umask 077
export HOME=/tmp
if [ ! -s ca.key ]; then
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 3650 -sha256 \
        -subj "/CN=Universus internal authority" -keyout ca.key -out ca.crt \
        -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null
fi
make() {
    name=$1
    shift
    names=DNS:$name
    for other in "$@"; do names=$names,DNS:$other; done
    # The key of the last time may belong to the user of a container.
    rm -f "$name.key"
    openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$name" \
        -keyout "$name.key" -out "$name.csr" 2>/dev/null
    printf 'subjectAltName=%s\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n' "$names" >"$name.ext"
    openssl x509 -req -in "$name.csr" -CA ca.crt -CAkey ca.key -set_serial "0x$(openssl rand -hex 16)" \
        -days 730 -sha256 -extfile "$name.ext" -out "$name.crt" 2>/dev/null
    rm "$name.csr" "$name.ext"
    openssl verify -CAfile ca.crt "$name.crt"
}
make database database-shard-2 "$@"
make cache "$@"
make message-broker "$@"
chmod 0444 ./*.crt
INSIDE
# These two servers never run as root, so they could not read a key of somebody else.
docker run --rm --network none --user 0:0 --cap-drop ALL --cap-add CHOWN --cap-add FOWNER --cap-add DAC_READ_SEARCH \
    -v "$directory:/out" -w /out --entrypoint sh "$image" \
    -ec 'chmod 0400 cache.key message-broker.key; chown 10001:10001 cache.key message-broker.key'
echo "Move $directory/ca.key to a safe place."
