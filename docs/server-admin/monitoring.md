# Watching

## Every day

```bash
docker compose ps
docker compose exec backup /opt/universus/database/scripts/backup/check.sh
```

All services must be healthy, and the check must be content with the backups. With the monitoring profile and a destination for alerts you need not look: you are told. The overview of the admin site shows late orders, given-up work, open cases and requests.

## Figures and alerts

```bash
docker compose --profile monitoring up -d
```

starts Prometheus, Alertmanager and Grafana, on this machine only. Set `ALERT_WEBHOOK_URL` or `ALERT_EMAIL_TO` so that somebody is told, and let something outside the machine ask for `/ready` of the site, because nobody is told if the whole machine stops. Pages, addresses and files are in [Monitoring](../../observability-service/README.md). With `scripts/deploy/deploy.sh` these pages have no port of the machine; reach them [like the admin site](staff.md#installed-with-deploysh). There Prometheus has no figures of the player site, because others on the network of the proxy could read them. You are still told when that site stops: `rust-admin-api` asks both sites every 30 seconds whether they are ready, and SiteNotReady comes after two minutes.

> With `scripts/deploy/deploy.sh` the alert ServiceDown for `rust-web-frontend` is always on, although the site runs: the script switches off the figures of the site, because everybody on the network of the proxy could read them. Silence this one in Alertmanager, and let something outside ask for `/ready`.

Each rule in `observability-service/alerts.yml` says what it means and what to do; so does the message.

| Alert | First look |
| --- | --- |
| ServiceDown, InstanceMissing, ServiceNotReady, DependencyDown | `docker compose ps`, then the log of the service |
| SiteNotReady | The same for `rust-web-frontend` (site `player`) or `rust-admin-web` (site `admin`), and for `rust-api-gateway` |
| DatabaseSchemaOld | `docker compose logs database-migrate` |
| LoopStopped, JobFails, JobsStartLate, GameWorkLate, OtherWorkLate | Log of `rust-scheduler-worker`; is the database slow? |
| WorkFails, WorkGivenUp | Admin site, "Repairs" and "Undelivered messages": what gave up, and why |
| ServerErrors, AnswersSlow, DatabaseConnectionsScarce, ConnectionsAwaited | Grafana; the log of `rust-api-gateway`; [Capacity](capacity.md) |
| MessagesNotSent | The mail or SMS provider; "Email and SMS" on the admin site |
| PrivacyRequestsOverdue | "Privacy" on the admin site; see [Privacy](privacy.md#requests-of-players) |
| RetentionBehind, DeletionBehind, DeletionFails | Log of `rust-privacy-worker` |
| PaidNotCredited, PaymentDifferences, PaymentsNotCompared, RefundFailed, PaymentNoticesRefused | "Payments" on the admin site and the pages of the provider. Never credit by hand before you know why |
| ShardDown, ShardMoveStuck, ShardMigrationFailed | "Servers" on the admin site |
| DiskFillsUp | Backups and pictures are the largest: `BACKUP_KEEP_DAYS`, `PLANET_IMAGES_MAX_MB` |
| AntiCheatBehind, PlanetPicturesFail, AlertsNotDelivered | Log of `rust-scheduler-worker`, `rust-planet-worker`, `alertmanager` |

Those about backups are in [Backups](backups.md#is-all-well).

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
| `rust-analytics-worker` | Usage events wait in the message broker |
| `rust-notifications-worker`, `rust-chat-worker` | Expired notices and chat lines stay longer |
| `database` | Nothing works. Everything goes on by itself when it is back |
| `redis` (cache) | Limits for requests count in each process alone. The game goes on |
| `rabbitmq` (message broker) | Only usage events wait |
| `backup` | No new backups |

Every service can be restarted at any time (`docker compose restart rust-api-gateway`). Work that was under way is done again by whoever comes next, and counts once.

## Logs

`docker compose logs -f rust-api-gateway` follows one service; without a name, all. Each line is JSON with a `request_id`, which the player also gets in the answer (`X-Request-Id`), so one request can be followed through all services:

```bash
docker compose logs --no-log-prefix | grep '"request_id":"<id>"'
```

Logs hold no passwords, tokens or addresses. How much is written is fixed in the Compose file; [this is how to change it](settings.md#not-passed-on-by-compose).
