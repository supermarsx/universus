-- History before this step is shared. New events describe the effective
-- production rate of a particular universe, including the moment a planet
-- moves to a universe with different multipliers.
ALTER TABLE production_rate_changes DROP CONSTRAINT IF EXISTS production_rate_changes_scope_valid;
ALTER TABLE production_rate_changes ADD CONSTRAINT production_rate_changes_scope_valid
    CHECK (rate <> 'universe.speed' OR universe_id IS NOT NULL);

CREATE OR REPLACE FUNCTION record_production_setting() RETURNS trigger LANGUAGE plpgsql
SET search_path = public, pg_temp AS $$
DECLARE
    previous DOUBLE PRECISION := production_rate_value(OLD.current_value, OLD.min_value, OLD.max_value);
    updated DOUBLE PRECISION := production_rate_value(NEW.current_value, NEW.min_value, NEW.max_value);
    moment TIMESTAMPTZ := clock_timestamp();
BEGIN
    IF updated IS NULL THEN RETURN NULL; END IF;
    INSERT INTO production_rate_changes (rate, universe_id, value_before, value_after, changed_at)
    SELECT NEW.parameter_key, u.id, COALESCE(previous, (
        SELECT value_after FROM production_rate_changes AS h
        WHERE h.rate = NEW.parameter_key AND (h.universe_id IS NULL OR h.universe_id = u.id)
        ORDER BY changed_at DESC, id DESC LIMIT 1
    ), updated), updated, moment
    FROM universes AS u WHERE NOT (u.game_settings ? NEW.parameter_key);
    RETURN NULL;
END $$;

CREATE OR REPLACE FUNCTION record_scoped_production() RETURNS trigger LANGUAGE plpgsql
SET search_path = public, pg_temp AS $$
DECLARE
    before_settings JSONB;
    after_settings JSONB;
    scope_id BIGINT;
    moment TIMESTAMPTZ;
BEGIN
    IF TG_TABLE_NAME = 'universes' THEN
        before_settings := OLD.game_settings;
        after_settings := NEW.game_settings;
        scope_id := NEW.id;
        moment := clock_timestamp();
    ELSE
        -- RATE_CHANGES includes the source up to and including switched_at.
        -- Existing planets in the destination must never see this transition.
        SELECT game_settings INTO before_settings FROM universes WHERE id = NEW.source_id;
        SELECT game_settings INTO after_settings FROM universes WHERE id = NEW.target_id;
        scope_id := NEW.source_id;
        moment := NEW.switched_at;
    END IF;
    INSERT INTO production_rate_changes (rate, universe_id, value_before, value_after, changed_at)
    SELECT parameter_key, scope_id, old_rate, new_rate, moment
    FROM (
        SELECT parameter_key,
            production_rate_value(COALESCE(before_settings ->> parameter_key, current_value), min_value, max_value) AS old_rate,
            production_rate_value(COALESCE(after_settings ->> parameter_key, current_value), min_value, max_value) AS new_rate
        FROM config_parameters WHERE parameter_key IN (
            'resources.production_multiplier', 'resources.metal_multiplier',
            'resources.crystal_multiplier', 'resources.deuterium_multiplier'
        )
    ) AS rates WHERE old_rate <> new_rate;
    RETURN NULL;
END $$;

DROP TRIGGER IF EXISTS scoped_production_change ON universes;
CREATE TRIGGER scoped_production_change AFTER UPDATE OF game_settings ON universes
    FOR EACH ROW WHEN (OLD.game_settings IS DISTINCT FROM NEW.game_settings)
    EXECUTE FUNCTION record_scoped_production();

DROP TRIGGER IF EXISTS scoped_production_merge ON universe_merges;
CREATE TRIGGER scoped_production_merge AFTER UPDATE OF switched_at ON universe_merges
    FOR EACH ROW WHEN (OLD.switched_at IS NULL AND NEW.switched_at IS NOT NULL)
    EXECUTE FUNCTION record_scoped_production();
