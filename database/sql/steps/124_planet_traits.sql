-- Migration 124: fields, temperature, type and picture seed of every planet
--
-- The values follow from the planet's universe, id and coordinates, and are
-- stored, so they stay when a planet is moved or its universe is merged.
-- They are filled in by a trigger, so no INSERT can forget them. Whatever an
-- INSERT supplies itself, such as a restored row, is kept.
--
-- fields_base        building fields before terraformers
-- temperature        highest temperature in degrees Celsius
-- temperature_min    lowest temperature
-- planet_type        family of the picture, a key of game-planet-visuals
-- visual_archetype   kind within that family, also from game-planet-visuals
-- visual_seed        52 bits, so it is exact in JSON and JavaScript

ALTER TABLE planets
    ADD COLUMN IF NOT EXISTS fields_base INTEGER,
    ADD COLUMN IF NOT EXISTS temperature_min INTEGER,
    ADD COLUMN IF NOT EXISTS visual_archetype VARCHAR(64);

-- With a default the trigger could not tell a supplied value from none.
ALTER TABLE planets
    ALTER COLUMN temperature DROP DEFAULT,
    ALTER COLUMN diameter DROP DEFAULT,
    ALTER COLUMN planet_type DROP DEFAULT;

-- Temperature and field ranges are those of the 2Moons install data (MIT).
CREATE OR REPLACE FUNCTION planet_traits(
    p_universe BIGINT, p_id INTEGER, p_galaxy INTEGER, p_system INTEGER, p_position INTEGER,
    p_home BOOLEAN,
    OUT fields INTEGER, OUT hottest INTEGER, OUT family TEXT, OUT archetype TEXT, OUT seed BIGINT
) LANGUAGE plpgsql IMMUTABLE AS $$
DECLARE
    digest BYTEA := sha256(convert_to(
        format('universus:planet:%s:%s:%s:%s:%s',
               p_universe, p_id, p_galaxy, p_system, p_position), 'UTF8'));
    place INTEGER := LEAST(15, GREATEST(1, p_position));
    ranges RECORD;
BEGIN
    seed := ('x' || substr(encode(digest, 'hex'), 1, 13))::BIT(52)::BIGINT;

    SELECT * INTO ranges FROM (VALUES
        (1, 220, 95, 108), (2, 170, 97, 110), (3, 120, 98, 137),
        (4, 70, 123, 203), (5, 60, 148, 210), (6, 50, 148, 226),
        (7, 40, 141, 273), (8, 30, 169, 246), (9, 20, 161, 238),
        (10, 10, 154, 224), (11, 0, 148, 204), (12, -10, 136, 171),
        (13, -50, 109, 121), (14, -90, 81, 93), (15, -130, 65, 74)
    ) AS t (place_number, coolest_maximum, fewest, most)
    WHERE t.place_number = place;
    hottest := ranges.coolest_maximum
        + (get_byte(digest, 8) * 256 + get_byte(digest, 9)) % 41;
    fields := CASE WHEN p_home THEN 163 ELSE ranges.fewest
        + (get_byte(digest, 10) * 256 + get_byte(digest, 11))
          % (ranges.most - ranges.fewest + 1) END;

    WITH kinds AS (
        SELECT t.kind, t.family_key, SUM(t.weight) OVER (ORDER BY t.kind) AS up_to,
               SUM(t.weight) OVER () AS total
        FROM (VALUES
            (1, 2, 'mercury-like', 'rocky', 20), (1, 2, 'barren-basalt', 'rocky', 15),
            (1, 2, 'lava-magma', 'lava', 20), (1, 2, 'active-volcanic', 'lava', 15),
            (1, 2, 'sulfur-io-like', 'sulfur', 15), (1, 2, 'venus-like', 'clouded', 15),
            (3, 4, 'desert-dune', 'desert', 25), (3, 4, 'red-dune-desert', 'desert', 20),
            (3, 4, 'mars-like', 'desert', 15), (3, 4, 'barren-basalt', 'rocky', 10),
            (3, 4, 'acid-cloud', 'clouded', 15), (3, 4, 'carbon', 'carbon', 15),
            (5, 6, 'swamp-jungle', 'temperate', 25), (5, 6, 'low-water', 'temperate', 20),
            (5, 6, 'temperate-continents', 'temperate', 15), (5, 6, 'desert-dune', 'desert', 15),
            (5, 6, 'greenhouse', 'clouded', 10), (5, 6, 'tidally-locked-eyeball', 'eyeball', 8),
            (5, 6, 'ecumenopolis', 'city', 7),
            (7, 9, 'earth-like', 'temperate', 25), (7, 9, 'temperate-continents', 'temperate', 20),
            (7, 9, 'archipelago', 'temperate', 15), (7, 9, 'megacontinent', 'temperate', 10),
            (7, 9, 'ocean', 'ocean', 15), (7, 9, 'global-ocean', 'ocean', 10),
            (7, 9, 'ecumenopolis', 'city', 5),
            (10, 12, 'ice-age', 'temperate', 25), (10, 12, 'archipelago', 'temperate', 10),
            (10, 12, 'global-ocean', 'ocean', 25), (10, 12, 'snowball', 'ice', 20),
            (10, 12, 'twilight-belt', 'eyeball', 8),
            (10, 12, 'hydrocarbon-titan-like', 'exotic', 7), (10, 12, 'carbon', 'carbon', 5),
            (13, 15, 'cryogenic-ice', 'ice', 15), (13, 15, 'ice-shell', 'ice', 15),
            (13, 15, 'europa-like-ice-ocean', 'ice', 10),
            (13, 15, 'blue-ice-giant', 'ice-giant', 15),
            (13, 15, 'neptune-like-storm-giant', 'ice-giant', 10),
            (13, 15, 'banded-gas-giant', 'gas-giant', 15),
            (13, 15, 'saturn-ring-giant', 'gas-giant', 10),
            (13, 15, 'cold-ammonia-jupiter', 'gas-giant', 10)
        ) AS t (first_place, last_place, kind, family_key, weight)
        WHERE place BETWEEN t.first_place AND t.last_place
    )
    SELECT 'catalog.archetype.' || kinds.kind, kinds.family_key INTO archetype, family
    FROM kinds
    WHERE (get_byte(digest, 12) * 256 + get_byte(digest, 13)) % kinds.total < kinds.up_to
    ORDER BY kinds.up_to LIMIT 1;
