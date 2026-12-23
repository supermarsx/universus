# Test scenarios

Part of the [specification](spec.md). This file says how requirements are proved. The test of each one is in [requirement-tests.md](requirement-tests.md).

## 1. Rules for evidence

- **TST-001** [PLAN] A requirement is proved by a test that fails without the behaviour, run against a real PostgreSQL from the harness. A test of a fixed answer proves nothing.
- **TST-002** [PLAN] Tests that need a container fail when there is none.
- **TST-003** [PLAN] [requirement-tests.md](requirement-tests.md) lists every id with its test, or says why there is none. `node scripts/check-documents.mjs` fails if an id is missing there or a test does not exist. (The list is `NEW`.)
- **TST-004** [PLAN] Outside providers are replaced by local fakes. What was checked only against a fake is reported as such.
- **TST-005** [PLAN] What can only be judged by looking, such as IMG-005, I18-013 and page layout, is judged from pictures by someone other than the author.
- **TST-006** [PLAN] A script returns failure if any step fails.

## 2. Final journey

- **TST-007** [PLAN] On an empty stack with two shards, authentik and local fakes, the steps below pass in order, twice in a row. Every service is restarted once along the way (REL-003).

| Step | Requirements |
| --- | --- |
| Register, verify email, set up the second factor, log in through authentik | IDN-001, IDN-004, IDN-017, IDN-029 |
| Build, research, order ships and defences | BLD-005, RES-002, SHP-007 |
| Find another player on the galaxy map; spy; attack; both read the report | UNI-003, ESP-001, CMB-017, CMB-018 |
| Get a moon, scan, jump | MOO-001, MOO-019, MOO-029 |
| Found an alliance and attack together | ALL-001, ACS-003, ACS-005 |
| Trade and watch the delivery; chat live | MKT-004, MKT-012, CHT-001 |
| Buy currency, use a booster, get a refund | PAY-006, PRM-003, PAY-011 |
| Earn an achievement and rise in the ranking | ACH-003, RNK-003 |
| Build and launch a fleet through MCP | MCP-009 |
| As staff: ban by rule, appeal, restore | ANT-006, ANT-010, ANT-012 |
| Change a setting and reset it; approve an MCP action | SET-003, SET-004, MCP-011 |
| Move a universe to the other shard | SHD-016, SHD-017 |
| Export and erase an account; restore a backup | PRV-002, PRV-008, BKP-002, PRV-011 |

## 3. Scenarios by area

| Area | Scenario that must be shown | Requirements |
| --- | --- | --- |
| Settings | Doubling universe speed shortens the next flight only; a reset restores the default; a second instance sees it | SET-002 to SET-008, FLT-026 |
| Queues | Two cancels at once refund once; with one broken order all others complete; a second dome is refused | BLD-006, BLD-007, SHP-004 |
| Planets | A full planet refuses to build until a terraformer level is added; a planet without mines earns base income | PLN-004 to PLN-006 |
| Vacation | Stocks stand still for 24 simulated hours; attack refused; ending before 48 hours refused | VAC-001 to VAC-004 |
| Flight | A small cargo ship needs 4,972 s to the next position; loot never exceeds cargo; six colony ships give one colony | FLT-008, CMB-010, FLT-020 |
| Resolution | Two schedulers resolve a fleet once; a fleet that always fails returns and does not delay 100 others | FLT-017, FLT-018 |
| Combat | One deathstar beats 100 light fighters; the same seed gives the same report; a million ships end within the lease | CMB-012 to CMB-015 |
| Joint attack | Two attackers and one ally in defence give one battle; shares fit; one recall does not break the group | ACS-005 to ACS-008 |
| Moon | 2,000,000 debris with a winning seed; level 3 reaches 8 systems; a jump moves no resources; 10,000 attempts match the formula | MOO-001 to MOO-004, MOO-019, MOO-031, MOO-042 |
| Alliance | Two foundations with one tag; kick without the right; leaving ends protection | ALL-002, ALL-006, ALL-007 |
| Market | Fifty acceptances give one trade; totals unchanged after completion, cancel, expiry and restart | MKT-007, MKT-011 |
| Money | One notice ten times credits once; two purchases with funds for one; refund after spending; balance equals the ledger | PAY-007 to PAY-011 |
| Gateways | For each: pay, fail, cancel, refund, dispute, and four kinds of false notice | PAY-009, PAY-018 |
| Achievements | Each entry of the catalogue is earned once | ACH-003, ACH-010 |
| Promotions | Fifty redemptions of a single-use code; sale price only in its window | COS-005, COS-007 |
| Ads | No request to a third party without consent; hostile creative; cap and schedule | ADS-005, ADS-008, ADS-009 |
| Bots | Days of simulated play with legal actions only; same seed, same decisions; pause | BOT-003, BOT-005, BOT-006 |
| Live updates | A banned player's socket closes; a leaving member stops receiving; missed lines are reloaded | RTM-003, CHT-004, CHT-009 |
| Identity | 25 failures from A do not block B; a reset link works once; a code is not reused; an unverified provider email takes over nothing | IDN-007, IDN-010, IDN-018, IDN-025 |
| Admin | Both port modes; wrong slug; known slug without second factor; failed audit write rolls back | ADM-002, ADM-004, ADM-006, ADM-015 |
| Roles | Every admin route against every role; last superadmin | RBA-005, RBA-007 |
| Anti-cheat | Two honest players at one address; an LLM answer steered by a player's text; plug-in down | ANT-007, ANT-016, ANT-018 |
| MCP | Every tool against its route; denied tool; revoked token; approval used once and expired | MCP-002, MCP-005, MCP-011, MCP-017 |
| Privacy | Hold, release, hold; unlisted table fails; search after erasure finds nothing | PRV-001, PRV-008, PRV-015 |
| Retention | Clock moved past six months: records gone, held ones stay | RET-006, RET-008 |
| Sharding | Two shards; same id on both; name race; one shard stopped; kill at each step of a move | SHD-006, SHD-009, SHD-010, SHD-017 |
| Images | Contact sheets viewed; every returned address answers 200; a cached request renders nothing | IMG-004 to IMG-006, IMG-011, IMG-012 |
| Languages | Missing key fails CI; all six languages render in pages and emails; German and Portuguese viewed | I18-005, I18-013, DLV-008 |
| Accessibility | axe on every page and theme; keyboard only; 320 pixels; 200% zoom | A11-003, A11-009, A11-015 |
| Operations | Scheduler stopped raises an alert; one gateway killed; rolling update; readiness without PostgreSQL | OPS-002, OPS-004, OPS-007, OPS-008 |
| Recovery | Destroy, restore to a chosen minute, log in | BKP-002 |
| Load | One million mixed real actions without loss | OPS-014 |

## 4. Running tests

The database harness is in `crates/platform-testkit`. The commands and required tools are in the readme and in the CI workflow; this file does not repeat them, so that they cannot drift apart.
