-- Missiles are stored in the silo of a planet. A moon cannot have a silo.
ALTER TABLE planets
    ADD COLUMN IF NOT EXISTS anti_ballistic_missile BIGINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS interplanetary_missile BIGINT NOT NULL DEFAULT 0;

DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint WHERE conname = 'planets_missiles_not_negative'
    ) THEN
        ALTER TABLE planets
            ADD CONSTRAINT planets_missiles_not_negative
            CHECK (anti_ballistic_missile >= 0 AND interplanetary_missile >= 0);
    END IF;
END $$;
