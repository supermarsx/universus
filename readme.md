# Universus

A strategy game for the browser: planets, research, fleets, moons, alliances and a market, played by many people at once. The server is written in Rust, all state is in PostgreSQL, and everything runs with Docker Compose.

## Quick start

You need Docker with Compose 2.24.4 or later, about 10 GB of free disk space, and nothing else. Run these from the folder of this file; they work in PowerShell and in a POSIX shell.

1. Make local passwords and keys. This writes `.env` and `secrets/`, and refuses to overwrite either. The first run compiles everything, which takes 10 to 20 minutes; the next step reuses it.
   ```
   docker build -f crates/Dockerfile.service --target local-env -t universus-local-env .
   docker run --rm -v "${PWD}:/out" universus-local-env
   ```
2. Build and start everything, and wait until it is healthy:
   ```
   docker compose -f docker-compose.yml -f docker-compose.local.yml up -d --build --wait
   ```
3. Open http://localhost:8080 and create an account. Use `localhost`, not `127.0.0.1`: live updates accept only that address.
4. Open "Buildings" and build a metal mine. It takes about two minutes.
5. No mail is sent on your machine, so confirm your address by hand. Without it an account cannot write messages, and cannot play after seven days:
   ```
   docker compose exec database psql -U postgres universus_rpg -c "UPDATE users SET email_verified = true WHERE username = '<username>'"
   ```
6. To see the admin site, follow [First administrator](docs/DEPLOYMENT.md#first-administrator).
7. Stop. Add `-v` to delete the data as well:
   ```
   docker compose -f docker-compose.yml -f docker-compose.local.yml down
   ```

`docker-compose.local.yml` allows plain HTTP and is for your own machine only. **For a server with real players follow [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md)**, and first read [what you must supply](docs/before-launch.md).

| Service | Address | Port setting |
| --- | --- | --- |
| Game | http://localhost:8080 | `WEB_PORT` |
| Admin site | shown by `docker compose exec rust-admin-api service staff address` | `ADMIN_WEB_PORT` |
| API gateway | http://localhost:3300 | `API_PORT` |
| Admin API | http://localhost:4302 | `ADMIN_PORT` |
| Realtime gateway | http://localhost:4304 | `REALTIME_PORT` |
| Bot API | http://localhost:4301 | `BOT_PORT` |
| SMS API | http://localhost:4303 | `SMS_PORT` |
| MCP servers for players and staff | http://localhost:3020, http://localhost:3021 | `MCP_PORT`, `MCP_STAFF_PORT` |

With the local file every port is published on `127.0.0.1` only.

### If something does not work

- **A port is taken:** change its setting in `.env`, and start again. The game must stay on 8080, because live updates and links use that address.
- **A service is not healthy:** `docker compose logs rust-api-gateway` (or another service) names what is missing.
- **The password of the database is wrong:** there is a volume `postgres_data` from an earlier `.env`. Remove the volume if you do not need the data, or put the old `.env` back.
- **You have an older installation:** see the [upgrade notes](docs/upgrade-notes.md).

## Documents

| Question | Where |
| --- | --- |
| What must I have before players come? | [docs/before-launch.md](docs/before-launch.md) |
| How do I install, upgrade, back up and restore? | [docs/DEPLOYMENT.md](docs/DEPLOYMENT.md) |
| What is new for an existing installation? | [docs/upgrade-notes.md](docs/upgrade-notes.md) |
| How do I keep it running? | [docs/operations.md](docs/operations.md) |
| How do I work with the admin site? | [docs/admin-guide.md](docs/admin-guide.md) |
| How do players and staff connect an AI assistant? | [docs/assistants.md](docs/assistants.md) |
| How is it built? | [docs/architecture.md](docs/architecture.md) |
| What are the rules? | [specification/spec.md](specification/spec.md) |

[docs/README.md](docs/README.md) lists the rest.

## What is where

- `crates/`: all programs and rules; [which crate does what](specification/spec-rust-crate-partition.md).
- `database/`: the schema in numbered steps, the runner for them, and the backups.
- `scripts/`: tests, deployment, restores and checks.
- `observability-service/`: monitoring and alerts.
- `tests/`: tests that need several programs or a browser.

## Working on it

Rust is installed by `rustup` in the version that `rust-toolchain.toml` names. Node 24 is needed for the page scripts, and Docker for the tests with a database: they start a PostgreSQL of their own and never use yours.

```
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
scripts/test/pg-harness.sh cargo test --workspace --locked
database/scripts/test-migrations.sh
node scripts/check-documents.mjs
```

On Windows, `scripts/test/pg-harness.ps1` does the same as the `.sh`. `scripts/check-documents.mjs` fails if a document names a file, service, setting or route that does not exist, or if a requirement has no line in [requirement-tests.md](specification/requirement-tests.md).

If you change a rule, change the [specification](specification/spec.md) with it. Steps in `database/sql/steps` that were released are never edited; add a new one.
