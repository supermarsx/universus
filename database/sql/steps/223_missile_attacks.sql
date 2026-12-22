-- Migration 223: missile attacks (SHP-008)
--
-- One row is the flight and later the report. Missiles never come back, so
-- there are only two states, and the change from one to the other happens in
-- the transaction that applies the impact.
--
-- Planets may be deleted while the history stays, so the places are copied.

CREATE TABLE IF NOT EXISTS missile_attacks (
    id INTEGER PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE RESTRICT,
    attacker_id INTEGER NOT NULL REFERENCES users(id),
    -- Owner of the target at launch.
    defender_id INTEGER NOT NULL REFERENCES users(id),
    command_id VARCHAR(128) NOT NULL,
    request_fingerprint BYTEA NOT NULL CHECK (octet_length(request_fingerprint) = 32),
    origin_planet_id INTEGER REFERENCES planets(id) ON DELETE SET NULL,
    origin_galaxy INTEGER NOT NULL,
    origin_system INTEGER NOT NULL,
    origin_position INTEGER NOT NULL,
    target_planet_id INTEGER REFERENCES planets(id) ON DELETE SET NULL,
    target_galaxy INTEGER NOT NULL,
    target_system INTEGER NOT NULL,
    target_position INTEGER NOT NULL,
    missiles BIGINT NOT NULL CHECK (missiles > 0),
    primary_target VARCHAR(40),
    duration_seconds BIGINT NOT NULL CHECK (duration_seconds > 0),
    launched_at TIMESTAMPTZ NOT NULL,
    arrives_at TIMESTAMPTZ NOT NULL,
    status VARCHAR(20) NOT NULL DEFAULT 'in_flight',
    failed_attempts INTEGER NOT NULL DEFAULT 0 CHECK (failed_attempts >= 0),
    retry_at TIMESTAMPTZ,
    -- The report.
    outcome VARCHAR(30),
    intercepted BIGINT,
    destroyed JSONB,
    impact_input JSONB,
    resolved_at TIMESTAMPTZ,
    CONSTRAINT missile_attacks_one_command UNIQUE (attacker_id, command_id),
    CONSTRAINT missile_attacks_same_galaxy CHECK (origin_galaxy = target_galaxy),
    CONSTRAINT missile_attacks_times CHECK (arrives_at > launched_at),
    CONSTRAINT missile_attacks_state CHECK (
        (status = 'in_flight' AND outcome IS NULL AND intercepted IS NULL
            AND destroyed IS NULL AND resolved_at IS NULL)
        OR (status = 'resolved' AND resolved_at IS NOT NULL
            AND intercepted BETWEEN 0 AND missiles AND destroyed IS NOT NULL
            AND outcome IN ('hit', 'intercepted', 'target_gone',
                            'target_changed_hands', 'target_protected'))
    )
);
COMMENT ON TABLE missile_attacks IS
    'Missiles in flight and the reports of their impacts. Personal data of attacker and defender.';
COMMENT ON COLUMN missile_attacks.impact_input IS
    'What the impact was computed from: technology, settings and stock. Staff only.';

CREATE INDEX IF NOT EXISTS idx_missile_attacks_due
    ON missile_attacks ((COALESCE(retry_at, arrives_at)), id) WHERE status = 'in_flight';
CREATE INDEX IF NOT EXISTS idx_missile_attacks_universe_open
    ON missile_attacks (universe_id) WHERE status = 'in_flight';
CREATE INDEX IF NOT EXISTS idx_missile_attacks_attacker ON missile_attacks (attacker_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_missile_attacks_defender ON missile_attacks (defender_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_missile_attacks_origin ON missile_attacks (origin_planet_id);
CREATE INDEX IF NOT EXISTS idx_missile_attacks_target ON missile_attacks (target_planet_id);

-- An impact counts once in a war (ALL-009), as a battle does.
ALTER TABLE war_battles
    ADD COLUMN IF NOT EXISTS missile_attack_id INTEGER;
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'war_battles'::regclass
          AND conname = 'war_battles_missile_attack_fkey'
    ) THEN
        ALTER TABLE war_battles ADD CONSTRAINT war_battles_missile_attack_fkey
            FOREIGN KEY (missile_attack_id) REFERENCES missile_attacks(id) ON DELETE SET NULL;
    END IF;
END $$;
CREATE UNIQUE INDEX IF NOT EXISTS war_battles_one_missile_attack
    ON war_battles (war_id, missile_attack_id) WHERE missile_attack_id IS NOT NULL;
