# Rust backend: how the work is organised

The backend is written in Rust; the move from the old backend is finished. This page links the remaining work to the specification. It holds no status of its own.

| Question | Where |
| --- | --- |
| What must the product do? | [specification/spec.md](../specification/spec.md) |
| Who decided what, and what is open? | [Decisions](../specification/spec.md#3-decisions) |
| How do the services fit together? | [architecture.md](architecture.md) |
| Which crate does what? | [spec-rust-crate-partition.md](../specification/spec-rust-crate-partition.md) |
| Which crate serves a route? | [spec-rust-route-ownership.md](../specification/spec-rust-route-ownership.md) |
| How is it proved? | [test-scenarios.md](../specification/test-scenarios.md) |
| Can it run without PostgreSQL? | No: [json-dev-mode.md](json-dev-mode.md) |

## Order of work

1. **Foundation:** reproducible build, database harness, smaller modules, rules tables.
2. **Working core:** schema, identity, urgent privacy fixes, queues, combat, hostile fleets.
3. **World and structure:** fleets, planets, galaxy, alliances, shard routing, roles, page framework.
4. **Features:** moons, market, chat, payments, linked logins, admin actions, joint combat, achievements, premium, messages by email and SMS, MCP, anti-cheat, images, ads, bots, cosmetics, admin and account pages.
5. **Coverage:** privacy inventory, retention, monitoring, scaling, recovery.
6. **Finish:** removal of leftovers, six languages, accessibility.
7. **Proof:** the final journey and the load test.

No release is made before the last step is complete (REL-001).

## Rules for changes

- A behaviour change starts with its requirement. If the specification is wrong, correct it in the same change.
- Name the requirement ids in tests and change notes.
- Rules and values live in one table in the rules crates. Do not copy them into a gateway or page.
- Database changes are new numbered steps. Applied steps are never edited.
- Do not add fixed sample answers, swallowed errors or tests that skip.

## History

Earlier versions of this page planned a set of database adapters and a tenant layer for several database products. That plan is withdrawn; see [spec-history.md](../specification/spec-history.md).
