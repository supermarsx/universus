-- Settings and life cycle of a universe (UNI-004 to UNI-006).

-- The default differs per row, so every existing universe gets its own seed.
-- Seeds stay below 2^53, which JSON clients keep exact.
ALTER TABLE universes
    ADD COLUMN IF NOT EXISTS seed BIGINT NOT NULL
        DEFAULT floor(random() * 9007199254740991)::BIGINT,
    ADD COLUMN IF NOT EXISTS fleet_speed_multiplier_milli INTEGER NOT NULL DEFAULT 1000,
    ADD COLUMN IF NOT EXISTS state TEXT NOT NULL DEFAULT 'online',
    ADD COLUMN IF NOT EXISTS announcement JSONB,
    ADD COLUMN IF NOT EXISTS maintenance_notice JSONB,
    ADD COLUMN IF NOT EXISTS maintenance_started_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS closed_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS merged_into BIGINT;

-- Flights refuse a speed above 1000 already, so such a universe cannot be in play.
UPDATE universes SET speed = 1000 WHERE speed > 1000;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'universes'::regclass AND conname = 'universes_settings_valid'
    ) THEN
        ALTER TABLE universes ADD CONSTRAINT universes_settings_valid CHECK (
            speed <= 1000
            AND seed BETWEEN 0 AND 9007199254740991
            AND fleet_speed_multiplier_milli BETWEEN 100 AND 100000
            AND state IN ('creating', 'online', 'maintenance', 'closed')
            AND (state = 'maintenance') = (maintenance_started_at IS NOT NULL)
            AND (merged_into IS NULL OR (state = 'closed' AND merged_into <> id))
        );
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'universes'::regclass AND conname = 'universes_merged_into_fkey'
    ) THEN
        ALTER TABLE universes ADD CONSTRAINT universes_merged_into_fkey
            FOREIGN KEY (merged_into) REFERENCES universes(id) ON DELETE RESTRICT;
    END IF;
END $$;

COMMENT ON COLUMN universes.announcement IS 'Text per language tag, or NULL for none.';

-- For every worker that resolves timed events: leave out rows of a held
-- universe. They stay due and are resolved when maintenance ends.
CREATE OR REPLACE FUNCTION universe_is_held(p_universe_id BIGINT)
RETURNS BOOLEAN
LANGUAGE SQL
STABLE
AS $$
    SELECT EXISTS (
        SELECT 1 FROM universes WHERE id = p_universe_id AND state = 'maintenance'
    )
$$;

-- Who changed what. The person may belong to another universe or, later, to
-- another shard, so there is no foreign key to users.
CREATE TABLE IF NOT EXISTS universe_changes (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE CASCADE,
    action TEXT NOT NULL CHECK (action IN (
        'created', 'seed', 'speed', 'registration', 'announcement', 'state', 'merged'
    )),
    actor_user_id INTEGER,
    actor_universe_id BIGINT,
    before_value JSONB,
    after_value JSONB,
    changed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_universe_changes_universe
    ON universe_changes (universe_id, id DESC);

-- Old rows may be deleted by retention, never altered.
CREATE OR REPLACE FUNCTION reject_universe_change_update()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    RAISE EXCEPTION 'universe changes cannot be altered' USING ERRCODE = '55000';
END $$;

DROP TRIGGER IF EXISTS universe_changes_immutable ON universe_changes;
CREATE TRIGGER universe_changes_immutable
    BEFORE UPDATE ON universe_changes
    FOR EACH ROW EXECUTE FUNCTION reject_universe_change_update();
