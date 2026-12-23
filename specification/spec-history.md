# History

Nothing in this file is a requirement. It records the old design and what became of its rules, so that nothing is dropped silently. The earlier texts are in the git history of this folder, last changed before 2026-12-22.

## 1. The first design

The first specification (`spec-main.pdf` and the old `spec.md`) described a game built with Node.js, Express and Socket.io in TypeScript, with MongoDB as the main database, Redis for sessions, rankings and messages between servers, and a client that could be a single-page application. The page templates used Nunjucks. A later note, of February 2026, described a mixed state in which a Rust program computed combat and flights over gRPC for the Node.js server.

Later the Node.js services were removed and Rust services took over their routes. Texts from that time described database adapters for JSON files, SQLite and MySQL next to PostgreSQL, and a local mode without a database. These modes never ran the game; see [docs/json-dev-mode.md](../docs/json-dev-mode.md).

On 2026-12-23 the last remains of these times were deleted: the idle engine services, the crates for other databases, for the old HTTP interface, for messages over gRPC and for a cache nobody used, two crates of rules that repeated others, the old benchmark, the settings files of the database adapters, and the scripts and guides of the Node.js backend, among them those that compared the two backends. The git history has all of them.

These files are from that period and are kept as history: [contract-diff-harness.md](contract-diff-harness.md), [rust-final-cutover-checklist.md](rust-final-cutover-checklist.md), [backend-core-napi-retirement.md](backend-core-napi-retirement.md), and the [validation reports](validation-reports/README.md). The reports are not reliable evidence.

`spec-main.pdf` is superseded by [spec.md](spec.md). The file itself is unaltered.

## 2. Technology replaced

| Old | Now | Reason |
| --- | --- | --- |
| Node.js, Express, TypeScript | Rust services (ARC-001) | The user decided (UD15) |
| Socket.io with rooms and long-polling fallback | WebSocket gateway with server-decided channels (RTM-001 to RTM-010). No long-polling: the client reloads over HTTP | UD15 |
| MongoDB, Mongoose, its transactions and sharding | PostgreSQL transactions; one database per shard (GEN-001, SHD-001) | UD15, UD4 |
| Redis as session store | Sessions in PostgreSQL; Redis only for events, limits and caches (ARC-002) | Loss of Redis must lose nothing |
| Timers in the server's memory | Stored due times claimed with leases (GEN-004, WRK-001) | Restart safety |
| Worker threads or a separate combat service | Pure rules crate called by the scheduler (ARC-005, D11) | No caller was found for the engine services |
| gRPC and helper transports, `CORE_*` settings, migration matrix | Removed | The change to Rust is complete |
| bcrypt | Argon2id (IDN-002) | Already used by the Rust code |
| Express middleware, helmet, Passport | Own access rules, headers and OpenID Connect (SEC-003, SEC-004, IDN-023) | UD15, UD16 |
| JSON, SQLite and MySQL adapters | Removed (DAT-001, DAT-002) | UD7: checked, not possible |
| PM2, cluster mode, Kubernetes | Containers; two of each service behind Traefik (OPS-006) | D19 |
| Nunjucks, i18next, jest-axe | Server-side text files and axe in CI (I18-003, A11-015) | UD15 |
| Five-phase road map | The plan of the project | The road map described the first build |
| One-million-action loop benchmark | Load test with real actions (OPS-014) | D3: the loop did not touch the game |

## 3. Game and product rules changed

| Old rule | Now | Reason |
| --- | --- | --- |
| Accessibility "not a primary focus" | WCAG 2.1 AA (A11-001) | D18, and the old language specification already asked for it |
| Long absence might start vacation automatically | Vacation only by the player (VAC-006) | D8 |
| Marketplace adjusts both stocks at once on acceptance | Delivery by fleets (MKT-001) | UD10 |
| Email verification and second factor optional | Required features; second factor mandatory for admins | UD16, UD3 |
| Admin as a section of the main site with an admin flag | Separate application with roles (ADM-001, RBA-001) | UD3, UD18 |
| Impersonation may log in as a player | Read-only view with banner and notice (ACT-011) | Plan, privacy |
| Moderators view in-game messages | Private messages only when reported (MSG-006) | D16 |
| Client might send game commands over the socket | Commands over HTTP only; the socket carries events (RTM-001) | One place for access rules and limits |
| Ad network such as AdSense from the start | House ads first; networks off until decided and consented (ADS-004) | OPEN-D, consent |
| Rewarded ads considered | Not included (ADS-014) | No decision; not in the plan |
| Ad-free purchase possible | Included (ADS-011) | Plan |
| Example boost "+20% mines for 7 days", "100k metal" packs | Catalogue of the premium crate (PRM-002) | The old values were examples |
| Third-party analytics possible | Own analytics (ANA-001) | Privacy |
| Old messages may be archived elsewhere | Deleted after six months (RET-002) | UD17 |
| Score history optional | Six months of snapshots (RNK-007) | Plan |
| Email alerts a stretch goal | Included, with consent (DLV-006) | UD9 |
| Joint attack only if fleets arrive in the same second | Groups with aligned arrival (ACS-003, ACS-004) | Plan |
| Forum link for alliances | Not included | No text or plan asked for more than a mention |
| Peer-to-peer connections, considered and rejected | Not included | Unchanged |
| Universe merge "advanced" | Included, with dry run (UNI-008) | Plan |
| Balance changes may need a restart | Take effect without a restart (SET-003) | Plan |

Old rules that are kept appear in the specification with the tag `OLD`.

## 4. Moon rules changed

| Old rule | Now | Reason |
| --- | --- | --- |
| Destruction chance divided by 100 once more | Not divided (MOO-041) | D6: the old formula gave 0.37% where 36.8% was meant |
| Losses of deathstars by "binomial or fixed fraction" | Per ship, only on failure (MOO-043) | D6 |
| Missile silo on moons as an option | Not allowed (MOO-016) | D10 |
| `POST /rips/destroyMoon` and direct destroy routes | Fleet mission only (MOO-036) | One set of rules for flight, combat and recall |
| Scan paid from planet, moon or a global stock | From the moon with the phalanx (MOO-020) | The old text left it open; `NEW` choice |
| Resources "dropped before the jump" | They stay in the origin moon's stock (MOO-031) | Same effect, clearer words |
| `server.balance.yml` | Settings in the database, shown at `/meta/balance` (SET-001, SET-006) | Plan |
| Any building may come first | Lunar Base first (MOO-010) | `NEW`: avoids a moon that can never grow |
| Extra throttling of scans by address | General rate limits and the cooldown (SEC-008, MOO-021) | One mechanism |
| Relational sketch of moon tables | Removed | The schema is in the migration steps |
| Optional variants | Not adopted; listed in the moon specification | No decision asks for them |

## 5. Rules crate against older texts

The rules crates take OGame's live values. Where older code or another source differs, the crate wins: ion cannon 5,000 metal and 3,000 crystal; battleship fuel 500; bomber fuel 700; deathstar speed 100 and hyperspace drive 6; phalanx level 1 covers its own system only; graviton cost factor 3; space dock energy factor 2.5. The debris price list in `platform-db` and the prerequisite lists in the gateway held other values; both now come from the crate.
