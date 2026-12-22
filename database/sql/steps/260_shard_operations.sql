-- Moves of universes between shards, runs of migrations per shard, and what is
-- known about each shard (SHD-015 to SHD-019). Only the directory fills these.
--
-- A move:
--
--   copying       a copy grows on the target, out of sight; players go on playing
--   freezing      the universe is in maintenance and no gateway sends it requests
--   verifying     what changed meanwhile follows; counts and checksums are compared
--   handing_over  the rows leave the source in one transaction, or stay there
--   activating    the copy becomes the universe, and the directory says so
--   done
--
-- Up to and including "verifying" a move can be cancelled and nothing has
-- changed. Afterwards it can only go on, which it does by itself.

ALTER TABLE directory_universes
    -- The open move of the universe. Services ask for its place all the time.
    ADD COLUMN IF NOT EXISTS move_id BIGINT,
    -- Between two shards: no service may use either place.
    ADD COLUMN IF NOT EXISTS closed_for_move BOOLEAN NOT NULL DEFAULT FALSE;

CREATE TABLE IF NOT EXISTS shard_moves (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL,
    source_shard_id TEXT NOT NULL REFERENCES directory_shards (shard_id) ON DELETE RESTRICT,
    target_shard_id TEXT NOT NULL REFERENCES directory_shards (shard_id) ON DELETE RESTRICT,
    phase TEXT NOT NULL DEFAULT 'copying' CHECK (phase IN (
        'copying', 'freezing', 'verifying', 'handing_over', 'activating', 'done', 'cancelled')),
    -- The state that the universe gets back.
    state_before TEXT,
    maintenance_from TIMESTAMPTZ,
    maintenance_until TIMESTAMPTZ,
    rows_total BIGINT NOT NULL DEFAULT 0,
    rows_copied BIGINT NOT NULL DEFAULT 0,
    -- [{"table", "rows", "checksum"}], the same on both sides.
    tables JSONB NOT NULL DEFAULT '[]',
    last_error TEXT,
    failures INTEGER NOT NULL DEFAULT 0,
    cancel_requested BOOLEAN NOT NULL DEFAULT FALSE,
    requested_by INTEGER,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    phase_since TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    CHECK (source_shard_id <> target_shard_id),
    CHECK ((finished_at IS NOT NULL) = (phase IN ('done', 'cancelled')))
);
-- One at a time: a copy takes a good part of what a database can do.
CREATE UNIQUE INDEX IF NOT EXISTS shard_moves_one_open ON shard_moves ((TRUE))
    WHERE finished_at IS NULL;

CREATE TABLE IF NOT EXISTS shard_migration_runs (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    shard_id TEXT NOT NULL REFERENCES directory_shards (shard_id) ON DELETE RESTRICT,
    state TEXT NOT NULL DEFAULT 'waiting'
        CHECK (state IN ('waiting', 'running', 'done', 'failed')),
    last_applied TEXT,
    error TEXT,
    requested_by INTEGER,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    finished_at TIMESTAMPTZ,
    CHECK ((finished_at IS NOT NULL) = (state IN ('done', 'failed')))
);
CREATE UNIQUE INDEX IF NOT EXISTS shard_migration_runs_one_open ON shard_migration_runs (shard_id)
    WHERE finished_at IS NULL;

-- The last measurement of each shard, by the sharding service.
CREATE TABLE IF NOT EXISTS shard_status (
    shard_id TEXT PRIMARY KEY REFERENCES directory_shards (shard_id) ON DELETE CASCADE,
    answering BOOLEAN NOT NULL,
    latency_ms INTEGER,
    report JSONB NOT NULL DEFAULT '{}',
    -- Of the report; a shard that does not answer keeps its last one.
    measured_at TIMESTAMPTZ,
    checked_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

INSERT INTO universe_move_exceptions (table_name, kind)
SELECT name, 'shard'
FROM unnest(ARRAY['shard_moves', 'shard_migration_runs', 'shard_status'])
     AS name
ON CONFLICT (table_name) DO NOTHING;
