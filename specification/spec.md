# Universus specification

Status: compared with the program and its tests on 2026-12-23. It replaces the earlier text of this file and `spec-main.pdf`.

Universus is a browser strategy game in a persistent, real-time universe, in the style of OGame. Players develop planets, research technology, build fleets, trade, form alliances and fight. The server is written in Rust and stores its data in PostgreSQL.

**These documents are the rules; the program follows them.** Everything they describe is built, except what [section 8](#8-where-the-program-differs) lists. Which test proves a requirement is in [requirement-tests.md](requirement-tests.md).

## 1. Documents

| File | Content |
| --- | --- |
| [spec.md](spec.md) | Decisions, open questions, traceability, general and release requirements |
| [spec-game-rules.md](spec-game-rules.md) | Universe, planets, economy, units, fleets, combat, joint attacks |
| [spec-moon-mechanics.md](spec-moon-mechanics.md) | Moons, phalanx, jump gate, moon destruction |
| [spec-features.md](spec-features.md) | Alliances, messages, chat, rankings, achievements, marketplace, payments, premium, cosmetics, ads, bots, planet images, pages |
| [spec-accounts-admin.md](spec-accounts-admin.md) | Identity, admin site, roles, admin actions, anti-cheat, MCP, privacy, retention |
| [spec-i18n-a11y.md](spec-i18n-a11y.md) | Languages and accessibility |
| [spec-rust-backend.md](spec-rust-backend.md) | Services, data, sharding, live updates, security, operations, recovery |
| [spec-rust-crate-partition.md](spec-rust-crate-partition.md) | Crates and dependency rules |
| [spec-rust-route-ownership.md](spec-rust-route-ownership.md) | Route families and the crates that own them |
| [test-scenarios.md](test-scenarios.md) | How the requirements are proved |
| [requirement-tests.md](requirement-tests.md) | The test of each requirement |
| [spec-history.md](spec-history.md) | History: the old design, and every rule changed or removed |

Historical only, not requirements: [contract-diff-harness.md](contract-diff-harness.md), [rust-final-cutover-checklist.md](rust-final-cutover-checklist.md), [backend-core-napi-retirement.md](backend-core-napi-retirement.md), [validation-reports](validation-reports/README.md) and `spec-main.pdf`. The PDF is **superseded**: it is the original design document and is kept unaltered. Nothing in it is a requirement unless it is repeated in the files above.

## 2. How to read a requirement

Each requirement has a stable id such as `FLT-004`. Ids are never reused or renumbered; a withdrawn requirement keeps its id and is marked withdrawn. "Must" is binding. The tag after the id says **where the rule comes from**, so that nobody mistakes a default for the user's choice.

| Tag | Meaning |
| --- | --- |
| `UD1`-`UD18` | Decided by the user on 2026-12-21; see 3.1 |
| `CC` | The coordinator's interpretation or choice. Not stated by the user |
| `D1`-`D24` | Default adopted by the plan; see 3.3. The user can change it |
| `OPEN-A`-`OPEN-D` | Depends on an open question; see 3.4. The text states the recommended answer |
| `OLD` | Kept from the earlier specification |
| `CODE` | Value taken from the rules tables or current code |
| `PLAN` | Behaviour or acceptance criterion set by the plan |
| `NEW` | Chosen while building, to fill a gap. It is what the program does, but nobody has approved it. The user can change it |

If a line carries several tags, the first is the origin of the feature and the others the origin of the detail. A `UD` tag covers the subject the user named; the measurable detail on the line is the specification's reading of it, unless it repeats 3.1.

When texts disagree, this file wins, then the moon and language specifications, then OGame convention (D2). Unit, building, technology, movement and moon values follow the code in `crates/game-economy`, `crates/game-fleet` and `crates/game-moon`.

## 3. Decisions

### 3.1 Decided by the user

| Id | Decision | Plan id |
| --- | --- | --- |
| UD1 | Languages: pt-PT plus five major western locales including en-US | U14 |
| UD2 | Release is blocked until everything is finished | U15 |
| UD3 | Admin is a separate application with advanced security and a random slug, and can also listen on the same port as the main site | U12 |
| UD4 | Sharding is available and supported | U4 |
| UD5 | Planets look realistic and refined, at OGame-class quality | U13 |
| UD6 | Advertising is in scope and configured through admin | U6 |
| UD7 | JSON database mode: check whether it is structurally supported, then amend | U3 |
| UD8 | Real-money payments: Stripe and other major gateways | U5 |
| UD9 | Achievements and similar extras are completed and specified | U7 |
| UD10 | Marketplace trades settle by delivery | U8 |
| UD11 | Anti-cheat: flags, a review system, an optional LLM plug-in, automatic bans | U9 |
| UD12 | Full MCP support for player clients and admin, with extensive policy configuration in admin | not listed in plan 2.1; see plan 6.1 row 12 |
| UD13 | All GDPR issues are fixed | not listed in plan 2.1; see plan 6.1 row 13 |
| UD14 | Admin actions are completed | U12 |
| UD15 | The specification is amended to Rust | U2 |
| UD16 | Two-factor login, email verification, and OAuth including authentik | U10 |
| UD17 | Retained records are kept six months, then deleted | U11 |
| UD18 | Full admin role-based access with several default roles | U12 |

### 3.2 Chosen by the coordinator

These are readings of the user's words, not the user's words. They are reported to the user and can be changed.

- The other four locales are es-ES, fr-FR, de-DE and it-IT. Machine-written translations need review by native speakers.
- The admin slug is only an extra layer. Admin security must hold when the slug is known.
- The other payment gateways are PayPal, Adyen and Mollie. All gateways stay off until credentials are set.
- Six months applies by default to everything retained. Financial records have a separate setting, and live payments stay off until an admin sets it.
- The LLM plug-in works with any provider, is off by default, sees minimal pseudonymised data, and only advises.
- Automatic bans follow configurable rules, are reversible and logged, and carry a notice and a human appeal.
- MCP calls have exactly the authorization of the matching web route. Tokens are read-only by default. Destructive admin tools wait for human approval.
- Ads respect consent, and no third-party script loads before it.
- Planet art is original.

### 3.3 Defaults adopted by the plan

| Id | Default | Requirements |
| --- | --- | --- |
| D1 | Classic flight times and unit strength, adjustable in admin | FLT-007, CMB-001, SET-001 |
| D2 | Which text wins: this file, then moon and language specifications, then OGame convention | GEN-009 |
| D3 | Old scripts and the one-million-loop benchmark are deleted; a real load test replaces the benchmark | OPS-014 |
| D4 | Debris comes from ships only | DEB-001 |
| D5 | Lunar Base costs no deuterium | MOO-011 |
| D6 | Moon destruction chance (100 - sqrt(d)) * sqrt(n) percent; losses only on failure | MOO-041, MOO-043 |
| D7 | Fleets returning to a destroyed moon go to its planet | MOO-046 |
| D8 | Vacation lasts at least 48 hours, stops production, and cannot start with own fleets in flight | VAC-001, VAC-002, VAC-003 |
| D9 | Classic base income, fields and temperature by position; configurable expedition outcomes | PLN-003, PLN-004, EXP-003 |
| D10 | No missile silo on moons | MOO-016 |
| D11 | Two idle engine services are removed | ARC-010 |
| D12 | Notification preferences per type, grouped by category, with sound and browser alerts | NOT-003, NOT-005 |
| D13 | Fixed alliance ranks with configurable permissions | ALL-005 |
| D14 | Score falls when units are destroyed | RNK-002 |
| D15 | A restricted account can sign in for privacy functions only; the player or an admin lifts it | PRV-012 |
| D16 | Moderators see a private message only when it is reported | MSG-006 |
| D17 | Without login: health, sign-in, universe list, planet images | SEC-002 |
| D18 | WCAG 2.1 level AA | A11-001 |
| D19 | One host by default; two of each service proven locally | OPS-006 |
| D20 | Daily dump plus point-in-time restore, drilled | BKP-001, BKP-002 |
| D21 | Each trade side uses its own cargo ships; trade fleets cannot be attacked or recalled | MKT-004, MKT-005 |
| D22 | A refund after spending gives a negative balance that blocks spending, not play | PAY-011 |
| D23 | Bots are marked and left out of rankings | BOT-004 |
| D24 | Purchases are not offered through MCP | MCP-012 |

### 3.4 Still open

Work starts on the recommended answer, but the user has **not** chosen it.

| Id | Question | Recommended answer | Needed before |
| --- | --- | --- | --- |
| OPEN-A (plan O-A) | What does a shard hold? | One universe lives wholly on one shard, and an account belongs to one universe | Shard routing is built |
| OPEN-B (plan O-B) | What does the six-month rule cover? | Every retained category, including chat, messages, battle reports and admin audit. Financial records have their own setting | Deletion runs on real data |
| OPEN-C (plan O-C) | Is there a live database with real players? | Assume yes: only additive migrations, and nobody touches it | Any deployment |
| OPEN-D (plan O-D) | Who is the legal seller, in which countries, and what is the minimum age? | Live payments and non-house ads stay off | Live payments or ad networks |

How smaller conflicts between the texts were settled is in [section 7](#7-settled-conflicts).

## 4. Traceability

### 4.1 The user's requirements

| Requirement | Specified in | Executors |
| --- | --- | --- |
| UD1 Languages | I18-001 to I18-018 | L1, W1, M1 |
| UD2 Release gate | REL-001 to REL-006 | Z1 and every gate |
| UD3 Admin application, slug, port | ADM-001 to ADM-018 | F5, A1, W4 |
| UD4 Sharding | SHD-001 to SHD-019 | SH1, SH2 |
| UD5 Planet engine | IMG-001 to IMG-015 | F7, P2, P3 |
| UD6 Advertising | ADS-001 to ADS-014 | C4, W5b, W7 |
| UD7 JSON mode | DAT-001 to DAT-003 | D0, O2 |
| UD8 Payments | PAY-001 to PAY-020 | C1, C2, W3, W5b |
| UD9 Achievements and extras | ACH-001 to ACH-014, BOT-001 to BOT-011, COS-001 to COS-012, DLV-001 to DLV-010 | S4, B1, C3, M1 |
| UD10 Marketplace | MKT-001 to MKT-013 | G6 |
| UD11 Anti-cheat | ANT-001 to ANT-020 | AC1, W5a |
| UD12 MCP | MCP-001 to MCP-022 | X1, X2, W5b |
| UD13 GDPR | PRV-001 to PRV-020 | R5, PR2, W6, W5a |
| UD14 Admin actions | ACT-001 to ACT-019 | A2, W5a |
| UD15 Specification in Rust | GEN-001, ARC-001 to ARC-012, DAT-001 to DAT-008 | D0, O2 |
| UD16 Identity | IDN-001 to IDN-033 | R4, I2, W6 |
| UD17 Six-month retention | RET-001 to RET-010 | PR2 |
| UD18 Roles | RBA-001 to RBA-012 | A1, W5b |

### 4.2 The core game

| Area | Specified in | Executors |
| --- | --- | --- |
| Universes and map | UNI-001 to UNI-012 | G3, SH2 |
| Planets and vacation | PLN-001 to PLN-010, VAC-001 to VAC-006 | G2 |
| Economy, building, research, units | ECO-001 to ECO-009, BLD-001 to BLD-012, RES-001 to RES-006, SHP-001 to SHP-009 | R6, G2 |
| Settings | SET-001 to SET-008 | R1, W5b |
| Fleets, expeditions, espionage, debris | FLT-001 to FLT-026, EXP-001 to EXP-006, ESP-001 to ESP-007, DEB-001 to DEB-005 | R3, G1 |
| Combat and joint attacks | CMB-001 to CMB-021, ACS-001 to ACS-012 | R7, G5 |
| Moons | MOO-001 to MOO-048 | G4, G1 |
| Alliances | ALL-001 to ALL-014 | S1 |
| Messages, chat, notifications | MSG-001 to MSG-009, CHT-001 to CHT-010, NOT-001 to NOT-007 | S2, S3, R2 |
| Rankings, profile, premium | RNK-001 to RNK-010, PRM-001 to PRM-009 | S4, C2 |
| Pages and themes | UIX-001 to UIX-016 | W1, W2, W3, W6, W7 |
| Live updates, analytics | RTM-001 to RTM-010, ANA-001 to ANA-004 | S3, R2 |
| Accessibility | A11-001 to A11-019 | W1, L2 |
| Routes and test evidence | API-001 to API-003, TST-001 to TST-007 | O2, Z1 |
| Security and operations | SEC-001 to SEC-014, WRK-001 to WRK-007, OPS-001 to OPS-014, BKP-001 to BKP-006 | F1, F2, O1, O3, X1, Z2 |

## 5. General requirements

- **GEN-001** [UD15] The game server must be the Rust workspace in `crates/`, with PostgreSQL as its only system of record.
- **GEN-002** [OLD] The universe must run in real time and continue while players are offline.
- **GEN-003** [OLD] The server is authoritative. A client sends requests only; the server decides costs, times and results. A request that claims a result, such as a finished building, changes nothing.
- **GEN-004** [OLD, PLAN] Every timed event (build, research, unit order, fleet, trade, boost) must be stored in PostgreSQL before the request is acknowledged. After a crash or restart of any service it must complete once, and events that became due meanwhile must complete at start-up.
- **GEN-005** [PLAN] No feature may answer with canned or invented data, report success for work it did not do, or swallow an error.
- **GEN-006** [PLAN] When the database cannot be reached, a request that needs it must answer 503 with a readable message and change nothing.
- **GEN-007** [PLAN] An action that changes a balance, a stock or an ownership must be a single transaction. Concurrent or repeated requests must never create, lose or double-spend anything.
- **GEN-008** [OLD] All times come from the server, in UTC. Responses that carry a countdown also carry the server time, so that a wrong client clock does not change what the player sees by more than two seconds.
- **GEN-009** [D2] A conflict between texts is settled by the order in section 2, and the losing text is corrected.
- **GEN-010** [PLAN] An object that belongs to another player or universe must answer 404, exactly as if it did not exist, unless the object is public by rule.
- **GEN-011** [OLD] Premium purchases may give convenience, limited boosts and cosmetics. The game must not sell units, victories, or anything with no way to obtain it in play, apart from cosmetics.
- **GEN-012** [NEW] Quantities are whole numbers stored as 64-bit integers. An input that is negative, fractional or too large must be refused with 400, never rounded or wrapped.

### 5.1 Balance settings

- **SET-001** [OLD, D1] An admin must be able to change balance values without a new release. Settings are grouped into combat, resources, buildings, research, ships, defense, universe, economy, alliances, events, leaderboards, moderation and gameplay. A setting that nothing reads any more is not offered, but keeps its history. (The last sentence is `NEW`.)
- **SET-002** [PLAN] Each setting has a type, default, minimum and maximum. A value outside its bounds must be refused and leave the old value in force. So must one that contradicts another setting, or that makes the map smaller than what lies on it. (The last sentence is `NEW`.)
- **SET-003** [PLAN] A saved value must survive a restart and reach every running service within 10 seconds. (The 10 seconds is `NEW`.)
- **SET-004** [OLD] "Use Default" must exist per setting and per category, and must restore the shipped default.
- **SET-005** [PLAN] Every change must record the admin, time, old value and new value in a history that the admin site shows.
- **SET-006** [OLD] `GET /meta/balance` must return the values in force that players may see, for tooltips. It must contain no secret and no anti-cheat threshold.
- **SET-007** [PLAN] Combat, fleet and economy must each work from one consistent snapshot. A battle in progress must not mix old and new values.
- **SET-008** [NEW] A change to a time or speed setting applies to orders made afterwards. Existing orders and fleets keep their recorded finish time. Production counts at the old speed up to the moment of the change and at the new one after it.

## 6. Release gate

- **REL-001** [UD2] No release may be made until every requirement in this specification is proved or the user has withdrawn it.
- **REL-002** [UD2] A feature must not be hidden, stubbed or switched off to pass the gate. A feature that is off by rule (payment gateways without credentials, ads, the LLM) must be proved against a local substitute.
- **REL-003** [PLAN] The final journey in [test-scenarios.md](test-scenarios.md#2-final-journey) must pass from an empty database twice in a row, with two shards and one restart of every service midway.
- **REL-004** [PLAN] The load run (OPS-014) must complete at least one million mixed real actions with no duplicated or lost resource.
- **REL-005** [CC] The release notes must list what still needs people: native review of translations, live checks of each payment gateway, and the legal review items.
- **REL-006** [PLAN] Passing the gate does not permit pushing, deploying or taking live payments. Each needs the user's own approval.

## 7. Settled conflicts

Older texts and programs disagreed about these. The program follows the third column everywhere. The user can still decide otherwise.

| Subject | What disagreed | Settled as |
| --- | --- | --- |
| Probe launch limit | The plan refuses the sixth launch without a time; an old limiter allowed 50 an hour | 5 a minute, and 10 at one player in 24 hours (SEC-009, ESP-007) |
| Starting stock | Settings: 500, 500, 0. Old registration: 125,000, 94,500, 40,250 | The settings (PLN-002) |
| Deathstar | Hyperspace drive 6 in the moon specification, 7 in OGame | 6, by D2 (SHP-001) |
| Graviton cost factor | 3 or 2 | 3 (RES-001) |
| Ion cannon cost | 5,000 and 3,000, or 2,000 and 6,000 | 5,000 and 3,000 (SHP-001) |
| Trade reference ratio | 3:2:1 or 2:1.5:1 | 3:2:1 (MKT-010) |
| Shop catalogue | Two lists of packs and prices | The table `premium_items`, with the values of PRM-002 |
| Commander officer | Two more queue slots, though a planet builds one building at a time | Two more waiting orders (PRM-004, BLD-003) |
| Alliance size and tag | 100 or 50 members; tags to 8 or 10 characters | 100; 2 to 8 (ALL-001, ALL-004) |
| Privacy evidence | Six years in the old schema, six months by the user's rule | Six months (RET-003). Whether that is enough is a legal question (OPEN-B) |
| Explosion chance | Two formulas | `1 - hull / full hull` (CMB-006) |
| Alliance treasury | Rights without a function | Built (ALL-014) |
| Username | 3 to 32 characters with `-`, or 3 to 20 without | 3 to 32 with `-` (IDN-001) |
| Rewarded ads | The old text says "consider"; nobody decided | Not included (ADS-014) |
| Gifts | A table without a text | Built (PRM-009) |
| Secret achievement | "Secret expedition" had no trigger | A 48-hour expedition (ACH-012) |
| First moon building | Another building could take the only field for good | Lunar Base first (MOO-010) |

## 8. Where the program differs

Found by the comparison of 2026-12-23. The text is the rule; either the program is completed or the user changes the rule. Delete a line when it is settled.

| Requirement | What the program does |
| --- | --- |
| ALL-013 | The description of an alliance is plain text; there is no markup |
| API-002, API-003 | `/api/fleet/movement`, `/api/fleet/move` and six routes below `/api/fleet/helpers/` calculate what a client sends them, flights by an older formula than the game. No page or client uses them; only their own tests do |
| ARC-005 | `game-notifications` reads the clock in one function (`crates/game-notifications/src/lib.rs`) that no service uses |
| ARC-009 | Orders for buildings, research and units, and giving up a colony, take no idempotency key |
| CMB-018 | A report cannot be shared with the alliance |
| FLT-021 | If an announced attack turns back because the attacker was banned or has become an ally, or because the moon to be destroyed is gone, the target is not told that it is over |
| GEN-008, UIX-005, FLT-023 | Countdowns that begin with a time of the server compare it with the clock of the device: incoming attacks, joint attacks, missiles, market, wars, treasury, depot and vacation. Building queues and own fleets are right |
| GEN-012 | Fleets, missiles, joint attacks and the simulator answer 422 for a fractional or too large number, not 400. Nothing is rounded |
| IDN-022, PRV-006 | Changing the password or the email, turning on the second factor, and erasure ask for the password only, also of players with a second factor |
| IMG-003 | Globes are served at 128 and 512 pixels, not at 64, 256 and 1,024 |
| PRV-018 | The queue of requests shows no due date, and there is no setting for the time limit |
| UIX-012 | No link turns custom CSS off. The page that does never uses it |
| I18-001 to I18-013, I18-017, ACH-013, DLV-008 | The texts exist in English only; the admin site has no choice of language, and the account does not keep it. Work on it was under way |
| I18-007 | Times are in the zone of the player; the time of the server is shown nowhere |
| A11-008, A11-012 | An incoming attack is not announced to screen readers; no page warns before it signs out |
| A11-015, A11-016, A11-018, A11-019, OPS-011 | CI does not check accessibility or compare pictures; there is no text for developers and no link to report a barrier. Work on it was under way |
| SEC-014 | `scripts/check-dependencies.mjs` exists, but CI does not call it |
| OPS-014, REL-003, REL-004, TST-007 | The load run and the final journey do not exist yet |
| Rule for crates | `platform-db` depends on `adapter-provider-payments` and `adapter-provider-bot`, which the [rules for crates](spec-rust-crate-partition.md#rules) do not allow |
