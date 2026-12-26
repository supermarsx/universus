-- Store the final tier's cosmetic separately from whether the player already owned it.
ALTER TABLE ladder_entries
    ADD COLUMN IF NOT EXISTS reward_cosmetic VARCHAR(60) REFERENCES cosmetics(code),
    ADD COLUMN IF NOT EXISTS reward_cosmetic_granted BOOLEAN NOT NULL DEFAULT FALSE;

CREATE INDEX IF NOT EXISTS ladder_entries_cosmetic_due ON ladder_entries (user_id)
    WHERE reward_cosmetic IS NOT NULL AND reward_paid_at IS NULL;

ALTER TABLE player_cosmetics DROP CONSTRAINT IF EXISTS player_cosmetics_source_check;
ALTER TABLE player_cosmetics ADD CONSTRAINT player_cosmetics_source_check
    CHECK (source IN ('purchase', 'promotion', 'matrix', 'earlier', 'season'));
