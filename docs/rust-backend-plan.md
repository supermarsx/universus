# Rust backend: how the work is organised

The backend is written in Rust; the move from the old backend is finished. This page says where to find what, and how to change it.

| Question | Where |
| --- | --- |
| What must the product do? | [specification/spec.md](../specification/spec.md) |
| Who decided what, and what is open? | [Decisions](../specification/spec.md#3-decisions) |
| How do the services fit together? | [architecture.md](architecture.md) |
| Which crate does what? | [spec-rust-crate-partition.md](../specification/spec-rust-crate-partition.md) |
| Which crate serves a route? | [spec-rust-route-ownership.md](../specification/spec-rust-route-ownership.md) |
| How is it proved? | [test-scenarios.md](../specification/test-scenarios.md), and [the test of each requirement](../specification/requirement-tests.md) |
| What is still missing? | [Section 8 of the specification](../specification/spec.md#8-where-the-program-differs) |
| Can it run without PostgreSQL? | No: [json-dev-mode.md](json-dev-mode.md) |

No release is made before the languages, accessibility, the final journey and the load run are complete (REL-001).

## Rules for changes

- A behaviour change starts with its requirement. If the specification is wrong, correct it in the same change.
- A new requirement gets a line in [requirement-tests.md](../specification/requirement-tests.md). `node scripts/check-documents.mjs` checks that, and that documents name only what exists.
- Rules and values live in one table in the rules crates. Do not copy them into a gateway or page.
- Database changes are new numbered steps. Applied steps are never edited.
- Do not add fixed sample answers, swallowed errors or tests that skip.

## History

Earlier versions of this page planned a set of database adapters and a tenant layer for several database products. That plan is withdrawn; see [spec-history.md](../specification/spec-history.md).
