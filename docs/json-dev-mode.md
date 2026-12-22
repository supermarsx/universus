# Running without a database: not supported

The user asked to check whether a mode that stores the game in JSON is structurally supported, and to correct the code or the documents. The check was made on 2026-12-21. **The answer is no: PostgreSQL is required.** This page keeps its name because other documents link to it.

## Why it is not possible

- The rules depend on transactions and row locks: reserving ships, paying for orders, settling battles and trades. A file cannot give these guarantees.
- Gameplay routes of the API gateway answer 503 without a database. The admin API does not start without `DATABASE_URL`.
- The former file adapters only appended SQL text to a file. They never executed it, and no game service used them.
- Sample data shown without a database looked like a working game, but nothing could be played or saved.

The requirements are DAT-001 to DAT-003 in the [backend specification](../specification/spec-rust-backend.md#2-data).

## What to do instead

Run PostgreSQL in a container. Docker Compose starts it together with Redis, RabbitMQ and the migrations; the [readme](../readme.md) has the commands. Then set `DATABASE_URL` for a service that you start with cargo.

Tests do not need a prepared database. The harness in `crates/platform-testkit` starts a disposable one and removes it afterwards. It never uses `DATABASE_URL`.

## What is being removed

The unused adapter crates (`adapter-db`, `platform-adapter`), `database/runtime-adapters.json` and `database/tenants` are to be deleted by executor O2, if nothing uses them by then. Do not build on them.

JSON remains a format for requests, exports, language files and `jsonb` columns.

## History

Earlier versions of this page described a local mode with JSON and SQLite adapters, and a tool that moved a script log between adapters. They are summarised in [spec-history.md](../specification/spec-history.md).
