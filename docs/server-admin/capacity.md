# Capacity

There is no tested number of players that a given machine can carry, so none is promised here. This chapter says how to find the narrow place and what to change.

## Find the narrow place

With the [monitoring profile](monitoring.md#figures-and-alerts), Grafana shows it. Without, `docker stats` shows processors and memory.

| You see | Narrow place | What to change |
| --- | --- | --- |
| Alert AnswersSlow, and `rust-api-gateway` uses all its processors | API gateway | More processors, or [two of every service](#more-containers) |
| Alerts DatabaseConnectionsScarce, ConnectionsAwaited | Connections of the gateway | `API_DATABASE_CONNECTIONS`; see [below](#connections) |
| Alert GameWorkLate; fleets land late | Scheduler | `SCHED_FLEETS_AT_ONCE`, if the database has room |
| Many people read "busy" while signing in | Checking of passwords | More memory and processors for `rust-api-gateway`, or `AUTH_PASSWORDS_AT_ONCE`. Each check takes 19 MiB and a processor for a moment |
| `database` uses all its processors | Database | A faster machine for it, then [several databases](universes.md#several-databases) |
| The disk is full | Backups, planet pictures | `BACKUP_KEEP_DAYS`, `PLANET_IMAGES_MAX_MB`, another disk for `BACKUP_LOCATION` |

## Limits of the containers

Compose gives each service 512 MB of memory, and a few of them more. An installation with `scripts/deploy/deploy.sh` also limits processors, so that other apps on the machine go on: `SERVICE_CPUS`, `DATABASE_CPUS` and `DATABASE_MEMORY` in `.deploy.local/deploy.env`. Raise those first.

## Connections

PostgreSQL allows 100 connections as it comes, because the Compose file sets nothing else. All services share them, the backups too. `API_DATABASE_CONNECTIONS` (16) counts for each API gateway, and `SCHED_FLEETS_AT_ONCE` (16) for the scheduler. If the sum gets near 100, raise the limit of PostgreSQL as well, in a Compose file of your own:

```yaml
services:
  database:
    command: ["-c", "max_connections=200"]
```

## More containers

`docker-compose.scale.yml` starts two of every service behind a load balancer; see [Two of every service](../../load-balancer-traefik/README.md). It helps against the stop of one container and for more processors, not against a slow database.

## Measuring

`tests/load` fills a universe, lets players race through the real gateway and checks that nothing was doubled or lost. It makes a database of its own and cannot be pointed at your installation:

```bash
cargo run --release --manifest-path tests/load/Cargo.toml -- --help
```

A run counts only for the machine it was made on.
