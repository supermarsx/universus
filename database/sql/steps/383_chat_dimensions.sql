-- Zero in both dimensions restores the responsive default.
ALTER TABLE theme_preferences
    ADD COLUMN IF NOT EXISTS chat_dock_width SMALLINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS chat_dock_height SMALLINT NOT NULL DEFAULT 0;
ALTER TABLE theme_preferences DROP CONSTRAINT IF EXISTS chat_dock_dimensions;
ALTER TABLE theme_preferences ADD CONSTRAINT chat_dock_dimensions CHECK (
    (chat_dock_width = 0 AND chat_dock_height = 0)
    OR (chat_dock_width BETWEEN 240 AND 4096 AND chat_dock_height BETWEEN 240 AND 4096)
);
