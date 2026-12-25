-- Only mobile ships may travel or stand on a moon. Excavators stay on planets.
ALTER TABLE planets
    ADD COLUMN IF NOT EXISTS salvager BIGINT NOT NULL DEFAULT 0 CHECK (salvager >= 0),
    ADD COLUMN IF NOT EXISTS surveyor BIGINT NOT NULL DEFAULT 0 CHECK (surveyor >= 0),
    ADD COLUMN IF NOT EXISTS excavator BIGINT NOT NULL DEFAULT 0 CHECK (excavator >= 0);
ALTER TABLE moons
    ADD COLUMN IF NOT EXISTS salvager BIGINT NOT NULL DEFAULT 0 CHECK (salvager >= 0),
    ADD COLUMN IF NOT EXISTS surveyor BIGINT NOT NULL DEFAULT 0 CHECK (surveyor >= 0);

ALTER TABLE fleet_mission_ships DROP CONSTRAINT IF EXISTS fleet_mission_ships_type_valid;
ALTER TABLE fleet_mission_ships ADD CONSTRAINT fleet_mission_ships_type_valid CHECK (ship_type IN (
    'small_cargo', 'large_cargo', 'light_fighter', 'heavy_fighter',
    'cruiser', 'battleship', 'battlecruiser', 'bomber', 'destroyer',
    'deathstar', 'recycler', 'espionage_probe', 'colony_ship', 'salvager', 'surveyor'
));
