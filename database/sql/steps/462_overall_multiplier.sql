-- The overall factor composes with the four specialist settings. The
-- switches are independent so events may temporarily opt a subsystem out.
INSERT INTO config_parameters(category_id, parameter_key, parameter_name, description,
                              data_type, current_value, default_value, min_value, max_value,
                              is_public, is_editable)
SELECT category_id, 'gameplay.overall_' || k, title, explanation, kind, initial, initial,
       minimum, maximum, TRUE, TRUE
FROM config_categories CROSS JOIN (VALUES
 ('multiplier','Overall speed multiplier','Multiply selected speeds after individual multipliers. Costs stay unchanged.','number','1',0.1,100),
 ('production','Scale resource production','Apply overall speed to base income and mines.','boolean','true',NULL,NULL),
 ('construction','Scale construction','Divide building construction times by overall speed.','boolean','true',NULL,NULL),
 ('research','Scale research','Divide research times by overall speed.','boolean','true',NULL,NULL),
 ('fleet','Scale fleet speed','Multiply fleet speed by overall speed.','boolean','true',NULL,NULL)
) AS setting(k,title,explanation,kind,initial,minimum,maximum)
WHERE category_name='gameplay'
ON CONFLICT(parameter_key) DO NOTHING;

-- Track each component independently. Masking the speed with its switch
-- here would lose rate changes made while an event overrides the switch.
ALTER TABLE production_rate_changes DROP CONSTRAINT production_rate_changes_rate_valid;
ALTER TABLE production_rate_changes ADD CONSTRAINT production_rate_changes_rate_valid CHECK (rate IN (
    'universe.speed', 'resources.production_multiplier', 'resources.metal_multiplier',
    'resources.crystal_multiplier', 'resources.deuterium_multiplier',
    'gameplay.overall_multiplier', 'gameplay.overall_production'
));

CREATE FUNCTION overall_rate(setting text, raw text) RETURNS double precision
LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT CASE WHEN setting='gameplay.overall_production' THEN
        CASE lower(trim(raw)) WHEN 'true' THEN 1 WHEN '1' THEN 1 WHEN 'false' THEN 0 WHEN '0' THEN 0 END
        ELSE production_rate_value(raw,0.1,100) END
$$;

CREATE FUNCTION record_overall_production() RETURNS trigger LANGUAGE plpgsql
SET search_path = public, pg_temp AS $$
DECLARE
    previous jsonb;
    upcoming jsonb;
    scope_id bigint;
    moment timestamptz := clock_timestamp();
BEGIN
    IF TG_TABLE_NAME = 'config_parameters' THEN
        INSERT INTO production_rate_changes(rate, universe_id, value_before, value_after, changed_at)
        SELECT NEW.parameter_key, u.id, a, b, moment
        FROM universes u
        CROSS JOIN overall_rate(OLD.parameter_key, OLD.current_value) a
        CROSS JOIN overall_rate(NEW.parameter_key, NEW.current_value) b
        WHERE NOT (u.game_settings ? NEW.parameter_key) AND a <> b;
        RETURN NULL;
    ELSIF TG_TABLE_NAME = 'universes' THEN
        previous := OLD.game_settings;
        upcoming := NEW.game_settings;
        scope_id := NEW.id;
    ELSE
        -- A merge transition belongs only to the planets of the source.
        SELECT game_settings INTO previous FROM universes WHERE id = NEW.source_id;
        SELECT game_settings INTO upcoming FROM universes WHERE id = NEW.target_id;
        scope_id := NEW.source_id;
        moment := NEW.switched_at;
    END IF;
    INSERT INTO production_rate_changes(rate, universe_id, value_before, value_after, changed_at)
    SELECT parameter_key, scope_id, a, b, moment
    FROM config_parameters
    CROSS JOIN LATERAL overall_rate(parameter_key, COALESCE(previous ->> parameter_key, current_value)) a
    CROSS JOIN LATERAL overall_rate(parameter_key, COALESCE(upcoming ->> parameter_key, current_value)) b
    WHERE parameter_key IN ('gameplay.overall_multiplier','gameplay.overall_production') AND a <> b;
    RETURN NULL;
END $$;

CREATE TRIGGER global_overall_rate AFTER UPDATE OF current_value ON config_parameters
FOR EACH ROW WHEN (OLD.current_value IS DISTINCT FROM NEW.current_value
    AND NEW.parameter_key IN ('gameplay.overall_multiplier','gameplay.overall_production'))
EXECUTE FUNCTION record_overall_production();

CREATE TRIGGER scoped_overall_rate AFTER UPDATE OF game_settings ON universes
FOR EACH ROW WHEN (OLD.game_settings->'gameplay.overall_multiplier' IS DISTINCT FROM NEW.game_settings->'gameplay.overall_multiplier'
    OR OLD.game_settings->'gameplay.overall_production' IS DISTINCT FROM NEW.game_settings->'gameplay.overall_production')
EXECUTE FUNCTION record_overall_production();

CREATE TRIGGER merge_overall_rate AFTER UPDATE OF switched_at ON universe_merges
FOR EACH ROW WHEN (OLD.switched_at IS NULL AND NEW.switched_at IS NOT NULL)
EXECUTE FUNCTION record_overall_production();
