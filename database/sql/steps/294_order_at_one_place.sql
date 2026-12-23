-- What happens at one place happens in its order (FLT-027).
--
-- Fleets and missiles at different places are carried out side by side, by any
-- number of workers. At one place an event waits until everything that is due
-- there before it is over. The order is a comparison of the stored times and
-- never of a clock: the moment, missiles before fleets, the launch, then the
-- number. So it is the same for all workers, and no two events can wait for each
-- other. The number alone does not tell which was launched first: every shard
-- gives its own, and a universe keeps them when it moves (SHD-016).
--
-- A place is a position in a universe. A planet, its moon and its debris field are
-- one, because battles, harvests and the end of a moon concern each other.
--
-- An event that failed has its next attempt as its moment (FLT-018). It holds up
-- nobody until then.

-- The place as one key, and `terminal_at IS NULL` instead of the open states, so
-- that no other index fits. The plan of the function below is kept, and it is
-- often made while the tables are empty: then all indexes look alike, and one
-- that reads every open fleet was taken.
CREATE INDEX IF NOT EXISTS idx_fleets_open_to_place
    ON fleets ((ARRAY[universe_id, target_galaxy, target_system, target_position]::BIGINT[]))
    WHERE terminal_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_fleets_open_from_place
    ON fleets ((ARRAY[universe_id, origin_galaxy, origin_system, origin_position]::BIGINT[]))
    WHERE terminal_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_missile_attacks_open_to_place
    ON missile_attacks
        ((ARRAY[universe_id, target_galaxy, target_system, target_position]::BIGINT[]))
    WHERE resolved_at IS NULL;

CREATE OR REPLACE FUNCTION place_is_busy_before(
    p_universe BIGINT, p_galaxy INTEGER, p_system INTEGER, p_position INTEGER,
    p_moment TIMESTAMPTZ, p_class INTEGER, p_launched TIMESTAMPTZ, p_id INTEGER)
RETURNS BOOLEAN LANGUAGE plpgsql STABLE COST 1000
-- A look takes a tenth of a millisecond, and planning it ten times as long.
SET plan_cache_mode = force_generic_plan
SET enable_seqscan = off AS $$
DECLARE
    place BIGINT[] := ARRAY[p_universe, p_galaxy, p_system, p_position]::BIGINT[];
BEGIN
    RETURN EXISTS (
        SELECT 1 FROM missile_attacks
        WHERE ARRAY[universe_id, target_galaxy, target_system, target_position]::BIGINT[] = place
          AND resolved_at IS NULL
          AND (COALESCE(retry_at, arrives_at), 0, launched_at, id)
              < (p_moment, p_class, p_launched, p_id)
    ) OR EXISTS (
        SELECT 1 FROM fleets
        WHERE ARRAY[universe_id, target_galaxy, target_system, target_position]::BIGINT[] = place
          AND terminal_at IS NULL
          AND status NOT IN ('returning', 'legacy_unclassified')
          AND (COALESCE(retry_at, phase_due_at), 1, departed_at, id)
              < (p_moment, p_class, p_launched, p_id)
    ) OR EXISTS (
        -- Those that come home, and those that would be home by then if their
        -- arrival were not late itself.
        SELECT 1 FROM fleets
        WHERE ARRAY[universe_id, origin_galaxy, origin_system, origin_position]::BIGINT[] = place
          AND terminal_at IS NULL
          AND ((status = 'returning'
                AND (COALESCE(retry_at, phase_due_at), 1, departed_at, id)
                    < (p_moment, p_class, p_launched, p_id))
               OR (status NOT IN ('returning', 'legacy_unclassified')
                   AND COALESCE(retry_at, phase_due_at) < p_moment
                   AND returns_at > arrives_at AND returns_at < p_moment))
    );
END;
$$;

CREATE OR REPLACE FUNCTION fleet_has_to_wait(p_fleet fleets)
RETURNS BOOLEAN LANGUAGE plpgsql STABLE COST 1000 AS $$
DECLARE
    moment TIMESTAMPTZ := COALESCE(p_fleet.retry_at, p_fleet.phase_due_at);
BEGIN
    IF p_fleet.status = 'returning' THEN
        RETURN place_is_busy_before(
            p_fleet.universe_id, p_fleet.origin_galaxy, p_fleet.origin_system,
            p_fleet.origin_position, moment, 1, p_fleet.departed_at, p_fleet.id);
    END IF;
    -- The first of two colony ships gets the last free place of a player.
    IF p_fleet.mission_type = 'colonize' AND p_fleet.status = 'outbound' AND EXISTS (
        SELECT 1 FROM fleets AS other
        WHERE other.universe_id = p_fleet.universe_id AND other.user_id = p_fleet.user_id
          AND other.status = 'outbound' AND other.mission_type = 'colonize'
          AND (COALESCE(other.retry_at, other.phase_due_at), other.departed_at, other.id)
              < (moment, p_fleet.departed_at, p_fleet.id)
    ) THEN
        RETURN TRUE;
    END IF;
    RETURN place_is_busy_before(
        p_fleet.universe_id, p_fleet.target_galaxy, p_fleet.target_system,
        p_fleet.target_position, moment, 1, p_fleet.departed_at, p_fleet.id);
END;
$$;

-- The first fleets that are due and need not wait, locked for the caller. They
-- are read in their order and only until there are enough. A plan that sorts asks
-- for every due fleet whether it has to wait, and after a stop there are
-- thousands: each look then took a second, and more became due than was done.
CREATE OR REPLACE FUNCTION next_due_fleets(p_limit BIGINT, p_put_aside INTEGER[])
RETURNS SETOF INTEGER LANGUAGE plpgsql ROWS 16
SET enable_indexscan = on
SET enable_seqscan = off
SET enable_bitmapscan = off
SET enable_sort = off AS $$
DECLARE
    moment TIMESTAMPTZ := clock_timestamp();
BEGIN
    RETURN QUERY
        SELECT id FROM fleets
        WHERE status IN ('outbound', 'holding', 'returning')
          AND COALESCE(retry_at, phase_due_at) <= moment
          AND phase_due_at <= moment
          AND (resolution_expires_at IS NULL OR resolution_expires_at <= moment)
          AND id <> ALL(p_put_aside)
          AND NOT universe_is_held(universe_id)
          AND NOT fleet_has_to_wait(fleets)
        ORDER BY COALESCE(retry_at, phase_due_at), id
        FOR UPDATE SKIP LOCKED
        LIMIT p_limit;
END;
$$;

CREATE OR REPLACE FUNCTION missiles_have_to_wait(p_attack missile_attacks)
RETURNS BOOLEAN LANGUAGE plpgsql STABLE COST 1000 AS $$
BEGIN
    RETURN place_is_busy_before(
        p_attack.universe_id, p_attack.target_galaxy, p_attack.target_system,
        p_attack.target_position, COALESCE(p_attack.retry_at, p_attack.arrives_at),
        0, p_attack.launched_at, p_attack.id);
END;
$$;
