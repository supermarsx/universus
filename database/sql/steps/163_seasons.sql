-- Migration 163: seasons (ACH-008, ACH-009)
--
-- A ladder is a season of one universe. Its state follows from the clock:
-- scheduled, running, closed. The achievement job writes down the scores at the
-- start, and at the end the ranking, once; from then on it does not change.

ALTER TABLE ladders
    ADD COLUMN IF NOT EXISTS universe_id BIGINT REFERENCES universes (id) ON DELETE CASCADE
        DEFERRABLE INITIALLY IMMEDIATE,
    ADD COLUMN IF NOT EXISTS category TEXT NOT NULL DEFAULT 'total',
    -- 'gain': points won since the start. 'score': the score at the end.
    ADD COLUMN IF NOT EXISTS basis TEXT NOT NULL DEFAULT 'gain',
    -- [{"toRank": 1, "darkMatter": 1000}, ...], best rank first.
    ADD COLUMN IF NOT EXISTS rewards JSONB NOT NULL DEFAULT '[]',
    ADD COLUMN IF NOT EXISTS closed_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS cancelled_at TIMESTAMPTZ;
ALTER TABLE ladders DROP CONSTRAINT IF EXISTS ladders_rule_valid;
ALTER TABLE ladders ADD CONSTRAINT ladders_rule_valid CHECK (
    end_time > start_time
    AND category IN ('total', 'economy', 'research', 'military')
    AND basis IN ('gain', 'score')
    AND jsonb_typeof(rewards) = 'array'
    AND (closed_at IS NULL OR cancelled_at IS NULL)
) NOT VALID;
CREATE INDEX IF NOT EXISTS idx_ladders_universe ON ladders (universe_id, end_time);

ALTER TABLE ladder_entries
    ADD COLUMN IF NOT EXISTS baseline BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS reward_dark_matter INTEGER,
    ADD COLUMN IF NOT EXISTS reward_paid_at TIMESTAMPTZ;
CREATE INDEX IF NOT EXISTS idx_ladder_entries_user ON ladder_entries (user_id);
CREATE INDEX IF NOT EXISTS idx_ladder_entries_unpaid
    ON ladder_entries (user_id) WHERE reward_dark_matter > 0 AND reward_paid_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_ladder_entries_rank ON ladder_entries (ladder_id, rank);
