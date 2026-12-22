-- Migration 141: limits on phalanx scans and on attacks at moons
--
-- Values an operator has already changed are kept.

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, 'number',
       setting.value, setting.value, setting.min_value, setting.max_value,
       '{"integer": true}'::jsonb, TRUE
FROM (VALUES
    ('moon.daily_scan_limit', 'Phalanx Scans per Day',
     'Scans one moon can make in a UTC day; 0 is no limit',
     '0', 0::NUMERIC, 100000::NUMERIC),
    ('moon.destroy_launch_pause_seconds', 'Pause between Moon Attacks',
     'Seconds before a player can launch another destroy mission at the same moon; 0 turns the limit off',
     '3600', 0, 604800)
) AS setting (key, name, description, value, min_value, max_value)
JOIN config_categories AS category ON category.category_name = 'universe'
ON CONFLICT (parameter_key) DO NOTHING;

DO $$
BEGIN
    IF (SELECT COUNT(*) FROM config_parameters
        WHERE parameter_key IN ('moon.daily_scan_limit', 'moon.destroy_launch_pause_seconds')) <> 2
    THEN
        RAISE EXCEPTION 'moon settings are missing';
    END IF;
END $$;
