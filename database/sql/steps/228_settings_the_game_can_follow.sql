-- Migration 228: settings the game can follow
--
-- The map settings accepted sizes the planets table refuses, so registrations
-- failed and colony fleets never arrived. They now have the bounds of that
-- table, and a map cannot shrink past what lies on it. Settings that nothing
-- reads are retired: their rows and their history stay, but they are not offered.

ALTER TABLE config_parameters ADD COLUMN IF NOT EXISTS retired_at TIMESTAMPTZ;
COMMENT ON COLUMN config_parameters.retired_at IS
    'Since when nothing reads this setting. A retired setting is kept with its history, but not offered or changed.';

-- The size of the map, held until the transaction ends: a planet waits for a
-- change of the map, and a change for planets being placed.
CREATE OR REPLACE FUNCTION map_place_allowed(
    p_galaxy INTEGER, p_system INTEGER, p_position INTEGER
) RETURNS BOOLEAN AS $$
BEGIN
    PERFORM pg_advisory_xact_lock_shared(hashtextextended('universus:map', 0));
    -- CASE keeps the order: other settings are not numbers.
    RETURN NOT EXISTS (
        SELECT 1 FROM config_parameters
        WHERE CASE parameter_key
                  WHEN 'universe.max_galaxies' THEN p_galaxy > current_value::NUMERIC
                  WHEN 'universe.max_systems' THEN p_system > current_value::NUMERIC
                  WHEN 'universe.max_planets' THEN p_position > current_value::NUMERIC
                  ELSE FALSE END
          AND parameter_key LIKE 'universe.max%'
    );
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION check_planet_on_map() RETURNS TRIGGER AS $$
BEGIN
    IF NOT map_place_allowed(NEW.galaxy, NEW.system, NEW.position) THEN
        RAISE EXCEPTION 'place %:%:% is outside the map', NEW.galaxy, NEW.system, NEW.position
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS planets_on_map_insert ON planets;
CREATE TRIGGER planets_on_map_insert
    BEFORE INSERT ON planets FOR EACH ROW EXECUTE FUNCTION check_planet_on_map();
DROP TRIGGER IF EXISTS planets_on_map_update ON planets;
CREATE TRIGGER planets_on_map_update
    BEFORE UPDATE OF galaxy, system, position ON planets FOR EACH ROW
    WHEN ((OLD.galaxy, OLD.system, OLD.position)
          IS DISTINCT FROM (NEW.galaxy, NEW.system, NEW.position))
    EXECUTE FUNCTION check_planet_on_map();

CREATE OR REPLACE FUNCTION check_map_holds_everything() RETURNS TRIGGER AS $$
DECLARE
    v_size NUMERIC := NEW.current_value::NUMERIC;
    v_planets BIGINT;
    v_debris BIGINT;
BEGIN
    IF v_size >= OLD.current_value::NUMERIC THEN
        RETURN NEW;
    END IF;
    PERFORM pg_advisory_xact_lock(hashtextextended('universus:map', 0));
    SELECT COUNT(*) INTO v_planets FROM planets
    WHERE CASE NEW.parameter_key
              WHEN 'universe.max_galaxies' THEN galaxy
              WHEN 'universe.max_systems' THEN system
              ELSE position END > v_size;
    SELECT COUNT(*) INTO v_debris FROM debris_fields
    WHERE CASE NEW.parameter_key
              WHEN 'universe.max_galaxies' THEN galaxy
              WHEN 'universe.max_systems' THEN system
              ELSE position END > v_size
      AND COALESCE(metal, 0) + COALESCE(crystal, 0) + deuterium > 0;
    IF v_planets + v_debris > 0 THEN
        RAISE EXCEPTION 'cannot be %, because % planet% and % debris field% would lie outside the map',
            NEW.current_value,
            v_planets, CASE WHEN v_planets = 1 THEN '' ELSE 's' END,
            v_debris, CASE WHEN v_debris = 1 THEN '' ELSE 's' END
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS config_parameters_map_size ON config_parameters;
CREATE TRIGGER config_parameters_map_size
    BEFORE UPDATE OF current_value ON config_parameters FOR EACH ROW
    WHEN (OLD.current_value IS DISTINCT FROM NEW.current_value AND NEW.parameter_key IN (
        'universe.max_galaxies', 'universe.max_systems', 'universe.max_planets'))
    EXECUTE FUNCTION check_map_holds_everything();

