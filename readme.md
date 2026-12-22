# Universus (Browser MMO Strategy)

This repository now hosts the fully Rust-based Universus platform. All runtime services run through the `crates/` workspace, the new Rust frontend, and the Docker Compose stacks that bring up `rust-*` containers. The previous TypeScript services (`backend`, `backend-admin-service`, `backend-bot-service`, `backend-sms-service`, `email-delivery-service`, `frontend`) have been removed in favor of the Rust equivalents.

## Repository layout
- `crates/`: every Rust binary, adapter, domain, and shared platform crate (API gateway, realtime gateway, admin/bot/SMS gateways, workers, domain logic, adapters).
- `database/`: PostgreSQL schema, migrations, seeds.
- `scripts/`: deployment helpers, Rust cutover validation, benchmarks, and test orchestrators.
- `docs/`: live deployment/verification guides that point to the Rust stack.
- `docker-compose.yml`: orchestrates the Rust services plus PostgreSQL, Redis, RabbitMQ.

## Runtime architecture
- `rust-api-gateway` (`crates/app-api-gateway`): replaces the old `backend` REST surface.
- `rust-realtime-gateway` (`crates/app-realtime-gateway`): websocket/realtime endpoints, chat moderation.
- `rust-web-frontend` (`crates/app-web-frontend`): server-rendered UI listening on port `8080`.
- `rust-admin-web` (`crates/app-admin-web`): the admin site at a secret address, on a port of its own or on that of the player site.
- `rust-admin-api`, `rust-bot-api`, `rust-sms-api`: scoped admin, bot, and SMS APIs.
- Worker fleet (`rust-scheduler-worker`, `rust-sharding-worker`, `rust-privacy-worker`, `rust-analytics-worker`, `rust-email-worker`, `rust-bot-worker`): asynchronous schedulers, durable GDPR/export processing, analytics, email, and bot loops.
- Shared platform crates (`platform-*`, `game-*`, `adapter-*`): persistence, domain logic, adapter integration.

## Quick start — Docker
You need Docker with Compose 2.24.4 or later, and nothing else. Run these from the repository root; they work in PowerShell and in a POSIX shell.

1. Create throw-away local credentials. This writes `.env` and `secrets/`, and refuses to overwrite either. The first run compiles the workspace, which takes several minutes; later steps reuse it.
   ```
   docker build -f crates/Dockerfile.service --target local-env -t universus-local-env .
   docker run --rm -v "${PWD}:/out" universus-local-env
   ```
2. Build and start everything, and wait until it is healthy:
   ```
   docker compose -f docker-compose.yml -f docker-compose.local.yml up -d --build --wait
   ```
3. Open http://localhost:8080 and register. Use `localhost`, not `127.0.0.1`: live updates accept only that origin.
4. For the admin site, see "First administrator" in [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md).
5. Stop. Add `-v` to delete the data as well:
   ```
   docker compose -f docker-compose.yml -f docker-compose.local.yml down
   ```

`docker-compose.local.yml` allows plain HTTP and is for your own machine only. `docker-compose.yml` alone expects HTTPS in front of the frontend, and refuses registration over plain HTTP.

| Service | Address | Port setting |
| --- | --- | --- |
| Game | http://localhost:8080 | `WEB_PORT` |
| API gateway | http://localhost:3300 | `API_PORT` |
| Admin API | http://localhost:4302 | `ADMIN_PORT` |
| Admin site | shown by `docker compose exec rust-admin-api service staff address` | `ADMIN_WEB_PORT` |
| Bot API | http://localhost:4301 | `BOT_PORT` |
| SMS API | http://localhost:4303 | `SMS_PORT` |
| Realtime gateway | http://localhost:4304 | `REALTIME_PORT` |

With the local file every port is published on `127.0.0.1` only. PostgreSQL, Redis, RabbitMQ and monitoring always are. Locally, email and SMS have no provider, so messages queue and are never delivered.

If you already have a `postgres_data` volume from an earlier `.env`, its old password still applies: remove the volume, if you do not need the data, or keep the old `.env`. An `.env` from before the admin site also needs `DATABASE_SERVICE_PASSWORD`; see "Database roles" in docs/DEPLOYMENT.md.

## Local development & validation
- Run `scripts/rust/run-cutover-validation.ps1` (workspace `cargo check`, parity tests, scheduler/shard stress tests).
- For focused verification:
  - `cargo test -p app-api-gateway --test routes -- --nocapture`
  - `cargo test -p app-sms-api`
- Logs:
  ```
  docker compose logs -f rust-api-gateway
  docker compose logs -f rust-web-frontend
  ```

## Environment
- For local use, let the quick start generate `.env`. For a deployment, copy `.env.example` and replace every placeholder; it explains how to create each key and token. Compose refuses to start while a required value is missing.
- Initialize the database:
  ```
  createdb universus_rpg
  PGDATABASE=universus_rpg database/scripts/migrate-db.sh
  ```
  The canonical runner applies numeric migration order, records SHA-256
  checksums, serializes concurrent runners, and safely skips completed steps.
  Compose runs the same command in the one-shot `database-migrate` service on
  every startup, including when `postgres_data` already exists.

## Testing & observability
- `cargo clippy --workspace --all-targets --locked -- -D warnings`
- `scripts/test/pg-harness.sh cargo test --workspace` (or `pg-harness.ps1`; the PostgreSQL tests need Docker and start their own server)
- `scripts/rust/run-cutover-validation.ps1`
- `database/scripts/test-migrations.sh` (PostgreSQL 16 migration durability)

Telemetry/logging:
```
docker compose logs -f rust-api-gateway
docker compose logs -f database
docker compose logs -f redis
docker compose logs -f rust-realtime-gateway
```

Prometheus, Grafana and the exporters start with `docker compose -f docker-compose.yml -f docker-compose.local.yml --profile monitoring up -d`. Leave out the second file only for a deployment: without it a local frontend is recreated for HTTPS. Alertmanager and the OpenTelemetry collector do not start yet: their configuration files need correcting first.

## Notes
- Legacy Node/TypeScript sources have been deleted; any residual docs referencing Node should be considered historical artifacts.
