# Backend: services, data, sharding, security and operations

Part of the [specification](spec.md). Tags are explained in [section 2 there](spec.md#2-how-to-read-a-requirement). Everything here is target behaviour. For an overview see [docs/architecture.md](../docs/architecture.md); for crates see [spec-rust-crate-partition.md](spec-rust-crate-partition.md).

## 1. Architecture

- **ARC-001** [UD15] All server programs are Rust binaries built from one workspace. The browser client is server-rendered HTML with plain JavaScript modules and canvas.
- **ARC-002** [PLAN] PostgreSQL holds all lasting state. Redis carries live events, rate-limit counters and caches. RabbitMQ carries analytics events. Losing Redis or RabbitMQ must lose no game state.
- **ARC-003** [PLAN] Services: API gateway, web frontend, admin API, admin web, realtime gateway, MCP gateway, bot API and worker, SMS API, and workers for the scheduler, email, analytics, notifications, chat, privacy and sharding.
- **ARC-004** [PLAN] Services keep no lasting state in memory, so that two of each can run behind a load balancer.
- **ARC-005** [PLAN] Game rules are pure functions in the `game-*` crates. They read no clock, database or network.
- **ARC-006** [PLAN] SQL is only in `platform-db`. Each statement is checked against the migrated schema by a test.
- **ARC-007** [PLAN] Web routes, MCP tools, bots and admin actions call the same service functions.
- **ARC-008** [PLAN] Requests are JSON over HTTPS under `/api`. Errors have a status, a stable code and a readable text: 400 bad input, 401 not signed in, 403 not allowed, 404 not found or not yours, 409 conflict with the current state, 413 too large, 429 too many, 503 dependency down.
- **ARC-009** [PLAN] A request that changes something accepts an idempotency key. The same key and body give the first answer again; the same key with another body gives 409. (The 409 is `NEW`.)
- **ARC-010** [D11] The two idle engine services, `backend-core` and `app-core-engine`, are removed. No crate remains that no service or crate uses.
- **ARC-011** [PLAN] Everything builds from a clean checkout with the pinned toolchain and the lock file.
- **ARC-012** [PLAN] Configuration comes from the environment. A missing or invalid required value stops the service at start with a clear message that contains no secret. A setting that is documented is also read.

## 2. Data

- **DAT-001** [UD7] PostgreSQL is the only supported database. The check asked for by the user found that a mode without it is not possible: the game rules depend on transactions and row locks, gameplay routes answer 503 without a database, and the admin API needs one to start. Details are in [docs/json-dev-mode.md](../docs/json-dev-mode.md).
- **DAT-002** [UD7] No document, setting or adapter may offer another database. The unused adapters and `database/runtime-adapters.json` are removed (executor O2).
- **DAT-003** [PLAN] A service without `DATABASE_URL` must not present sample data as real (GEN-005).
- **DAT-004** [PLAN] The schema is defined only by the numbered steps in `database/sql/steps`. No service creates or alters tables. A role without the right to create objects can run every service.
- **DAT-005** [PLAN] Applied steps are never edited, and a changed checksum stops the migration. New steps start at 103; numbers 57 to 98 are not used.
- **DAT-006** [PLAN, OPEN-C] Changes are additive. A database changed by older binaries migrates to the same schema as a new one.
- **DAT-007** [PLAN] Tests that destroy data run only on databases that their harness created, marked as disposable, on the local machine. Without a container they fail; they never skip.
- **DAT-008** [NEW] JSON is a format for requests, exports, language files and `jsonb` columns. It is not a data store.

## 3. Sharding

- **SHD-001** [UD4, PLAN] A shard is one PostgreSQL database with the full game schema. The game runs with one shard or several.
- **SHD-002** [OPEN-A] A universe lives wholly on one shard. This is the recommended design; the user has not yet chosen it.
- **SHD-003** [OPEN-A] An account belongs to one universe. Playing in two universes needs two accounts with different names.
- **SHD-004** [PLAN] A small directory database lists shards, the place of each universe, and for each account the normalised username, a keyed hash of the email, universe and shard. It holds no email in plain text.
- **SHD-005** [PLAN] With one shard, the directory is in the same database and needs no extra setup.
- **SHD-006** [PLAN] Usernames and emails are unique across all shards, even when two requests race.
- **SHD-007** [PLAN] Registration reserves the name in the directory, creates the account on the shard, and confirms. A job removes abandoned reservations.
- **SHD-008** [PLAN] A token names the universe. The server uses the shard of that universe for the whole request, and never takes the shard from client input.
- **SHD-009** [PLAN] Numeric ids repeat between shards. Everything outside a shard (admin links, payment notices, live channels, MCP tokens, image keys, logs) also carries the universe or shard. The same user id on two shards never crosses over.
- **SHD-010** [PLAN] A stopped shard gives 503 only to its own players.
- **SHD-011** [PLAN] A stopped directory prevents registration and new logins. Players already signed in continue. (The second sentence is `NEW`.)
- **SHD-012** [PLAN] Workers serve all shards. A slow or stopped shard does not hold up the others.
- **SHD-013** [PLAN] Work that must run once uses a lease row in PostgreSQL with a rising fencing number. A write by a former holder is refused.
- **SHD-014** [PLAN] Two schedulers over two shards run each task once. If one is killed, the other finishes within the lease time.
- **SHD-015** [PLAN] Admins see each shard's state, load, universes and migration step, and can drain a shard so that it gets no new universes.
- **SHD-016** [PLAN] An admin can move a universe to another shard. The move compares row counts and checksums before switching.
- **SHD-017** [PLAN] A move during play loses nothing. A kill at any step leads to continuation or a complete return, never to two active copies. The universe may be in maintenance for the final switch.
- **SHD-018** [PLAN] Migrations run and are shown per shard. A failure on shard 2 leaves shard 1 serving.
- **SHD-019** [PLAN] After a move, sessions, payment notices, images and MCP tokens reach the new place without a new login.

## 4. Live updates and analytics

- **RTM-001** [OLD] The client keeps one WebSocket, authenticated like a web request, for events on fleets, combat, construction, chat, notifications and messages.
- **RTM-002** [PLAN] The server decides which channels a socket may have, from ownership and membership. A client cannot subscribe to another player's channel.
- **RTM-003** [PLAN] The socket closes within seconds of logout, ban, expiry or password change.
- **RTM-004** [CODE] Limits: 32 subscriptions, a queue of 64 events, a heartbeat every 30 s, and closing after 90 s without an answer. A client that is too slow is disconnected and reloads.
- **RTM-005** [OLD, PLAN] The client reconnects with growing pauses and then reloads the current state. Live events are hints; the stored state counts.
- **RTM-006** [PLAN] Redis passes events between instances, so that a player on another instance gets them.
- **RTM-007** [PLAN] With Redis stopped, play continues and pages show correct data after a reload.
- **RTM-008** [PLAN] A finished construction reaches the open page without a reload.
- **RTM-009** [OLD, PLAN] Only connections from the configured origins are accepted.
- **RTM-010** [NEW] An event contains only what its receiver may see in the matching page.
- **ANA-001** [OLD, PLAN] Usage events go to RabbitMQ and are stored in batches. If the broker is down they are written directly.
- **ANA-002** [PLAN] A failed write is never reported as recorded.
- **ANA-003** [NEW] Analytics use pseudonymous ids and contain no message text, email or address. Optional analytics need consent (PRV-016).
- **ANA-004** [OLD] Admin shows registrations, active players per day and month, retention and feature use from stored events.

## 5. Security

- **SEC-001** [OLD] Public traffic uses HTTPS and secure WebSockets. Plain HTTP is for local use only.
- **SEC-002** [D17] Without login only health, sign-in and registration, the universe list and planet images can be read. Legal and accessibility pages are also public. (The last sentence is `NEW`.)
- **SEC-003** [PLAN] Every route declares its access rule. A route without one fails the tests.
- **SEC-004** [OLD, PLAN] Pages send a content security policy without inline script, plus HSTS, no-sniff, frame and referrer rules. An injected inline script does not run.
- **SEC-005** [OLD, PLAN] A request that changes something is protected against cross-site use by cookie settings and an origin check.
- **SEC-006** [OLD] Input is checked for type, length and range. SQL uses parameters only.
- **SEC-007** [PLAN] Request bodies are limited to 1 MiB unless a route states another limit. (The number is `NEW`.)
- **SEC-008** [PLAN] Rate limits are counted in Redis and shared by all instances and by HTTP and MCP. A refused request gets 429 with `Retry-After`, and other players are unaffected.
- **SEC-009** [CODE, NEW] Default limits per player: 30 fleet launches an hour, 10 messages a minute, 20 listings an hour, 5 espionage launches in any 60 seconds over all targets (`fleet.espionage_launches_per_minute`). One launch counts once, however many probes it has; repeating an accepted command is not a new launch. The sixth is answered with 429 and Retry-After. All are settings.
- **SEC-010** [NEW] If Redis is down, login, payment and probe limits use a local counter instead of being switched off.
- **SEC-011** [PLAN] No default password, key or token exists. Secrets do not appear in the repository, images or logs.
- **SEC-012** [PLAN] PostgreSQL, Redis, RabbitMQ and monitoring listen only on the internal network or the local machine.
- **SEC-013** [PLAN] Containers run without root rights, with pinned images and memory limits.
- **SEC-014** [OLD, NEW] Dependencies are checked for known faults in CI.

## 6. Workers

- **WRK-001** [PLAN] A worker claims jobs with a lease, renews it during long work and marks the result in one transaction.
- **WRK-002** [PLAN] A job is attempted a limited number of times with growing pauses, then marked failed and shown to staff.
- **WRK-003** [PLAN] One failing job never stops the others.
- **WRK-004** [PLAN] No endpoint can mark a job as done without doing it, and none that changes jobs is reachable without authentication.
- **WRK-005** [PLAN] A worker that is told to stop finishes or returns its job within 30 seconds. (The number is `NEW`.)
- **WRK-006** [PLAN] A job is late if it starts more than 5 seconds after its time under the load of OPS-014; the delay is measured. (The number is `NEW`.)
- **WRK-007** [PLAN] A stopped worker shows in monitoring.

## 7. Operations

- **OPS-001** [PLAN] Someone who follows only the readme on a clean machine reaches a playing account.
- **OPS-002** [OLD, PLAN] Each service has a live check and a ready check. The ready check fails when something it needs, such as PostgreSQL, is down.
- **OPS-003** [PLAN] Prometheus sees every service. Metrics are real and include request times, errors, job delay, queue length, sockets and shard state.
- **OPS-004** [PLAN] Alerts exist for a stopped service, late jobs, failed backups, failed payments and a full disk. Stopping the scheduler raises an alert.
- **OPS-005** [OLD, PLAN] Logs are structured, carry a request id and universe, and follow PRV-019.
- **OPS-006** [D19] One host runs everything by default. Two of each service behind Traefik are proven on local containers.
- **OPS-007** [PLAN] Killing one gateway loses no request that was accepted.
- **OPS-008** [OLD, PLAN] A rolling update keeps the site answering. Old and new versions can run together on the new schema.
- **OPS-009** [OLD, NEW] Different regions are served by separate universes on shards in that region. A universe is never split across regions.
- **OPS-010** [OLD] Static files have a content hash in their name and long cache times, so that a CDN can serve them.
- **OPS-011** [PLAN] CI builds, tests against real PostgreSQL, and checks format, lints, translations and accessibility. A skipped test counts as failed.
- **OPS-012** [PLAN] A script that checks something reports a failure when any of its steps fails.
- **OPS-013** [PLAN] Database connections can require TLS.
- **OPS-014** [D3, PLAN] The load test uses real actions through the public interface, at least one million, with races on money, trade and queues. It records hardware, version and results. The old loop of one million calculations is not evidence and is deleted.

## 8. Backup and recovery

- **BKP-001** [D20] The directory and each shard are dumped daily, and their logs are archived continuously, so that any minute within the backup window can be restored.
- **BKP-002** [D20, PLAN] A scripted drill destroys a filled stack, restores it to a chosen minute, and checks counts and a login.
- **BKP-003** [PLAN] A failed dump leaves no file that looks complete, and raises an alert.
- **BKP-004** [PLAN] A dump is made before each migration, and the way back is written down.
- **BKP-005** [NEW] The directory and shards are restored to one common time. A check finds accounts that exist in one but not the other.
- **BKP-006** [NEW] Backups are encrypted and kept 30 days. After a restore, erasures are repeated (PRV-011).
