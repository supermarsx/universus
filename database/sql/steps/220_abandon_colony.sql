-- Migration 220: a player gives up a colony (PLN-009)
--
-- The planet row goes, and with it the moon, the orders and the space dock. The
-- fleets and battle reports of all players stay. They hold the coordinates of
-- both ends, so only their reference to the planet is cleared.
--
-- The foreign keys still refuse to delete a planet that a fleet or a report
-- refers to. ON DELETE SET NULL would be wrong here: a fleet refers to a planet
-- and its moon through several keys, and once one of them has cleared the planet
-- the key of the moon no longer matches, so the row keeps the id of a moon that
-- is gone. The application clears all of them in one update.

-- One row per colony given up. It is what allows the references to be cleared,
-- and it stays as history. It holds no text written by the player.
CREATE TABLE IF NOT EXISTS planet_abandonments (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE RESTRICT,
    user_id INTEGER NOT NULL,
    -- The planet is gone, and ids are not used again.
    planet_id INTEGER NOT NULL UNIQUE,
    galaxy INTEGER NOT NULL,
    system INTEGER NOT NULL,
    position INTEGER NOT NULL,
    had_moon BOOLEAN NOT NULL,
    -- Stock, units and buildings of the planet and its moon.
    lost JSONB NOT NULL CHECK (jsonb_typeof(lost) = 'object'),
    points_lost BIGINT NOT NULL CHECK (points_lost >= 0),
    abandoned_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    CONSTRAINT planet_abandonments_owner_fkey FOREIGN KEY (universe_id, user_id)
        REFERENCES users (universe_id, id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_planet_abandonments_user
    ON planet_abandonments (user_id, id DESC);
COMMENT ON TABLE planet_abandonments IS
    'Colonies that their owners gave up. Personal data of the owner.';

CREATE OR REPLACE FUNCTION planet_is_abandoned(p_planet_id INTEGER)
RETURNS BOOLEAN LANGUAGE SQL STABLE AS $$
    SELECT EXISTS (SELECT 1 FROM planet_abandonments WHERE planet_id = p_planet_id)
$$;

-- TRUE once the planet the row was aimed at has been given up.
ALTER TABLE fleets
    ADD COLUMN IF NOT EXISTS target_abandoned BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE combat_reports
    ADD COLUMN IF NOT EXISTS target_abandoned BOOLEAN NOT NULL DEFAULT FALSE;

-- As in step 143. A finished fleet may have lost its origin. A target may be
-- lost at any time: fleets of other players that are on their way turn back.
ALTER TABLE fleets ALTER COLUMN origin_planet_id DROP NOT NULL;
ALTER TABLE fleets DROP CONSTRAINT IF EXISTS fleets_source_target_valid;
ALTER TABLE fleets ADD CONSTRAINT fleets_source_target_valid CHECK (
    status = 'legacy_unclassified' OR (
        origin_kind IN ('planet', 'moon')
        AND (
            (origin_planet_id IS NOT NULL
                AND (origin_kind = 'moon') = (origin_moon_id IS NOT NULL))
            OR (origin_planet_id IS NULL AND origin_moon_id IS NULL
                AND status IN ('completed', 'destroyed'))
        )
        AND target_kind IN ('planet', 'moon', 'debris', 'empty_coordinate', 'expedition_slot')
        AND (
            (target_abandoned AND target_kind IN ('planet', 'moon')
                AND target_planet_id IS NULL AND target_moon_id IS NULL)
            OR (target_kind = 'planet' AND target_planet_id IS NOT NULL AND target_moon_id IS NULL)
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

ALTER TABLE combat_reports DROP CONSTRAINT IF EXISTS combat_reports_target_valid;
ALTER TABLE combat_reports ADD CONSTRAINT combat_reports_target_valid CHECK (
    (target_kind IS NULL AND target_planet_id IS NULL AND target_moon_id IS NULL)
    OR (target_abandoned AND target_kind IN ('planet', 'moon')
        AND target_planet_id IS NULL AND target_moon_id IS NULL)
    OR (target_kind = 'planet' AND target_planet_id IS NOT NULL AND target_moon_id IS NULL)
    OR (target_kind = 'moon' AND target_planet_id IS NOT NULL AND target_moon_id IS NOT NULL)
);

-- As in step 55, except that the references to an abandoned planet may be cleared.
CREATE OR REPLACE FUNCTION protect_fleet_launch_facts()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.universe_id IS DISTINCT FROM NEW.universe_id
       OR OLD.user_id IS DISTINCT FROM NEW.user_id
       OR OLD.command_id IS DISTINCT FROM NEW.command_id
       OR OLD.request_fingerprint IS DISTINCT FROM NEW.request_fingerprint
       OR OLD.resolution_seed IS DISTINCT FROM NEW.resolution_seed
       OR OLD.mission_type IS DISTINCT FROM NEW.mission_type
       OR OLD.ships IS DISTINCT FROM NEW.ships
       OR OLD.origin_kind IS DISTINCT FROM NEW.origin_kind
       OR ((OLD.origin_planet_id IS DISTINCT FROM NEW.origin_planet_id
            OR OLD.origin_moon_id IS DISTINCT FROM NEW.origin_moon_id)
           AND NOT (NEW.origin_planet_id IS NULL AND NEW.origin_moon_id IS NULL
                    AND planet_is_abandoned(OLD.origin_planet_id)))
       OR OLD.origin_galaxy IS DISTINCT FROM NEW.origin_galaxy
       OR OLD.origin_system IS DISTINCT FROM NEW.origin_system
       OR OLD.origin_position IS DISTINCT FROM NEW.origin_position
       OR OLD.target_kind IS DISTINCT FROM NEW.target_kind
       OR ((OLD.target_planet_id IS DISTINCT FROM NEW.target_planet_id
            OR OLD.target_moon_id IS DISTINCT FROM NEW.target_moon_id
            OR OLD.target_abandoned IS DISTINCT FROM NEW.target_abandoned)
           AND NOT (NEW.target_planet_id IS NULL AND NEW.target_moon_id IS NULL
                    AND NEW.target_abandoned
                    AND planet_is_abandoned(OLD.target_planet_id)))
       OR OLD.target_galaxy IS DISTINCT FROM NEW.target_galaxy
       OR OLD.target_system IS DISTINCT FROM NEW.target_system
       OR OLD.target_position IS DISTINCT FROM NEW.target_position
       OR OLD.acs_group_id IS DISTINCT FROM NEW.acs_group_id
       OR OLD.distance IS DISTINCT FROM NEW.distance
       OR OLD.fleet_speed IS DISTINCT FROM NEW.fleet_speed
       OR OLD.duration_seconds IS DISTINCT FROM NEW.duration_seconds
       OR OLD.hold_seconds IS DISTINCT FROM NEW.hold_seconds
       OR OLD.movement_fuel_consumed IS DISTINCT FROM NEW.movement_fuel_consumed
       OR OLD.holding_fuel_consumed IS DISTINCT FROM NEW.holding_fuel_consumed
       OR OLD.fuel_consumed IS DISTINCT FROM NEW.fuel_consumed
       OR OLD.cargo_capacity IS DISTINCT FROM NEW.cargo_capacity
       OR OLD.launched_cargo_metal IS DISTINCT FROM NEW.launched_cargo_metal
       OR OLD.launched_cargo_crystal IS DISTINCT FROM NEW.launched_cargo_crystal
       OR OLD.launched_cargo_deuterium IS DISTINCT FROM NEW.launched_cargo_deuterium
       OR OLD.departed_at IS DISTINCT FROM NEW.departed_at
       OR OLD.unadjusted_arrives_at IS DISTINCT FROM NEW.unadjusted_arrives_at
       OR OLD.applied_universe_speed IS DISTINCT FROM NEW.applied_universe_speed
       OR OLD.applied_speed_percent IS DISTINCT FROM NEW.applied_speed_percent
       OR OLD.applied_fuel_multiplier_milli IS DISTINCT FROM NEW.applied_fuel_multiplier_milli
       OR OLD.applied_cargo_multiplier_milli IS DISTINCT FROM NEW.applied_cargo_multiplier_milli
       OR OLD.applied_max_galaxies IS DISTINCT FROM NEW.applied_max_galaxies
       OR OLD.applied_max_systems IS DISTINCT FROM NEW.applied_max_systems
       OR OLD.applied_max_positions IS DISTINCT FROM NEW.applied_max_positions
    THEN
        RAISE EXCEPTION 'fleet launch facts are immutable';
    END IF;
    IF OLD.arrives_at IS DISTINCT FROM NEW.arrives_at THEN
        IF OLD.status <> 'outbound'
           OR OLD.mission_type NOT IN ('acs_attack', 'acs_join')
           OR OLD.acs_group_id IS NULL
           OR OLD.arrival_resolved_at IS NOT NULL
           OR OLD.recalled_at IS NOT NULL
           OR NEW.arrives_at < OLD.arrives_at
           OR NEW.arrival_time IS DISTINCT FROM (NEW.arrives_at AT TIME ZONE 'UTC')
           OR NEW.phase_due_at IS DISTINCT FROM NEW.arrives_at
           OR NEW.returns_at IS DISTINCT FROM
                (NEW.arrives_at + make_interval(secs => NEW.duration_seconds::DOUBLE PRECISION))
           OR NEW.return_time IS DISTINCT FROM (NEW.returns_at AT TIME ZONE 'UTC')
           OR NOT EXISTS (
                SELECT 1 FROM acs_groups AS acs
                WHERE acs.universe_id = OLD.universe_id
                  AND acs.id = OLD.acs_group_id
                  AND acs.status = 'forming'
                  AND acs.rendezvous_at = NEW.arrives_at
                  AND acs.schedule_generation = NEW.acs_schedule_generation
           )
        THEN
            RAISE EXCEPTION 'ACS rendezvous may only move forward to the locked group schedule';
        END IF;
    END IF;
    IF NEW.phase_generation < OLD.phase_generation
       OR NEW.claim_attempt < OLD.claim_attempt
       OR NEW.acs_schedule_generation < OLD.acs_schedule_generation
       OR (OLD.arrival_resolved_at IS NOT NULL
           AND OLD.arrival_resolved_at IS DISTINCT FROM NEW.arrival_resolved_at)
       OR (OLD.hold_resolved_at IS NOT NULL
           AND OLD.hold_resolved_at IS DISTINCT FROM NEW.hold_resolved_at)
       OR (OLD.return_resolved_at IS NOT NULL
           AND OLD.return_resolved_at IS DISTINCT FROM NEW.return_resolved_at)
       OR (OLD.recalled_at IS NOT NULL
           AND OLD.recalled_at IS DISTINCT FROM NEW.recalled_at)
       OR (OLD.terminal_at IS NOT NULL
           AND OLD.terminal_at IS DISTINCT FROM NEW.terminal_at)
       OR (OLD.status = 'outbound'
           AND NEW.status NOT IN ('outbound', 'holding', 'returning', 'completed', 'destroyed'))
       OR (OLD.status = 'holding'
           AND NEW.status NOT IN ('holding', 'returning', 'completed', 'destroyed'))
       OR (OLD.status = 'returning'
           AND NEW.status NOT IN ('returning', 'completed', 'destroyed'))
       OR (OLD.status IN ('completed', 'destroyed', 'legacy_unclassified')
           AND OLD.status IS DISTINCT FROM NEW.status)
    THEN
        RAISE EXCEPTION 'fleet lifecycle state cannot regress';
    END IF;
    RETURN NEW;
END $$;
