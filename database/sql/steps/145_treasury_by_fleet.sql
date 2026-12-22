-- Migration 145: treasury deposits and withdrawals travel by fleet (ALL-014)
--
-- The treasury is a station at the outermost position of a system. It is the
-- system of the founder's first planet when the alliance is founded, and it
-- does not move when the founder changes.

ALTER TABLE alliances
    ADD COLUMN IF NOT EXISTS treasury_galaxy INTEGER,
    ADD COLUMN IF NOT EXISTS treasury_system INTEGER;

CREATE OR REPLACE FUNCTION place_alliance_treasury()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.treasury_galaxy IS NULL OR NEW.treasury_system IS NULL THEN
        SELECT planet.galaxy, planet.system
        INTO NEW.treasury_galaxy, NEW.treasury_system
        FROM planets AS planet
        WHERE planet.user_id = NEW.founder_id
        ORDER BY planet.id LIMIT 1;
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS alliances_place_treasury ON alliances;
CREATE TRIGGER alliances_place_treasury
BEFORE INSERT ON alliances
FOR EACH ROW EXECUTE FUNCTION place_alliance_treasury();

UPDATE alliances AS alliance
SET treasury_galaxy = home.galaxy, treasury_system = home.system
FROM (SELECT DISTINCT ON (user_id) user_id, galaxy, system
      FROM planets ORDER BY user_id, id) AS home
WHERE home.user_id = alliance.founder_id
  AND (alliance.treasury_galaxy IS NULL OR alliance.treasury_system IS NULL);

-- 'refund' puts back what a withdrawal had reserved but did not collect.
ALTER TABLE alliance_treasury_entries
    DROP CONSTRAINT IF EXISTS alliance_treasury_entries_kind_check;
ALTER TABLE alliance_treasury_entries
    ADD CONSTRAINT alliance_treasury_entries_kind_check
    CHECK (kind IN ('deposit', 'withdrawal', 'payout', 'refund'));

-- A withdrawal leaves the stock when it is ordered, and is held here until the
-- fleet has loaded it. A deposit is in the cargo of its fleet.
CREATE TABLE IF NOT EXISTS alliance_treasury_deliveries (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    alliance_id INTEGER NOT NULL REFERENCES alliances(id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    planet_id INTEGER REFERENCES planets(id) ON DELETE SET NULL,
    command_id VARCHAR(64) NOT NULL,
    fleet_id INTEGER NOT NULL UNIQUE REFERENCES fleets(id) ON DELETE CASCADE,
    direction TEXT NOT NULL CHECK (direction IN ('deposit', 'withdrawal')),
    metal BIGINT NOT NULL CHECK (metal >= 0),
    crystal BIGINT NOT NULL CHECK (crystal >= 0),
    deuterium BIGINT NOT NULL CHECK (deuterium >= 0),
    small_cargo BIGINT NOT NULL CHECK (small_cargo >= 0),
    large_cargo BIGINT NOT NULL CHECK (large_cargo >= 0),
    -- 'refused': the member had left or lost the right when the fleet arrived.
    status TEXT NOT NULL DEFAULT 'under_way'
        CHECK (status IN ('under_way', 'done', 'refused', 'recalled')),
    ordered_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    ended_at TIMESTAMPTZ,
    CHECK (metal > 0 OR crystal > 0 OR deuterium > 0),
    CHECK ((status = 'under_way') = (ended_at IS NULL)),
    UNIQUE (user_id, command_id)
);
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_deliveries_open
    ON alliance_treasury_deliveries (alliance_id, id DESC) WHERE status = 'under_way';
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_deliveries_user
    ON alliance_treasury_deliveries (user_id, id DESC);
