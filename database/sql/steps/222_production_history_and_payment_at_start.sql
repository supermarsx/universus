-- Migration 222: production rates have a history, and waiting buildings are unpaid
--
-- A planet's stock is calculated when it is read, for all the time since the
-- last reading. `production_rate_changes` holds the rates that applied during
-- that time. Triggers write it, so no way of changing a rate can miss it.
--
-- rate          a setting key, or 'universe.speed'
-- universe_id   only for the speed of a universe
-- A value that is not valid is never in force; the one before it is kept.

CREATE TABLE IF NOT EXISTS production_rate_changes (
    id BIGSERIAL PRIMARY KEY,
    rate VARCHAR(100) NOT NULL,
    universe_id BIGINT REFERENCES universes(id) ON DELETE CASCADE,
    value_before DOUBLE PRECISION NOT NULL,
    value_after DOUBLE PRECISION NOT NULL,
    changed_at TIMESTAMPTZ NOT NULL,
    CONSTRAINT production_rate_changes_rate_valid CHECK (rate IN (
        'universe.speed', 'resources.production_multiplier', 'resources.metal_multiplier',
        'resources.crystal_multiplier', 'resources.deuterium_multiplier'
    )),
    CONSTRAINT production_rate_changes_scope_valid
        CHECK ((rate = 'universe.speed') = (universe_id IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_production_rate_changes_time
    ON production_rate_changes (changed_at, id);

CREATE OR REPLACE FUNCTION production_rate_value(
    p_text TEXT, p_lowest NUMERIC, p_highest NUMERIC
) RETURNS DOUBLE PRECISION LANGUAGE sql IMMUTABLE AS $$
    SELECT parsed.value::DOUBLE PRECISION
    FROM (SELECT CASE WHEN p_text ~ '^\s*\d{1,9}(\.\d{1,9})?\s*$'
                      THEN p_text::NUMERIC END AS value) AS parsed
    WHERE parsed.value >= COALESCE(p_lowest, 0)
      AND (p_highest IS NULL OR parsed.value <= p_highest)
$$;

CREATE OR REPLACE FUNCTION record_production_setting() RETURNS trigger LANGUAGE plpgsql
SET search_path = public, pg_temp AS $$
DECLARE
    old_value DOUBLE PRECISION :=
        production_rate_value(OLD.current_value, OLD.min_value, OLD.max_value);
    new_value DOUBLE PRECISION :=
        production_rate_value(NEW.current_value, NEW.min_value, NEW.max_value);
BEGIN
    IF old_value IS NULL THEN
        SELECT value_after INTO old_value FROM production_rate_changes
        WHERE rate = NEW.parameter_key ORDER BY changed_at DESC, id DESC LIMIT 1;
    END IF;
    new_value := COALESCE(new_value, old_value);
    IF new_value IS NOT NULL THEN
        INSERT INTO production_rate_changes (rate, value_before, value_after, changed_at)
        VALUES (NEW.parameter_key, COALESCE(old_value, new_value), new_value, clock_timestamp());
    END IF;
    RETURN NULL;
END $$;

DROP TRIGGER IF EXISTS config_parameters_production_history ON config_parameters;
CREATE TRIGGER config_parameters_production_history
    AFTER UPDATE OF current_value ON config_parameters FOR EACH ROW
    WHEN (OLD.current_value IS DISTINCT FROM NEW.current_value AND NEW.parameter_key IN (
        'resources.production_multiplier', 'resources.metal_multiplier',
        'resources.crystal_multiplier', 'resources.deuterium_multiplier'
    ))
    EXECUTE FUNCTION record_production_setting();

CREATE OR REPLACE FUNCTION record_universe_speed() RETURNS trigger LANGUAGE plpgsql
SET search_path = public, pg_temp AS $$
BEGIN
    INSERT INTO production_rate_changes
        (rate, universe_id, value_before, value_after, changed_at)
    VALUES ('universe.speed', NEW.id, OLD.speed, NEW.speed, clock_timestamp());
    RETURN NULL;
END $$;

DROP TRIGGER IF EXISTS universes_production_history ON universes;
CREATE TRIGGER universes_production_history
    AFTER UPDATE OF speed ON universes FOR EACH ROW
    WHEN (OLD.speed IS DISTINCT FROM NEW.speed)
    EXECUTE FUNCTION record_universe_speed();

-- Changes that were saved before this step.
INSERT INTO production_rate_changes (rate, value_before, value_after, changed_at)
SELECT known.parameter_key, known.value_before, known.value_after, known.changed_at
FROM (
    SELECT change.change_id, setting.parameter_key,
           change.applied_at AT TIME ZONE 'UTC' AS changed_at,
           production_rate_value(change.old_value, setting.min_value, setting.max_value)
               AS value_before,
           production_rate_value(change.new_value, setting.min_value, setting.max_value)
               AS value_after
    FROM config_change_history AS change
    JOIN config_parameters AS setting USING (parameter_id)
    WHERE setting.parameter_key IN (
        'resources.production_multiplier', 'resources.metal_multiplier',
        'resources.crystal_multiplier', 'resources.deuterium_multiplier'
    ) AND change.applied_at IS NOT NULL
) AS known
WHERE known.value_before IS NOT NULL AND known.value_after IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM production_rate_changes)
ORDER BY known.changed_at, known.change_id;

-- A building is paid when its construction starts. Every order that exists now
-- was paid when it was given.
ALTER TABLE construction_queue ADD COLUMN IF NOT EXISTS paid BOOLEAN NOT NULL DEFAULT TRUE;
COMMENT ON COLUMN construction_queue.paid IS
    'Whether the cost was taken from the planet. Nothing is returned for an unpaid order.';
