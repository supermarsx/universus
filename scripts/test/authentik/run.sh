#!/usr/bin/env bash
# Signs in at a real authentik, through the real site and gateway programs.
#
#   scripts/test/authentik/run.sh
#
# Starts its own Compose project, universus-id2, with invented accounts and
# removes it again, whatever happens. Images stay.
set -euo pipefail
cd "$(dirname "$0")"

export ID2_AUTHENTIK_PORT=${ID2_AUTHENTIK_PORT:-19480} ID2_SITE_PORT=${ID2_SITE_PORT:-19481}
export ID2_RETURN_ADDRESS="http://localhost:$ID2_SITE_PORT/oauth/callback/authentik"
secret() { openssl rand -hex 24; }
ID2_AUTHENTIK_KEY=$(secret) ID2_DATABASE_PASSWORD=$(secret) ID2_CLIENT_SECRET=$(secret) ID2_PASSWORD=$(secret)
work=$(mktemp -d)
MSYS_NO_PATHCONV=1 openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=universus-test \
  -keyout - -out - 2>/dev/null >"$work/both.pem"
ID2_CERTIFICATE=$(sed -n '/BEGIN CERT/,/END CERT/p' "$work/both.pem")
ID2_CERTIFICATE_KEY=$(sed -n '/BEGIN .*KEY/,/END .*KEY/p' "$work/both.pem")
rm -r "$work"
export ID2_AUTHENTIK_KEY ID2_DATABASE_PASSWORD ID2_CLIENT_SECRET ID2_PASSWORD ID2_CERTIFICATE ID2_CERTIFICATE_KEY

if [ -n "$(docker ps -aq --filter label=com.docker.compose.project=universus-id2)" ]; then
  echo "universus-id2 is already running; remove it first" >&2
  exit 1
fi
trap 'docker compose down --volumes --timeout 5 >/dev/null 2>&1' EXIT
# Built before authentik starts, so that a mistake shows early.
cargo build --locked -p app-web-frontend
cargo build --locked -p app-api-gateway --example authentik_login
docker compose up -d --quiet-pull

discovery="http://127.0.0.1:$ID2_AUTHENTIK_PORT/application/o/universus-test/.well-known/openid-configuration"
for _ in $(seq 100); do
  curl -fsS -m 3 "$discovery" >/dev/null 2>&1 && ready=yes && break
  sleep 3
done
if [ -z "${ready:-}" ]; then
  docker compose logs --tail 40 worker >&2
  exit 1
fi

cargo run --locked -p app-api-gateway --example authentik_login