-- The bounds of planets_galaxy_range, planets_system_range and
-- planets_position_range. Home planets need one of the positions from 4 on.
UPDATE config_parameters AS setting
SET min_value = bound.smallest, max_value = bound.largest
FROM (VALUES ('universe.max_galaxies', 1, 9),
             ('universe.max_systems', 10, 499),
             ('universe.max_planets', 4, 15)) AS bound (key, smallest, largest)
WHERE setting.parameter_key = bound.key
  AND (setting.min_value, setting.max_value)
      IS DISTINCT FROM (bound.smallest::NUMERIC, bound.largest::NUMERIC);

-- Values stored earlier: within the bounds, and at least as large as the
-- outermost planet needs.
DO $$
DECLARE
    v_setting RECORD;
BEGIN
    FOR v_setting IN
        SELECT parameter_id, current_value,
               LEAST(max_value, GREATEST(min_value, current_value::NUMERIC, outermost.place))
                   AS wanted
        FROM config_parameters
        JOIN (SELECT 'universe.max_galaxies' AS key, MAX(galaxy) AS place FROM planets
              UNION ALL SELECT 'universe.max_systems', MAX(system) FROM planets
              UNION ALL SELECT 'universe.max_planets', MAX(position) FROM planets
             ) AS outermost ON outermost.key = parameter_key
        ORDER BY parameter_id
    LOOP
        CONTINUE WHEN v_setting.wanted = v_setting.current_value::NUMERIC;
        UPDATE config_parameters SET current_value = v_setting.wanted::INTEGER::TEXT
        WHERE parameter_id = v_setting.parameter_id;
        INSERT INTO config_change_history
            (parameter_id, change_kind, old_value, new_value, change_reason)
        VALUES (v_setting.parameter_id, 'set', v_setting.current_value,
                v_setting.wanted::INTEGER::TEXT,
                'Migration 228: the map follows the limits of the planets table');
    END LOOP;
END $$;

-- Nothing reads these. Speed and maintenance belong to each universe, sign-in
-- limits and mail delivery to the environment of the services, and every player
-- starts with one planet.
UPDATE config_parameters
SET retired_at = clock_timestamp()
WHERE retired_at IS NULL
  AND parameter_key IN (
    'gameplay.auth_captcha_failure_threshold', 'gameplay.auth_rate_limit_max_attempts',
    'gameplay.auth_rate_limit_window_seconds', 'gameplay.bot_protection_enabled',
    'gameplay.difficulty_factor', 'gameplay.maintenance_mode', 'gameplay.server_name',
    'gameplay.speed', 'universe.player_starting_planets',
    'notifications.email_from_address', 'notifications.email_from_name',
    'notifications.email_provider', 'notifications.mailersend_api_key',
    'notifications.queue_enabled', 'notifications.sendgrid_api_key',
    'notifications.ses_access_key', 'notifications.ses_region',
    'notifications.ses_secret_key', 'notifications.smtp_host',
    'notifications.smtp_password', 'notifications.smtp_port',
    'notifications.smtp_secure', 'notifications.smtp_username',
    'notifications.templates');
UPDATE config_categories AS category
SET is_active = FALSE
WHERE category_name = 'notifications' AND is_active
  AND NOT EXISTS (SELECT 1 FROM config_parameters AS setting
                  WHERE setting.category_id = category.category_id
                    AND setting.retired_at IS NULL);
