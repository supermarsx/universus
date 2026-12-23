#!/bin/sh
# TLS to the real servers (OPS-013): PostgreSQL, Redis and RabbitMQ as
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
    env POSTGRES_PASSWORD="$password" DATABASE_SERVICE_PASSWORD="$password-service" RABBITMQ_USER=tls RABBITMQ_PASSWORD="$password" \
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
  redis: {container_name: !reset null, ports: !override ["127.0.0.1::6379"]}
  rabbitmq: {container_name: !reset null, ports: !override ["127.0.0.1::5671"]}
END
scripts/deploy/internal-tls.sh "$work/tls" localhost
scripts/deploy/internal-tls.sh "$work/wrong" localhost
compose up -d --wait --wait-timeout 180 database redis rabbitmq

port() { compose port "$1" "$2" | sed 's/.*://'; }
export TLS_STACK_CA="$place/tls/ca.crt" TLS_STACK_WRONG_CA="$place/wrong/ca.crt"
export TLS_STACK_DATABASE_URL="postgres://postgres:$password@localhost:$(port database 5432)/universus_rpg?sslmode=verify-full"
export TLS_STACK_REDIS_URL="rediss://localhost:$(port redis 6379)"
export TLS_STACK_RABBITMQ_URL="amqps://tls:$password@localhost:$(port rabbitmq 5671)"
cargo test -p platform-tls --features redis,amqp --test real_servers -- --ignored --nocapture

refused() {
    name=$1
    shift
    if "$@" >"$work/said" 2>&1; then echo "$name accepted a connection without TLS" >&2; exit 1; fi
    echo "$name without TLS: $(tail -n 1 "$work/said")"
}
refused PostgreSQL compose exec -T -e PGPASSWORD="$password" database psql \
    "host=database user=postgres dbname=universus_rpg sslmode=disable" -c 'SELECT 1'
refused Redis compose exec -T redis sh -c 'redis-cli -h redis ping | tee /dev/stderr | grep -q PONG'
# The same test finds the port with TLS, so it can tell the difference.
compose exec -T rabbitmq bash -c 'exec 3<>/dev/tcp/rabbitmq/5671'
refused RabbitMQ compose exec -T rabbitmq bash -c 'exec 3<>/dev/tcp/rabbitmq/5672'
echo "TLS: all checks passed"
