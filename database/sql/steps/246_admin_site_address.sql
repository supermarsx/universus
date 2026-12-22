-- The secret address of the admin site, and sessions that belong to it
-- (ADM-003, ADM-005, ADM-011).

-- One row. The admin API writes it at its first start; only the command on the
-- host shows it.
CREATE TABLE IF NOT EXISTS admin_site_address (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    -- 32 characters of base32 are 160 random bits.
    slug TEXT NOT NULL CHECK (slug ~ '^[a-z2-7]{32}$'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- A session opened at the admin site. Its token is worth nothing on the player
-- site, and that of a player session nothing on the admin site.
ALTER TABLE auth_sessions ADD COLUMN IF NOT EXISTS staff_site BOOLEAN NOT NULL DEFAULT FALSE;
