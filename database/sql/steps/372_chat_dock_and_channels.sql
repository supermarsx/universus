-- Position is relative to the available travel on each axis (0 to 1000).
ALTER TABLE theme_preferences
    ADD COLUMN chat_dock_x SMALLINT,
    ADD COLUMN chat_dock_y SMALLINT,
    ADD CONSTRAINT chat_dock_pair CHECK (
        (chat_dock_x IS NULL AND chat_dock_y IS NULL) OR
        (chat_dock_x IS NOT NULL AND chat_dock_y IS NOT NULL AND
         chat_dock_x BETWEEN 0 AND 1000 AND chat_dock_y BETWEEN 0 AND 1000)
    );

-- General is virtual and cannot be changed. Archived custom rooms retain their history.
ALTER TABLE staff_chat_channels
    ADD COLUMN archived BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN revision INTEGER NOT NULL DEFAULT 1;
