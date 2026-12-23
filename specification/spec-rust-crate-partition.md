# Crates

Part of the [specification](spec.md). The table describes the target. "Now" marks crates that exist in the workspace; "planned" those that an executor adds; "removed" those that O2 deletes because no service uses them.

## Rules

- `app-*` crates are the programs. They may use every other kind of crate, and nothing depends on them.
- `game-*` crates hold pure rules (ARC-005). They may use other `game-*` crates, and no database or network.
- `platform-*` crates hold shared technical functions. They do not depend on `app-*` or `adapter-*`.
- `adapter-*` crates connect to outside providers behind an interface, each with a local fake for tests.
- One table is the source of each rule. Units, buildings, technologies and costs come from `game-economy`, movement from `game-fleet`, moon rules from `game-moon`. Gateways hold no copies.

## Crates

| Crate | Responsibility | State |
| --- | --- | --- |
| `app-api-gateway` | Public game API | now |
| `app-web-frontend` | Player site | now |
| `app-admin-api` | Admin API | now |
| `app-admin-web` | Admin site | now |
| `app-realtime-gateway` | WebSocket gateway | now |
| `app-mcp-gateway` | MCP servers for players and admins | planned (X1) |
| `app-scheduler-worker` | Fleets, queues, market, rankings, payments, anti-cheat | now |
| `app-sharding-worker` | Shard health and universe moves | now |
| `app-privacy-worker` | Export, erasure, retention | now |
| `app-email-worker`, `app-sms-api` | Delivery | now |
| `app-analytics-worker`, `app-notifications-worker`, `app-chat-worker` | Background work of those areas | now |
| `app-bot-api`, `app-bot-worker` | Bots | now |
| `game-economy`, `game-fleet`, `game-combat`, `game-moon`, `game-espionage`, `game-acs`, `game-galaxy`, `game-universe` | Core rules | now |
| `game-alliance`, `game-messaging`, `game-chat`, `game-notifications`, `game-leaderboard`, `game-achievements`, `game-marketplace`, `game-premium`, `game-antiabuse` | Rules of features | now |
| `game-planet-visuals` | Planet renderer | now |
| `platform-db` | All SQL | now |
| `platform-auth`, `platform-config`, `platform-common`, `platform-errors`, `platform-events`, `platform-observability` | Shared functions | now |
| `platform-tenancy`, `platform-tenant-routing`, `platform-sharding`, `platform-consensus`, `platform-scheduler`, `platform-worker-runtime` | Routing, shards and workers. Leases become PostgreSQL rows (SHD-013), which replaces the in-process election in `platform-consensus` | now; reworked by SH1 and SH2 |
| `platform-policy`, `platform-mcp` | Policy engine and MCP protocol | planned (X1) |
| `platform-testkit` | Disposable PostgreSQL for tests | now |
| `adapter-db`, `platform-adapter`, `platform-migrations` | Adapters for other databases and transfers between them | removed (SH2) |
| `adapter-provider-payments`, `adapter-provider-email`, `adapter-provider-sms`, `adapter-provider-bot` | Providers and bot decisions | now |
| `adapter-provider-oidc` | OpenID Connect | planned (I2) |
| `backend-core`, `app-core-engine` | Idle engine services (D11) | removed |
| `adapter-http-compat`, `benchmark-actions`, `game-queue`, `game-domain`, `platform-proto`, `platform-cache` | Unused adapters, old compatibility code and the old benchmark | O2 removes each one that still has no user |

## Tenants

The code calls a universe with its access rules a tenant in several crates. In this specification a tenant is a **universe**. No other kind of tenant exists.
