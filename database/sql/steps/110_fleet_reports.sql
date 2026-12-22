-- Battle and espionage reports that players can read.
--
-- Combat reports gain what the player-facing report must show (CMB-017) and
-- the battle seed for staff (CMB-013), which no player query may select.
-- Espionage results get a table of their own; a category that was not revealed
-- is NULL there, never zero (ESP-006).

ALTER TABLE combat_reports
    ADD COLUMN IF NOT EXISTS attacker_forces JSONB,
    ADD COLUMN IF NOT EXISTS defender_forces JSONB,
    ADD COLUMN IF NOT EXISTS attacker_technology JSONB,
    ADD COLUMN IF NOT EXISTS defender_technology JSONB,
    ADD COLUMN IF NOT EXISTS defense_rebuilt JSONB,
    ADD COLUMN IF NOT EXISTS moon_destruction JSONB,
    ADD COLUMN IF NOT EXISTS battle_seed BYTEA,
    ADD COLUMN IF NOT EXISTS fought_at TIMESTAMPTZ;
UPDATE combat_reports SET fought_at = battle_time AT TIME ZONE 'UTC' WHERE fought_at IS NULL;
ALTER TABLE combat_reports
    ALTER COLUMN fought_at SET DEFAULT now(),
    ALTER COLUMN fought_at SET NOT NULL;

CREATE TABLE IF NOT EXISTS espionage_reports (
    id SERIAL PRIMARY KEY,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE RESTRICT,
    fleet_id INTEGER,
    spy_id INTEGER NOT NULL,
    target_owner_id INTEGER NOT NULL,
    target_kind TEXT NOT NULL CHECK (target_kind IN ('planet', 'moon')),
    target_galaxy INTEGER NOT NULL,
    target_system INTEGER NOT NULL,
    target_position INTEGER NOT NULL,
    detail_level TEXT NOT NULL
        CHECK (detail_level IN ('resources', 'fleet', 'defense', 'buildings', 'research')),
    probes_sent BIGINT NOT NULL CHECK (probes_sent > 0),
    -- Shown to the target, never to the spy: it would give away the target's
    -- espionage level.
    counter_espionage_chance DOUBLE PRECISION NOT NULL
        CHECK (counter_espionage_chance BETWEEN 0 AND 1),
    resources JSONB NOT NULL,
    ships JSONB,
    defenses JSONB,
    buildings JSONB,
    research JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT espionage_reports_one_per_fleet UNIQUE (fleet_id),
    CONSTRAINT espionage_reports_fleet_fkey FOREIGN KEY (universe_id, fleet_id)
        REFERENCES fleets(universe_id, id) ON DELETE SET NULL (fleet_id),
    CONSTRAINT espionage_reports_spy_fkey FOREIGN KEY (universe_id, spy_id)
        REFERENCES users(universe_id, id) ON DELETE CASCADE,
    CONSTRAINT espionage_reports_target_owner_fkey FOREIGN KEY (universe_id, target_owner_id)
        REFERENCES users(universe_id, id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS idx_espionage_reports_spy ON espionage_reports (spy_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_espionage_reports_target_owner
    ON espionage_reports (target_owner_id);
