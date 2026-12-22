-- Migration 159: who fought in a battle, and who may read of it (ACS-005, CMB-018)
--
-- Apart from step 230: every battle writes here, also while the later steps are
-- still to come.

-- One row per fleet, and one for the garrison. Battles before this step have no
-- rows; their two sides are in combat_reports.
CREATE TABLE IF NOT EXISTS combat_report_participants (
    report_id INTEGER NOT NULL REFERENCES combat_reports(id) ON DELETE CASCADE,
    side TEXT NOT NULL CHECK (side IN ('attacker', 'defender')),
    -- Place in the forces per round of this side. 0 is the leader or the garrison.
    slot INTEGER NOT NULL CHECK (slot >= 0),
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- None for the garrison.
    fleet_id INTEGER REFERENCES fleets(id) ON DELETE SET NULL,
    technology JSONB NOT NULL,
    forces JSONB NOT NULL,
    losses JSONB NOT NULL,
    rebuilt JSONB NOT NULL DEFAULT '{}',
    -- Hold of the ships that were left, and what of it their own cargo took.
    cargo_capacity BIGINT NOT NULL CHECK (cargo_capacity >= 0),
    cargo_kept BIGINT NOT NULL CHECK (cargo_kept >= 0),
    loot_metal BIGINT NOT NULL DEFAULT 0 CHECK (loot_metal >= 0),
    loot_crystal BIGINT NOT NULL DEFAULT 0 CHECK (loot_crystal >= 0),
    loot_deuterium BIGINT NOT NULL DEFAULT 0 CHECK (loot_deuterium >= 0),
    PRIMARY KEY (report_id, side, slot),
    CONSTRAINT combat_report_loot_fits CHECK (
        (side = 'attacker' OR loot_metal + loot_crystal + loot_deuterium = 0)
        AND (loot_metal + loot_crystal + loot_deuterium = 0
             OR cargo_kept + loot_metal + loot_crystal + loot_deuterium <= cargo_capacity)
    )
);
CREATE INDEX IF NOT EXISTS idx_combat_report_participants_user
    ON combat_report_participants (user_id, report_id);
CREATE INDEX IF NOT EXISTS idx_combat_report_participants_fleet
    ON combat_report_participants (fleet_id) WHERE fleet_id IS NOT NULL;
COMMENT ON TABLE combat_report_participants IS
    'Every fleet and garrison of a battle with its losses and its share of the loot. Personal data of its owner.';

-- The one rule for who may read a battle (CMB-018), for reports and the inbox.
-- Only battles of the universe the player is in now.
CREATE OR REPLACE FUNCTION combat_reports_readable_by(p_user_id INTEGER)
RETURNS SETOF INTEGER LANGUAGE SQL STABLE AS $$
    SELECT report.id
    FROM (
        SELECT id FROM combat_reports WHERE attacker_id = p_user_id
        UNION SELECT id FROM combat_reports WHERE defender_id = p_user_id
        UNION SELECT report_id FROM combat_report_participants WHERE user_id = p_user_id
    ) AS own
    JOIN combat_reports AS report ON report.id = own.id
    JOIN users AS reader ON reader.id = p_user_id AND reader.universe_id = report.universe_id
$$;

-- The side on which a reader fought.
CREATE OR REPLACE FUNCTION combat_report_side(p_report_id INTEGER, p_user_id INTEGER)
RETURNS TEXT LANGUAGE SQL STABLE AS $$
    SELECT CASE WHEN report.attacker_id = p_user_id THEN 'attacker'
                WHEN report.defender_id = p_user_id THEN 'defender'
                ELSE (SELECT side FROM combat_report_participants
                      WHERE report_id = report.id AND user_id = p_user_id
                      ORDER BY side, slot LIMIT 1) END
    FROM combat_reports AS report WHERE report.id = p_report_id
$$;
