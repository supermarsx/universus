-- Migration 143: fleets that deliver a trade or serve an alliance treasury
--
-- As in step 55, with two more missions. 'trade' flies to a planet. 'treasury'
-- flies to the outermost position of a system, where no planet can be.

ALTER TABLE fleets DROP CONSTRAINT IF EXISTS fleets_source_target_valid;
ALTER TABLE fleets ADD CONSTRAINT fleets_source_target_valid CHECK (
    status = 'legacy_unclassified' OR (
        origin_kind IN ('planet', 'moon')
        AND (
            (origin_kind = 'planet' AND origin_moon_id IS NULL)
            OR (origin_kind = 'moon' AND origin_moon_id IS NOT NULL)
        )
        AND target_kind IN ('planet', 'moon', 'debris', 'empty_coordinate', 'expedition_slot')
        AND (
            (target_kind = 'planet' AND target_planet_id IS NOT NULL AND target_moon_id IS NULL)
            OR (target_kind = 'moon' AND target_planet_id IS NOT NULL AND target_moon_id IS NOT NULL)
            OR (target_kind IN ('debris', 'empty_coordinate', 'expedition_slot')
                AND target_planet_id IS NULL AND target_moon_id IS NULL)
        )
        AND (
            (mission_type IN ('attack', 'espionage', 'acs_attack', 'acs_defend', 'acs_join')
                AND target_kind IN ('planet', 'moon'))
            OR (mission_type IN ('transport', 'deploy') AND target_kind IN ('planet', 'moon'))
            OR (mission_type = 'colonize' AND target_kind = 'empty_coordinate')
            OR (mission_type = 'harvest' AND target_kind = 'debris')
            OR (mission_type = 'expedition' AND target_kind = 'expedition_slot')
            OR (mission_type = 'destroy' AND target_kind = 'moon')
            OR (mission_type = 'trade' AND target_kind = 'planet')
            OR (mission_type = 'treasury' AND target_kind = 'expedition_slot')
        )
    )
);

-- For staff: fleets that failed too often and are still in flight.
CREATE INDEX IF NOT EXISTS idx_fleets_stuck
    ON fleets (failed_attempts DESC, id)
    WHERE failed_attempts > 0 AND status IN ('outbound', 'holding', 'returning');
