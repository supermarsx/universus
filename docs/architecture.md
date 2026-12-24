# Architecture

An overview of the Universus backend. The binding text is the [backend specification](../specification/spec-rust-backend.md). Where the program differs from it is in [section 8 of the specification](../specification/spec.md#8-where-the-program-differs).

## Overview

```text
browser ----- web frontend ----- API gateway ------+
   |                                               |
   +--------- realtime gateway                     |
                  |                                +--- PostgreSQL: directory and shards
MCP client -- MCP gateway -------------------------+
                                                   |
staff ------- admin web -------- admin API --------+
                                                   |
workers: scheduler, privacy, email, SMS, bots, ----+
         planet pictures, analytics,
         notifications, chat, sharding

cache (Valkey):           rate-limit counters, order of the rankings
message broker (LavinMQ): usage events
```

- **Rust everywhere on the server.** One workspace, one binary per service.
- **PostgreSQL is the only system of record.** Cache and message broker can be lost without losing game state.
- **The server decides everything.** Clients send requests; costs, times and results come from the rules crates and the database.
- **Time is data.** A finish time is stored before the player gets an answer. The scheduler claims due rows with a lease and settles each in one transaction.
- **Live events are hints.** A trigger writes each one into a journal in PostgreSQL, in the transaction of the change. The realtime gateway reads the journal and tells the open windows, which load the stored state again.

## Services

| Service | Crate | Local port |
| --- | --- | --- |
| API gateway | `app-api-gateway` | 3300 |
| Player site | `app-web-frontend` | 8080 |
| Admin API | `app-admin-api` | 4302 |
| Admin site | `app-admin-web` | 4305, or shared with the player site |
| Realtime gateway | `app-realtime-gateway` | 4304 |
| Bot API | `app-bot-api` | 4301 |
| SMS API | `app-sms-api` | 4303 |
| MCP gateway | `app-mcp-gateway` | 3020 for players, 3021 for staff |
| Workers | `app-scheduler-worker`, `app-privacy-worker`, `app-email-worker`, `app-planet-worker`, `app-analytics-worker`, `app-notifications-worker`, `app-chat-worker`, `app-bot-worker`, `app-sharding-worker` | none public |

Ports are the defaults of `docker-compose.yml`, which is the authority.

## Layers

`app-*` programs use `platform-*` functions and `game-*` rules. `platform-db` holds all SQL. `adapter-*` crates connect to payment, email, SMS and login providers. The full list and the dependency rules are in [spec-rust-crate-partition.md](../specification/spec-rust-crate-partition.md); route owners are in [spec-rust-route-ownership.md](../specification/spec-rust-route-ownership.md).

## Universes and shards

A shard is one PostgreSQL database with the full schema. A universe lives wholly on one shard, and an account belongs to one universe. A small directory database maps accounts and universes to shards and keeps names unique. With one shard, the directory is in the same database. Work that must run once uses a lease row with a fencing number. Every service serves all shards; one that does not answer holds up its own universes only. The sharding worker measures the shards, copies the common settings of the first one to the others, moves universes and runs migrations, all on orders that staff give at the admin site. See [Sharding](../specification/spec-rust-backend.md#3-sharding).

Some crates say "tenant". It means a universe.

## Schema

The numbered files in `database/sql/steps` define the schema and are applied by the `database-migrate` service with checksums. Applied files are never edited; a change is a new file with the next number. No service creates tables.

## Security in short

- Every route declares who may call it, and tests check every declaration.
- The admin site is a separate application behind a random address, a second factor, short sessions and roles. The address alone protects nothing.
- An MCP tool has exactly the rights of its web route, narrowed by policy.
- Privacy jobs stop rather than guess when something is missing.

## Observability and recovery

Services give live and ready checks, metrics for Prometheus and structured logs. The directory and each shard are dumped daily and can be restored to a chosen minute. See [Operations](../specification/spec-rust-backend.md#7-operations).

## Rules for changes

- A change of behaviour starts with its requirement. If the [specification](../specification/spec.md) is wrong, correct it in the same change.
- A new requirement gets a line in [requirement-tests.md](../specification/requirement-tests.md). `node scripts/check-documents.mjs` checks that, and that documents name only what exists.
- Rules and values live in one table in the `game-*` crates. Do not copy them into a gateway or page.
- Database changes are new numbered steps. Applied steps are never edited.
- Do not add fixed sample answers, swallowed errors or tests that skip.

What is still missing is in [section 8 of the specification](../specification/spec.md#8-where-the-program-differs).

## History

The first backend and the move to Rust are described in [spec-history.md](../specification/spec-history.md).
