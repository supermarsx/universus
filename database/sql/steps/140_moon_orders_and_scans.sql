-- Migration 140: orders on moons, and the log of phalanx scans
--
-- Moon orders use the same queues as those of planets. The older indexes for
-- due and waiting orders cover planets only.

CREATE INDEX IF NOT EXISTS idx_construction_queue_due_anywhere
    ON construction_queue (end_time, id) WHERE status = 'queued';
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_due_anywhere
    ON shipyard_queue ((LEAST(end_time, next_unit_at)), id) WHERE status = 'queued';
CREATE INDEX IF NOT EXISTS idx_construction_queue_waiting_moon
    ON construction_queue (moon_id, id) WHERE status = 'waiting' AND moon_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_shipyard_queue_waiting_moon
    ON shipyard_queue (moon_id, id) WHERE status = 'waiting' AND moon_id IS NOT NULL;

COMMENT ON COLUMN moons.total_fields IS
    'Fields at creation. The present number follows from the lunar base and the settings.';
COMMENT ON COLUMN moons.used_fields IS
    'Not maintained. The fields in use are the sum of the building levels.';
COMMENT ON COLUMN moons.last_scan_time IS 'Last phalanx scan, in UTC.';
COMMENT ON COLUMN moons.last_jump_time IS 'Last use of the jump gate, in UTC.';

-- Only successful scans (MOO-027). What was seen is not kept.
CREATE TABLE IF NOT EXISTS phalanx_scans (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    moon_id INTEGER NOT NULL REFERENCES moons(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target_galaxy INTEGER NOT NULL,
    target_system INTEGER NOT NULL,
    target_position INTEGER NOT NULL,
    movements INTEGER NOT NULL CHECK (movements >= 0),
    deuterium_cost BIGINT NOT NULL CHECK (deuterium_cost >= 0),
    scanned_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS idx_phalanx_scans_moon ON phalanx_scans (moon_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_phalanx_scans_user ON phalanx_scans (user_id);

-- The flights to and from one planet.
CREATE INDEX IF NOT EXISTS idx_fleets_moving_from
    ON fleets (origin_planet_id) WHERE status IN ('outbound', 'holding', 'returning');
CREATE INDEX IF NOT EXISTS idx_fleets_moving_to
    ON fleets (target_planet_id) WHERE status IN ('outbound', 'holding', 'returning');
