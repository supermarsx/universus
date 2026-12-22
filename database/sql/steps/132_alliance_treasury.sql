-- Migration 132: alliance treasury
--
-- The stock is in alliances. Every change of it writes one row here in the same
-- transaction, with the stock that resulted.

UPDATE alliances
SET metal_treasury = GREATEST(COALESCE(metal_treasury, 0), 0),
    crystal_treasury = GREATEST(COALESCE(crystal_treasury, 0), 0),
    deuterium_treasury = GREATEST(COALESCE(deuterium_treasury, 0), 0)
WHERE metal_treasury IS NULL OR metal_treasury < 0
   OR crystal_treasury IS NULL OR crystal_treasury < 0
   OR deuterium_treasury IS NULL OR deuterium_treasury < 0;
ALTER TABLE alliances
    ALTER COLUMN metal_treasury SET NOT NULL,
    ALTER COLUMN crystal_treasury SET NOT NULL,
    ALTER COLUMN deuterium_treasury SET NOT NULL,
    ADD CONSTRAINT alliances_treasury_not_negative CHECK (
        metal_treasury >= 0 AND crystal_treasury >= 0 AND deuterium_treasury >= 0
    );

CREATE TABLE IF NOT EXISTS alliance_treasury_entries (
    id BIGSERIAL PRIMARY KEY,
    alliance_id INTEGER NOT NULL REFERENCES alliances(id) ON DELETE CASCADE,
    user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
    -- 'payout' is a share of what was left when the alliance ended.
    kind VARCHAR(20) NOT NULL CHECK (kind IN ('deposit', 'withdrawal', 'payout')),
    metal BIGINT NOT NULL CHECK (metal >= 0),
    crystal BIGINT NOT NULL CHECK (crystal >= 0),
    deuterium BIGINT NOT NULL CHECK (deuterium >= 0),
    metal_after BIGINT NOT NULL CHECK (metal_after >= 0),
    crystal_after BIGINT NOT NULL CHECK (crystal_after >= 0),
    deuterium_after BIGINT NOT NULL CHECK (deuterium_after >= 0),
    planet_id INTEGER REFERENCES planets(id) ON DELETE SET NULL,
    command_id VARCHAR(64),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CHECK (metal > 0 OR crystal > 0 OR deuterium > 0),
    UNIQUE (user_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_entries_alliance
    ON alliance_treasury_entries (alliance_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_entries_user
    ON alliance_treasury_entries (user_id, kind, created_at DESC);

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, 'number',
       setting.value, setting.value, 0, 1000000000000, '{"integer": true}'::jsonb, TRUE
FROM (VALUES
    ('alliance.treasury_daily_deposit', 'Daily Treasury Deposit',
     'Resources, all three together, that one player can pay into a treasury in 24 hours',
     '5000000'),
    ('alliance.treasury_daily_withdrawal', 'Daily Treasury Withdrawal',
     'Resources, all three together, that one player can take from a treasury in 24 hours',
     '1000000')
) AS setting (key, name, description, value)
JOIN config_categories AS category ON category.category_name = 'alliances'
ON CONFLICT (parameter_key) DO NOTHING;
DO $$
BEGIN
    IF (SELECT COUNT(*) FROM config_parameters
        WHERE parameter_key IN ('alliance.treasury_daily_deposit',
                                'alliance.treasury_daily_withdrawal')) <> 2 THEN
        RAISE EXCEPTION 'the setting category alliances is missing';
    END IF;
END $$;
