-- Locks the services out of a restored database until `app-admin-api recovery
-- release`. service-role.sh and the settling read this. :to, :until, and the list on stdin.
\set ON_ERROR_STOP on
BEGIN;
SET LOCAL client_min_messages = warning;
CREATE SCHEMA IF NOT EXISTS universus_recovery;
CREATE TABLE IF NOT EXISTS universus_recovery.restore (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    restored_to TIMESTAMPTZ NOT NULL,
    lost_until TIMESTAMPTZ NOT NULL,
    started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- When its counters were moved behind every number that was in use.
    numbers_at TIMESTAMPTZ,
    settled_at TIMESTAMPTZ,
    checked_at TIMESTAMPTZ,
    released_at TIMESTAMPTZ,
    -- Numbers only, no names.
    report JSONB
);
-- The restored database may have been restored before, by an older script.
ALTER TABLE universus_recovery.restore ADD COLUMN IF NOT EXISTS numbers_at TIMESTAMPTZ;
-- Numbers of accounts that were erased, from the list kept with the backups.
CREATE TABLE IF NOT EXISTS universus_recovery.erased (
    universe_id BIGINT NOT NULL,
    user_id INTEGER NOT NULL,
    request_id INTEGER NOT NULL,
    erased_at BIGINT NOT NULL
);
TRUNCATE universus_recovery.erased;
-- A restore that was itself restored over is of no interest any more.
UPDATE universus_recovery.restore SET released_at = now() WHERE released_at IS NULL;
INSERT INTO universus_recovery.restore (restored_to, lost_until) VALUES (:'to', :'until');
\copy universus_recovery.erased FROM pstdin WITH (FORMAT csv)
COMMIT;
