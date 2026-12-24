# Crates

Part of the [specification](spec.md). Every crate of the workspace is in the table. Crates of the first backend that no longer exist are named in [spec-history.md](spec-history.md).

## Rules

- `app-*` crates are the programs. They may use every other kind of crate, and only other programs depend on them. The MCP servers, for example, use the routes of the API gateway and the admin API, so that a tool does exactly what its route does (MCP-002).
- `game-*` crates hold pure rules (ARC-005). They may use other `game-*` crates, and no database or network.
- `platform-*` crates hold shared technical functions. They do not depend on `app-*` or `adapter-*`, with two exceptions for `platform-db`: `adapter-provider-payments`, because it stores every step of an order beside the call to the gateway and does so in the types of that crate (money, provider, answer), and `adapter-provider-bot`, which only decides and connects to nothing. A test reads both rules from the manifests (`crates/platform-db/tests/crate_rules.rs`).
- `adapter-*` crates connect to outside providers behind an interface, each with a local fake for tests.
- One table is the source of each rule. Units, buildings, technologies and costs come from `game-economy`, movement from `game-fleet`, moon rules from `game-moon`. Gateways hold no copies.

## Crates

| Crate | Responsibility |
| --- | --- |
| `app-api-gateway` | Public game API |
| `app-web-frontend` | Player site |
| `app-admin-api` | Admin API, and the commands for the host |
| `app-admin-web` | Admin site |
| `app-realtime-gateway` | WebSocket gateway |
| `app-mcp-gateway` | MCP servers for players and staff |
| `app-scheduler-worker` | Fleets, queues, market, rankings, payments, anti-cheat |
| `app-sharding-worker` | Shard health, universe moves and migrations |
| `app-privacy-worker` | Export, erasure, retention |
| `app-email-worker`, `app-sms-api` | Delivery |
| `app-planet-worker` | Planet pictures |
| `app-analytics-worker` | Usage events |
| `app-notifications-worker`, `app-chat-worker` | Deleting what is over in those areas |
| `app-bot-api`, `app-bot-worker` | Bots |
| `universus-cli` | The command `universus`: installing, updating and managing an installation. It asks the services and holds no rule of the game |
| `game-economy`, `game-fleet`, `game-combat`, `game-moon`, `game-espionage`, `game-acs`, `game-galaxy`, `game-universe` | Core rules |
| `game-alliance`, `game-messaging`, `game-chat`, `game-notifications`, `game-leaderboard`, `game-achievements`, `game-marketplace`, `game-premium`, `game-antiabuse` | Rules of features |
| `game-planet-visuals` | Planet renderer |
| `game-guide` | The guides: texts, tables made from the rules, search and the layout of the reading site |
| `platform-db` | All SQL |
| `platform-auth`, `platform-config`, `platform-common`, `platform-errors`, `platform-events`, `platform-observability` | Shared functions |
| `platform-tls` | TLS to PostgreSQL, the cache and the message broker; addresses of the last two |
| `platform-messages` | Texts of email and SMS |
| `platform-tenancy`, `platform-tenant-routing`, `platform-sharding`, `platform-consensus`, `platform-scheduler`, `platform-worker-runtime` | Routing, shards and workers. Leases in PostgreSQL decide who works (SHD-013); the election in `platform-consensus` only orders the work inside one process |
| `platform-policy`, `platform-mcp` | Policy engine, rate limits, and the tools of MCP |
| `platform-testkit` | Disposable PostgreSQL for tests |
| `adapter-provider-payments`, `adapter-provider-email`, `adapter-provider-sms`, `adapter-provider-bot` | Providers and bot decisions |
| `adapter-provider-oidc` | Sign-in through OpenID Connect providers |
| `adapter-provider-llm` | Opinions of a language model in anti-cheat |

## Tenants

The code calls a universe with its access rules a tenant in several crates. In this specification a tenant is a **universe**. No other kind of tenant exists.
