-- Missing keys keep the historic fleet policy. Commerce and diplomacy
-- require explicit opt-in even on accounts created before this migration.
ALTER TABLE bots ADD COLUMN IF NOT EXISTS capabilities JSONB NOT NULL DEFAULT '{}'::jsonb
    CHECK (jsonb_typeof(capabilities) = 'object');
CREATE INDEX IF NOT EXISTS bot_scout_target
    ON espionage_reports (spy_id, target_owner_id, target_galaxy, target_system, target_position, created_at DESC, id DESC)
    WHERE target_kind = 'planet';
