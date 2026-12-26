-- NULL keeps the light or dark variant of the player's effective theme,
-- including cosmetics already worn when this change is installed.
ALTER TABLE theme_preferences
    ADD COLUMN IF NOT EXISTS theme_mode TEXT
    CHECK (theme_mode IN ('dark', 'light', 'auto', 'planet', 'local'));
