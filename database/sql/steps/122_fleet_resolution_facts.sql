-- Migration 122: facts the fleet resolver needs
--
-- * Expeditions may stay at their target for up to 48 hours (FLT-011).
-- * A fleet remembers who owned its target at launch, so an arrival can tell
--   that the target changed hands, and spy flights can be counted per target.
-- * A battle keeps everything it was computed from except the seed, which has
--   its own column: a report stays reproducible after a settings change.

ALTER TABLE fleets
    ADD COLUMN IF NOT EXISTS target_owner_id INTEGER;
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'fleets'::regclass AND conname = 'fleets_target_owner_fkey'
    ) THEN
        ALTER TABLE fleets ADD CONSTRAINT fleets_target_owner_fkey
            FOREIGN KEY (target_owner_id) REFERENCES users(id) ON DELETE SET NULL;
    END IF;
END $$;

-- Fleets launched before this step: the owner today is the best answer there is.
UPDATE fleets AS fleet
SET target_owner_id = planet.user_id
FROM planets AS planet
WHERE planet.id = fleet.target_planet_id
  AND fleet.target_owner_id IS NULL
  AND fleet.status IN ('outbound', 'holding', 'returning', 'completed', 'destroyed');

CREATE OR REPLACE FUNCTION protect_fleet_target_owner()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    -- NULL is allowed: that is what deleting the account does.
    IF NEW.target_owner_id IS NOT NULL
       AND NEW.target_owner_id IS DISTINCT FROM OLD.target_owner_id THEN
        RAISE EXCEPTION 'fleet launch facts are immutable';
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS fleets_target_owner_immutable ON fleets;
CREATE TRIGGER fleets_target_owner_immutable
BEFORE UPDATE OF target_owner_id ON fleets
FOR EACH ROW EXECUTE FUNCTION protect_fleet_target_owner();

CREATE INDEX IF NOT EXISTS idx_fleets_espionage_launches
    ON fleets (user_id, departed_at DESC)
    WHERE mission_type = 'espionage';
CREATE INDEX IF NOT EXISTS idx_fleets_target_owner
    ON fleets (target_owner_id)
    WHERE target_owner_id IS NOT NULL;

-- As in step 112, with a hold time for expeditions.
ALTER TABLE fleets DROP CONSTRAINT IF EXISTS fleets_launch_facts_valid;
ALTER TABLE fleets ADD CONSTRAINT fleets_launch_facts_valid CHECK (
    status = 'legacy_unclassified' OR (
        distance > 0 AND fleet_speed > 0 AND duration_seconds > 0
        AND hold_seconds >= 0
        AND movement_fuel_consumed >= 0 AND holding_fuel_consumed >= 0
        AND fuel_consumed = movement_fuel_consumed + holding_fuel_consumed
        AND cargo_capacity >= 0
        AND cargo_metal >= 0 AND cargo_crystal >= 0 AND cargo_deuterium >= 0
        AND launched_cargo_metal >= 0
        AND launched_cargo_crystal >= 0
        AND launched_cargo_deuterium >= 0
        AND applied_universe_speed BETWEEN 1 AND 1000
        AND applied_speed_percent BETWEEN 10 AND 100
        AND applied_fuel_multiplier_milli BETWEEN 1 AND 100000
        AND applied_cargo_multiplier_milli BETWEEN 1 AND 100000
        AND (
            (mission_type = 'acs_defend' AND hold_seconds BETWEEN 60 AND 172800)
            OR (mission_type = 'expedition' AND hold_seconds BETWEEN 0 AND 172800)
            OR (mission_type NOT IN ('acs_defend', 'expedition') AND hold_seconds = 0)
        )
        AND origin_galaxy BETWEEN 1 AND applied_max_galaxies
        AND target_galaxy BETWEEN 1 AND applied_max_galaxies
        AND origin_system BETWEEN 1 AND applied_max_systems
        AND target_system BETWEEN 1 AND applied_max_systems
        AND origin_position BETWEEN 1 AND applied_max_positions
        AND target_position BETWEEN 1 AND applied_max_positions + 1
        AND arrives_at > departed_at
        AND unadjusted_arrives_at > departed_at
        AND arrives_at >= unadjusted_arrives_at
        AND (returns_at >= arrives_at
             OR (recalled_at IS NOT NULL AND returns_at >= recalled_at))
        AND phase_due_at >= departed_at
        AND phase_generation >= 0 AND claim_attempt >= 0
    )
);

-- As in step 55, with 'holding' for expeditions.
ALTER TABLE fleets DROP CONSTRAINT IF EXISTS fleets_transition_shape_valid;
ALTER TABLE fleets ADD CONSTRAINT fleets_transition_shape_valid CHECK (
    status = 'legacy_unclassified' OR (
        (status IN ('completed', 'destroyed')) = (terminal_at IS NOT NULL)
        AND (return_resolved_at IS NULL OR status = 'completed')
        AND (hold_resolved_at IS NULL
             OR (arrival_resolved_at IS NOT NULL AND status IN ('returning', 'completed', 'destroyed')))
        AND (recalled_at IS NULL OR status IN ('returning', 'completed', 'destroyed'))
        AND (status <> 'outbound'
             OR (arrival_resolved_at IS NULL AND return_resolved_at IS NULL
                 AND terminal_at IS NULL AND recalled_at IS NULL))
        AND (status <> 'returning'
             OR (arrival_resolved_at IS NOT NULL OR recalled_at IS NOT NULL))
        AND (status <> 'holding'
             OR (mission_type IN ('acs_defend', 'expedition') AND hold_seconds > 0
                 AND arrival_resolved_at IS NOT NULL AND hold_resolved_at IS NULL
                 AND return_resolved_at IS NULL AND terminal_at IS NULL
                 AND recalled_at IS NULL))
    )
);

ALTER TABLE combat_reports
    ADD COLUMN IF NOT EXISTS battle_input JSONB,
    ADD COLUMN IF NOT EXISTS moon_creation JSONB;
COMMENT ON COLUMN combat_reports.battle_input IS
    'Both sides, stock and settings the battle was computed from. Staff only.';
COMMENT ON COLUMN combat_reports.moon_creation IS
    'The moon roll of this battle: chance and result. NULL if none was made.';
