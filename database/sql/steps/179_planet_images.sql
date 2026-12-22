-- Migration 179: pictures of planets and moons
--
-- moons.visual_seed says what a moon looks like. A new moon at the same place
-- is another row and so another picture. Moons from before this step keep NULL
-- and are read as moon_visual_seed(id, planet_id), which never changes: filling
-- them in would rewrite the table under a lock (11 s for 200000 moons).
--
-- planet_images holds every picture that was asked for, waiting or finished.
-- What it shows is the key, so no picture is stored or drawn twice. The table
-- is used in one database only: the directory if there are several shards,
-- otherwise the game database. app-planet-worker draws the waiting rows.

ALTER TABLE moons ADD COLUMN IF NOT EXISTS visual_seed BIGINT;

-- 52 bits, so the value is exact in JSON and JavaScript.
CREATE OR REPLACE FUNCTION moon_visual_seed(p_moon INTEGER, p_planet INTEGER)
RETURNS BIGINT LANGUAGE sql IMMUTABLE AS $$
    SELECT ('x' || substr(encode(sha256(convert_to(
        format('universus:moon:%s:%s', p_moon, p_planet), 'UTF8')), 'hex'), 1, 13))::BIT(52)::BIGINT
$$;

-- For inserts that name no seed, so that none can forget it.
CREATE OR REPLACE FUNCTION fill_moon_visual_seed() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    NEW.visual_seed := COALESCE(NEW.visual_seed, moon_visual_seed(NEW.id, NEW.planet_id));
    RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS moons_fill_visual_seed ON moons;
CREATE TRIGGER moons_fill_visual_seed BEFORE INSERT ON moons
    FOR EACH ROW EXECUTE FUNCTION fill_moon_visual_seed();

CREATE TABLE IF NOT EXISTS planet_images (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    renderer_version INTEGER NOT NULL,
    -- The view and its width, such as 'globe-128' or 'orbit-1280'.
    image VARCHAR(32) NOT NULL,
    archetype VARCHAR(64) NOT NULL,
    seed BIGINT NOT NULL,
    -- 'day', 'quarter', 'crescent' or 'night'.
    phase VARCHAR(16) NOT NULL,
    development SMALLINT NOT NULL,
    -- Waiting rows: lower goes first, then what was looked at last.
    priority SMALLINT NOT NULL,
    asked_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- Not before this time. While `claim` is set, a worker has it until then.
    try_after TIMESTAMPTZ NOT NULL DEFAULT now(),
    claim BIGINT,
    attempts INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    -- WebP. NULL while the picture is waiting.
    content BYTEA,
    drawn_at TIMESTAMPTZ,
    used_at TIMESTAMPTZ,
    CONSTRAINT planet_images_once UNIQUE
        (seed, archetype, image, phase, development, renderer_version),
    CONSTRAINT planet_images_valid CHECK (
        seed >= 0 AND development BETWEEN 0 AND 5
        AND (content IS NULL OR (octet_length(content) > 0
             AND drawn_at IS NOT NULL AND used_at IS NOT NULL AND claim IS NULL))
    )
);

-- The pictures are compressed already.
ALTER TABLE planet_images ALTER COLUMN content SET STORAGE EXTERNAL;

CREATE INDEX IF NOT EXISTS idx_planet_images_waiting
    ON planet_images (priority, asked_at DESC) WHERE content IS NULL;
CREATE INDEX IF NOT EXISTS idx_planet_images_used
    ON planet_images (used_at) WHERE content IS NOT NULL;
