-- Migration 250: fleets under way and past flights of a player (FLT-023)
--
-- A player has a few fleets under way and, in time, thousands of past flights.
-- Each list reads its own rows only.
CREATE INDEX IF NOT EXISTS idx_fleets_under_way
    ON fleets (universe_id, user_id) WHERE status IN ('outbound', 'holding', 'returning');
CREATE INDEX IF NOT EXISTS idx_fleets_past
    ON fleets (user_id, id DESC) WHERE status IN ('completed', 'destroyed');
