-- Migration 251: a merge that is announced first (UNI-008 to UNI-010)
--
-- A merge needs two universes in maintenance with nothing under way. But
-- maintenance holds every fleet, so a universe with fleets could never get
-- there. Now a merge can begin with the phase 'announced', beside normal play:
-- nothing new starts, everything under way lands, and what is still under way at
-- landing_until ends or comes home at once. When nothing is left, the universes
-- go into maintenance and the phase 'settling' begins, in one transaction.

-- Read by a launch from the row that it locks, so none can slip past an
-- announcement. NULL: launches are possible.
ALTER TABLE universes
    ADD COLUMN IF NOT EXISTS landing_until TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS landing_notice JSONB;
ALTER TABLE universes DROP CONSTRAINT IF EXISTS universes_landing_valid;
ALTER TABLE universes ADD CONSTRAINT universes_landing_valid
    CHECK ((landing_until IS NULL) = (landing_notice IS NULL));
COMMENT ON COLUMN universes.landing_until IS
    'Set while a merge is announced: nothing new starts, and what still flies then is brought home.';

ALTER TABLE universe_merges
    ADD COLUMN IF NOT EXISTS landing_until TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS starts_automatically BOOLEAN NOT NULL DEFAULT FALSE,
    -- The states to go back to, by universe id. NULL without an announcement.
    ADD COLUMN IF NOT EXISTS resume_states JSONB,
    -- Players up to this id have their notice of the announcement.
    ADD COLUMN IF NOT EXISTS told_through INTEGER NOT NULL DEFAULT 0;
ALTER TABLE universe_merges DROP CONSTRAINT IF EXISTS universe_merges_phase_valid;
ALTER TABLE universe_merges ADD CONSTRAINT universe_merges_phase_valid CHECK (
    phase IN ('announced', 'settling', 'switching', 'moving', 'telling', 'done', 'cancelled')
    AND (phase = 'done') = (completed_at IS NOT NULL)
    AND (phase = 'cancelled') = (cancelled_at IS NOT NULL)
    AND (phase <> 'announced' OR landing_until IS NOT NULL)
);

ALTER TABLE universe_changes DROP CONSTRAINT IF EXISTS universe_changes_action_check;
ALTER TABLE universe_changes ADD CONSTRAINT universe_changes_action_check CHECK (action IN (
    'created', 'seed', 'speed', 'registration', 'announcement', 'state', 'merged',
    'merge_announced', 'merge_started', 'merge_cancelled'
));

CREATE OR REPLACE FUNCTION universe_is_landing(p_universe_id BIGINT)
RETURNS BOOLEAN
LANGUAGE SQL
STABLE
AS $$
    SELECT EXISTS (
        SELECT 1 FROM universes WHERE id = p_universe_id AND landing_until IS NOT NULL
    )
$$;
