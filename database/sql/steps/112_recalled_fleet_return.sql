-- A recalled fleet turns round before it arrives, so it is home earlier than
-- the arrival it was launched with. The launch check of step 55 refused that:
-- a recall in the first half of the flight always failed.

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
            OR (mission_type <> 'acs_defend' AND hold_seconds = 0)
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
