-- The primary identity owns the choice. NULL means show the lobby when
-- more than one character exists. Never auto-select an unowned character.
ALTER TABLE users ADD COLUMN IF NOT EXISTS lobby_universe_id BIGINT;
