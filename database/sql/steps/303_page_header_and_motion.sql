-- More choices of how the site looks: how much room the header of a page takes,
-- whether anything moves, and how strong the space behind the pages is.
-- `auto` follows the device; every other choice holds whatever the device asks for.
-- `motion_asked` is true once the player has chosen, or has answered the
-- question whether to show animations that the device has switched off.
ALTER TABLE theme_preferences
    ADD COLUMN IF NOT EXISTS page_header VARCHAR(8) NOT NULL DEFAULT 'large',
    ADD COLUMN IF NOT EXISTS motion VARCHAR(8) NOT NULL DEFAULT 'auto',
    ADD COLUMN IF NOT EXISTS motion_asked BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS backdrop VARCHAR(8) NOT NULL DEFAULT 'auto';

-- `reduce_motion` was the only choice before. The program writes both, so a
-- second run finds nothing to do, and a program of the version before still
-- reads the wish.
UPDATE theme_preferences
   SET motion = 'reduced', motion_asked = TRUE
 WHERE reduce_motion AND motion = 'auto';

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'theme_preferences_page_header_known'
    ) THEN
        ALTER TABLE theme_preferences ADD CONSTRAINT theme_preferences_page_header_known
            CHECK (page_header IN ('large', 'small', 'off'));
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'theme_preferences_motion_known'
    ) THEN
        ALTER TABLE theme_preferences ADD CONSTRAINT theme_preferences_motion_known
            CHECK (motion IN ('auto', 'always', 'reduced'));
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'theme_preferences_backdrop_known'
    ) THEN
        ALTER TABLE theme_preferences ADD CONSTRAINT theme_preferences_backdrop_known
            CHECK (backdrop IN ('auto', 'normal', 'weak', 'off'));
    END IF;
END $$;
