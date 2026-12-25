-- Only explicit, validated overrides live here. An absent key follows its global value.
ALTER TABLE universes ADD COLUMN IF NOT EXISTS game_settings JSONB NOT NULL
    DEFAULT '{}'::JSONB CHECK (jsonb_typeof(game_settings) = 'object');

-- An explicit pin and its removal each invalidate the universe's balance snapshot.
ALTER TABLE universes ADD COLUMN IF NOT EXISTS game_settings_revision BIGINT NOT NULL DEFAULT 0;
