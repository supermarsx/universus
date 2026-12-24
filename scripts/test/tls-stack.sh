#!/bin/sh
# TLS to the real servers (OPS-013): PostgreSQL, the cache and the message broker as
# docker-compose.tls.yml starts them, with the right certificate, a stranger's
# authority and a wrong name, and that none of them talks without TLS.
# Uses a Compose project of its own, and removes it.
set -eu
export MSYS_NO_PATHCONV=1
cd "$(dirname "$0")/../.."
project=universus-tls-test-$$
work=$(mktemp -d)
native() { (cd "$1" && (pwd -W 2>/dev/null || pwd)); }
place=$(native "$work")
password=tls-test-$$-password
compose() {
    env POSTGRES_PASSWORD="$password" DATABASE_SERVICE_PASSWORD="$password-service" RABBITMQ_USER= RABBITMQ_PASSWORD= \
        MESSAGE_BROKER_USER=tls MESSAGE_BROKER_PASSWORD="$password" \
        INTERNAL_TLS_DIR="$place/tls" COMPOSE_FILE= docker compose -p "$project" --env-file "$place/env" \
        -f docker-compose.yml -f docker-compose.tls.yml -f "$place/ports.yml" "$@"
}
ends() { compose down -v --rmi local --remove-orphans >/dev/null 2>&1 || true; rm -rf "$work"; }
trap ends EXIT
trap 'exit 1' HUP INT TERM

# Settings of services that do not run here, so that Compose accepts the file.
sed -n 's/.*\${\([A-Z0-9_]*\):?.*/\1/p; s/.*:?[^}]*}.*\${\([A-Z0-9_]*\):?.*/\1/p' docker-compose.yml | sort -u | sed 's/$/=unused/' >"$work/env"
cat >"$work/ports.yml" <<'END'
services:
  database: {container_name: !reset null, image: "${TLS_TEST_DATABASE_IMAGE:-universus-database:local}", ports: !override ["127.0.0.1::5432"]}
  cache: {container_name: !reset null, ports: !override ["127.0.0.1::6379"]}
  message-broker: {container_name: !reset null, ports: !override ["127.0.0.1::5671", "127.0.0.1::15672"]}
END
scripts/deploy/internal-tls.sh "$work/tls" localhost
scripts/deploy/internal-tls.sh "$work/wrong" localhost
compose build -q cache message-broker
# The first start of the database applies every migration. When the time is up, some
# versions of Compose end without an error, so the state is asked for as well.
compose up -d --wait --wait-timeout 420 database cache message-broker
for server in database cache message-broker; do
    [ "$(docker inspect -f '{{.State.Health.Status}}' "$(compose ps -q "$server")")" = healthy ] \
        || { echo "$server is not up" >&2; compose logs --tail 30 "$server" >&2; exit 1; }
done

port() { compose port "$1" "$2" | sed 's/.*://'; }
export TLS_STACK_CA="$place/tls/ca.crt" TLS_STACK_WRONG_CA="$place/wrong/ca.crt"
export TLS_STACK_DATABASE_URL="postgres://postgres:$password@localhost:$(port database 5432)/universus_rpg?sslmode=verify-full"
export TLS_STACK_CACHE_URL="rediss://localhost:$(port cache 6379)"
export TLS_STACK_BROKER_URL="amqps://tls:$password@localhost:$(port message-broker 5671)"
cargo test -p platform-tls --features redis,amqp --test real_servers -- --ignored --nocapture

refused() {
    name=$1
    shift
    if "$@" >"$work/said" 2>&1; then echo "$name accepted a connection without TLS" >&2; exit 1; fi
    echo "$name without TLS: $(tail -n 1 "$work/said")"
}
refused PostgreSQL compose exec -T -e PGPASSWORD="$password" database psql \
    "host=database user=postgres dbname=universus_rpg sslmode=disable" -c 'SELECT 1'
refused "The cache" compose exec -T cache sh -c 'valkey-cli -h cache ping | tee /dev/stderr | grep -q PONG'
# The same test finds the port with TLS, so it can tell the difference.
compose exec -T message-broker bash -c 'exec 3<>/dev/tcp/message-broker/5671'
refused "The message broker" compose exec -T message-broker bash -c 'exec 3<>/dev/tcp/message-broker/5672'
# Its management pages, which ask for the same password.
pages=127.0.0.1:$(port message-broker 15672)/api/whoami
curl -fsS --connect-to "message-broker::${pages%/api*}" --cacert "$TLS_STACK_CA" --ssl-no-revoke \
    -u "tls:$password" https://message-broker/api/whoami >/dev/null
refused "The management of the broker" curl -fsS -m 5 -u "tls:$password" "http://$pages"
# Neither runs as root, although the keys belong to nobody else.
for server in cache message-broker; do
    [ "$(compose exec -T "$server" id -u | tr -d '\r')" = 10001 ]
done
echo "TLS: all checks passed"
