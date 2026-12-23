# Database

PostgreSQL 16 with the schema of the game. The Compose services `database`,
`database-migrate` and `backup` use the image that `Dockerfile` here builds.

- `sql/steps/`: numbered files that create and change the schema.
- `scripts/migrate-db.sh`: applies the steps that are missing, in the order of their
  numbers, each completely or not at all. It records a checksum of each, and two runs at
  the same time wait for each other. Compose runs it at every start.
- `scripts/service-role.sh`: creates `universus_service`, the role of the services.
- `scripts/backup/`: backups and restoring; see [docs/DEPLOYMENT.md](../docs/DEPLOYMENT.md#backups).

## A database that Compose does not run

Needs a POSIX shell (on Windows Git Bash or WSL) and the clients `psql` and `pg_isready`:

```sh
export PGHOST=localhost PGPORT=5432 PGUSER=postgres PGPASSWORD=<password> PGDATABASE=universus_rpg
createdb universus_rpg
sh database/scripts/migrate-db.sh
DATABASE_SERVICE_PASSWORD=<another password> sh database/scripts/service-role.sh
```

`sh database/scripts/test-migrations.sh` tests the runner itself in a database of its own.

## Rules for the schema

- Only the steps create or change tables. The role of the services may not.
- An applied step is never edited: the runner stops if its content has changed. LF and
  CRLF copies count as equal. A change is a new step with the next free number.
- A new table needs a line in `crates/platform-db/tests/service_role_rights.txt` and in the
  inventory of personal data, `crates/platform-db/src/privacy/inventory_tables.rs`. Tests
  fail without them.
- Every statement in `crates/platform-db` must be accepted by the migrated schema
  (`crates/platform-db/tests/schema_contract_postgres.rs`).
