-- Migration 224: range and speed of interplanetary missiles
--
-- Range in systems = levels of impulse drive * range per level - reduction.
-- Flight seconds = (base + seconds per system * systems), divided by the speed
-- of the universe and of its fleets, as for ships.
-- Values an operator has already changed are kept.

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, 'number',
       setting.value, setting.value, setting.min_value, setting.max_value,
       '{"integer": true}'::jsonb, TRUE
FROM (VALUES
    ('missiles.range_per_drive_level', 'Missile Range per Drive Level',
     'Systems an interplanetary missile can cross for each level of impulse drive',
     '5', 0::NUMERIC, 499::NUMERIC),
    ('missiles.range_reduction', 'Missile Range Reduction',
     'Systems taken off the range of interplanetary missiles',
     '1', 0, 499),
    ('missiles.flight_base_seconds', 'Missile Flight Base Time',
     'Seconds every missile flight takes, before the speed of the universe',
     '30', 1, 86400),
    ('missiles.flight_seconds_per_system', 'Missile Flight Time per System',
     'Seconds a missile needs for each system it crosses, before the speed of the universe',
     '60', 0, 86400)
) AS setting (key, name, description, value, min_value, max_value)
JOIN config_categories AS category ON category.category_name = 'ships'
ON CONFLICT (parameter_key) DO NOTHING;

DO $$
BEGIN
    IF (SELECT COUNT(*) FROM config_parameters
        WHERE parameter_key IN ('missiles.range_per_drive_level', 'missiles.range_reduction',
                                'missiles.flight_base_seconds',
                                'missiles.flight_seconds_per_system')) <> 4
    THEN
        RAISE EXCEPTION 'missile settings are missing';
    END IF;
END $$;
