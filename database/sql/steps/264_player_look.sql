-- How the site looks for a player (UIX-010 to UIX-012): the chosen theme, two
-- helps for reading, and own CSS from step 25. The CSS is kept as it was typed;
-- the gateway reads it with a parser and an allowlist each time it is used.
ALTER TABLE theme_preferences
    ADD COLUMN IF NOT EXISTS theme_key VARCHAR(60) NOT NULL DEFAULT 'command',
    ADD COLUMN IF NOT EXISTS high_contrast BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS custom_css_enabled BOOLEAN NOT NULL DEFAULT FALSE;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'theme_preferences_custom_css_size'
    ) THEN
        -- Nothing could write this column until now, but an old row must not
        -- stop the step.
        ALTER TABLE theme_preferences ADD CONSTRAINT theme_preferences_custom_css_size
            CHECK (octet_length(custom_css) <= 32768) NOT VALID;
    END IF;
END $$;

-- What a person wrote and chose goes with the account (PRV).
CREATE OR REPLACE FUNCTION users_forget_look()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM theme_preferences WHERE user_id = NEW.id;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS users_forget_look ON users;
CREATE TRIGGER users_forget_look AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW WHEN (OLD.privacy_erased_at IS NULL AND NEW.privacy_erased_at IS NOT NULL)
    EXECUTE FUNCTION users_forget_look();
