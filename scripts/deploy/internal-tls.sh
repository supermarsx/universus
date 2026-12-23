#!/bin/sh
# Makes an authority of your own and certificates for PostgreSQL, Redis and
# RabbitMQ, for docker-compose.tls.yml. Runs again before they expire (two years),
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
docker run --rm -i --network none --user "$(id -u):$(id -g)" -v "$directory:/out" -w /out \
    --entrypoint sh rabbitmq:3.13-management -s -- "$@" <<'INSIDE'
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
    openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$name" \
        -keyout "$name.key" -out "$name.csr" 2>/dev/null
    printf 'subjectAltName=%s\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n' "$names" >"$name.ext"
    openssl x509 -req -in "$name.csr" -CA ca.crt -CAkey ca.key -set_serial "0x$(openssl rand -hex 16)" \
        -days 730 -sha256 -extfile "$name.ext" -out "$name.crt" 2>/dev/null
    rm "$name.csr" "$name.ext"
    openssl verify -CAfile ca.crt "$name.crt"
}
make database database-shard-2 "$@"
make redis "$@"
make rabbitmq "$@"
chmod 0444 ./*.crt
INSIDE
echo "Move $directory/ca.key to a safe place."