END $$;

-- A data-only restore runs with an empty search path.
CREATE OR REPLACE FUNCTION fill_planet_traits() RETURNS trigger LANGUAGE plpgsql
SET search_path = public, pg_temp AS $$
DECLARE
    traits RECORD;
BEGIN
    SELECT * INTO traits FROM planet_traits(
        NEW.universe_id, NEW.id, NEW.galaxy, NEW.system, NEW.position,
        NOT EXISTS (SELECT 1 FROM planets WHERE user_id = NEW.user_id));
    NEW.fields_base := COALESCE(NEW.fields_base, traits.fields);
    NEW.temperature := COALESCE(NEW.temperature, traits.hottest);
    NEW.temperature_min := COALESCE(NEW.temperature_min, NEW.temperature - 40);
    NEW.diameter := COALESCE(NEW.diameter, floor(1000 * sqrt(NEW.fields_base))::INTEGER);
    -- A type without its archetype, or the reverse, would not match.
    IF NEW.planet_type IS NULL OR NEW.visual_archetype IS NULL THEN
        NEW.planet_type := traits.family;
        NEW.visual_archetype := traits.archetype;
    END IF;
    NEW.visual_seed := COALESCE(NEW.visual_seed, traits.seed);
    RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS planets_fill_traits ON planets;
CREATE TRIGGER planets_fill_traits BEFORE INSERT ON planets
    FOR EACH ROW EXECUTE FUNCTION fill_planet_traits();

-- Existing planets. The first planet of a player is the home planet. One that
-- is already built beyond its new size gets that size plus ten fields, so no
-- player loses a building or is stopped by this change.
UPDATE planets AS planet
SET fields_base = GREATEST(traits.fields, built.levels + 10),
    temperature = traits.hottest,
    temperature_min = traits.hottest - 40,
    diameter = floor(1000 * sqrt(GREATEST(traits.fields, built.levels + 10)))::INTEGER,
    planet_type = traits.family,
    visual_archetype = traits.archetype,
    visual_seed = COALESCE(planet.visual_seed, traits.seed)
FROM planets AS source
CROSS JOIN LATERAL planet_traits(
    source.universe_id, source.id, source.galaxy, source.system, source.position,
    NOT EXISTS (SELECT 1 FROM planets AS earlier
                WHERE earlier.user_id = source.user_id AND earlier.id < source.id)
) AS traits
CROSS JOIN LATERAL (
    SELECT (COALESCE(source.metal_mine, 0) + COALESCE(source.crystal_mine, 0)
        + COALESCE(source.deuterium_synthesizer, 0) + COALESCE(source.solar_plant, 0)
        + COALESCE(source.fusion_reactor, 0) + COALESCE(source.metal_storage, 0)
        + COALESCE(source.crystal_storage, 0) + COALESCE(source.deuterium_tank, 0)
        + COALESCE(source.robotics_factory, 0) + COALESCE(source.shipyard, 0)
        + COALESCE(source.research_lab, 0) + COALESCE(source.nanite_factory, 0)
        + COALESCE(source.terraformer, 0) + COALESCE(source.missile_silo, 0)
        + COALESCE(source.alliance_depot, 0) + COALESCE(source.space_dock, 0)
        + (SELECT COUNT(*) FROM construction_queue AS queue
           WHERE queue.planet_id = source.id AND queue.status IN ('queued', 'processing'))
        )::INTEGER AS levels
) AS built
WHERE planet.id = source.id AND planet.fields_base IS NULL;

ALTER TABLE planets
    ALTER COLUMN fields_base SET NOT NULL,
    ALTER COLUMN temperature SET NOT NULL,
    ALTER COLUMN temperature_min SET NOT NULL,
    ALTER COLUMN diameter SET NOT NULL,
    ALTER COLUMN planet_type SET NOT NULL,
    ALTER COLUMN visual_archetype SET NOT NULL,
    ALTER COLUMN visual_seed SET NOT NULL;

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint WHERE conname = 'planets_traits_valid') THEN
        ALTER TABLE planets ADD CONSTRAINT planets_traits_valid CHECK (
            fields_base > 0 AND temperature_min <= temperature AND visual_seed >= 0
        );
    END IF;
END $$;
