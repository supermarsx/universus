# Operations

Keeping a running installation healthy. Installing, upgrades, backups and restores are in [DEPLOYMENT.md](DEPLOYMENT.md).

## Every day

```bash
docker compose ps
docker compose exec backup /opt/universus/database/scripts/backup/check.sh
```

All services must be healthy, and the check must be content with the backups. With the [monitoring profile](../observability-service/README.md) and a destination for alerts you need not look: you are told. The dashboard of the admin site shows late orders, given-up work, open cases and requests.

## What the services do

| Service | If it stands still |
| --- | --- |
| `rust-web-frontend`, `rust-api-gateway` | Nobody can play. Orders under way go on |
| `rust-scheduler-worker` | Fleets do not arrive and nothing is finished. It catches up afterwards, with the right times |
| `rust-realtime-gateway` | Pages do not change by themselves; reading them again shows the state |
| `rust-email-worker`, `rust-sms-api` | Messages wait. Notices older than 24 hours are dropped |
| `rust-privacy-worker` | Exports, erasures and the daily deletion wait |
| `rust-planet-worker` | New planets keep a stand-in picture |
| `rust-sharding-worker` | No health of shards, no moves of universes |
| `rust-admin-api`, `rust-admin-web` | No admin site |
| `rust-mcp-gateway` | No assistants |
| `rust-bot-api`, `rust-bot-worker` | Bots rest |
| `rust-analytics-worker` | Usage events wait in RabbitMQ |
| `rust-notifications-worker`, `rust-chat-worker` | Expired notices and chat lines stay longer |
| `database` | Nothing works. Everything goes on by itself when it is back |
| `redis` | Limits for requests count in each process alone. The game goes on |
| `rabbitmq` | Only usage events wait |
| `backup` | No new backups |

Every service can be restarted at any time (`docker compose restart rust-api-gateway`). Work that was under way is done again by whoever comes next, and counts once.

## Alerts

Each rule in `observability-service/alerts.yml` says what it means and what to do; so does the message. The groups:

| Alert | First look |
| --- | --- |
| ServiceDown, InstanceMissing, ServiceNotReady, DependencyDown | `docker compose ps`, then the log of the service |
| DatabaseSchemaOld | `docker compose logs database-migrate` |
| LoopStopped, JobFails, JobsStartLate, GameWorkLate, OtherWorkLate | Log of `rust-scheduler-worker`; is the database slow? |
| WorkFails, WorkGivenUp | Admin site, "Repairs" and "Undelivered messages": what gave up, and why |
| ServerErrors, AnswersSlow, DatabaseConnectionsScarce, ConnectionsAwaited | Grafana; the log of `rust-api-gateway` |
| MessagesNotSent | The mail or SMS provider; "Email and SMS" on the admin site |
| RetentionBehind, DeletionBehind, DeletionFails | Log of `rust-privacy-worker` |
| PaidNotCredited, PaymentDifferences, PaymentsNotCompared, RefundFailed, PaymentNoticesRefused | "Payments" on the admin site and the pages of the provider. Never credit by hand before you know why |
| ShardDown, ShardMoveStuck, ShardMigrationFailed | "Servers" on the admin site |
| DiskFillsUp | Backups and pictures are the largest: `BACKUP_KEEP_DAYS`, `PLANET_IMAGES_MAX_MB` |
| AntiCheatBehind, PlanetPicturesFail, AlertsNotDelivered | Log of `rust-scheduler-worker`, `rust-planet-worker`, `alertmanager` |

Those about backups are in [Backups](DEPLOYMENT.md#backups).

## Logs

`docker compose logs -f rust-api-gateway` follows one service. Each line is JSON with a `request_id`, which is also in the answer to the player, so one request can be followed through all services. Logs hold no passwords, tokens or addresses. `RUST_LOG` sets how much is written.

## Common tasks

- **Maintenance:** "Universes" on the admin site. Players read the notice, fleets wait, and what was due follows afterwards.
- **A value of the game:** "Game settings". It counts for all services within seconds, is recorded, and can be taken back. Orders under way keep their time.
- **Staff who lost the authenticator:** `docker compose exec rust-admin-api service staff reset-second-factor <username>`.
- **All staff locked out by the address list:** `docker compose exec rust-admin-api service staff allow-all-addresses`.
- **More load:** several containers of a service with `docker-compose.scale.yml`; [several databases](DEPLOYMENT.md#several-databases) when one is not enough.
- **Players see a broken or old site, and reloading does not help:** set `SERVICE_WORKER=off` in `.env` and run `docker compose up -d rust-web-frontend`. Each browser removes the worker, with every file it kept, when it opens the next page. The site works without it; only the page for the time without a connection is missing. Set it to `on` again after the repair, and not before a day has passed, so that seldom visitors get it too.
- **A key got out:** [Replacing passwords, keys and tokens](DEPLOYMENT.md#replacing-passwords-keys-and-tokens).
