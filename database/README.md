# Universus Database Project

This folder packages the Universus PostgreSQL schema and migrations as a standalone project.

## Contents

- `Dockerfile` builds a custom Postgres image with the schema automatically applied.
- `scripts/init-db.sh` runs during container startup and applies the ordered step files under `sql/steps`.
- `sql/steps/` contains every initialization stage, including the former migrations (numbered so they execute deterministically).

## Usage

The root `docker-compose.yml` references this project as the `database` service. To run the full stack:

```bash
docker-compose up -d database
```

Environment variables (`POSTGRES_DB`, `POSTGRES_USER`, `POSTGRES_PASSWORD`) can be overridden via .env or the compose file as needed.

## Schema rules

- Only the steps in `sql/steps` create or change tables. Services never do, so their database role needs no `CREATE` right.
- An applied step is never edited: `scripts/migrate-db.sh` records its checksum and stops if the content differs. LF and CRLF copies of the same content count as equal.
- A new statement in `crates/platform-db` must prepare against the migrated schema (`tests/schema_contract_postgres.rs`).
