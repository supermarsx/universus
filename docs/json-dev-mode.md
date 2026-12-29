# Solo saves and multiplayer storage

[Universus Local](standalone.md#start-a-json-world) saves a single colony in a JSON file without a database. Solo saves cannot be imported into a multiplayer universe.

## Why multiplayer requires PostgreSQL

- The rules depend on transactions and row locks: reserving ships, paying for orders, settling battles and trades. A file cannot give these guarantees.
- Gameplay routes of the API gateway answer 503 without a database. The admin API does not start without `DATABASE_URL`.
- The former file adapters only appended SQL text to a file. They never executed it, and no game service used them.
- Sample data shown without a database looked like a working game, but nothing could be played or saved.

The requirements are DAT-001 to DAT-003 in the [backend specification](../specification/spec-rust-backend.md#2-data).

## Local multiplayer

Run PostgreSQL in a container. The [local multiplayer guide](local-multiplayer.md) starts PostgreSQL, the cache, the message broker and the migrations with Docker Compose. Then set `DATABASE_URL` for a service that you start with cargo.

Tests do not need a prepared database. The harness in `crates/platform-testkit` starts a disposable one and removes it afterwards. It never uses `DATABASE_URL`.

## What was removed

The crates for other databases, their list of settings and the folder of tenants are gone; see [spec-history.md](../specification/spec-history.md).

JSON remains a format for requests, exports, language files and `jsonb` columns.

## History

Earlier versions of this page described a local mode with JSON and SQLite adapters, and a tool that moved a script log between adapters. They are summarised in [spec-history.md](../specification/spec-history.md).
