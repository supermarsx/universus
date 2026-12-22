-- Migration 123: settings for spy flights and expeditions
--
-- Values an operator has already changed are kept.

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, setting.data_type,
       setting.value, setting.value, setting.min_value, setting.max_value,
       CASE WHEN setting.data_type = 'number' THEN '{"integer": true}'::jsonb END, TRUE
FROM (VALUES
    ('fleet.espionage_launches_per_minute', 'Espionage Launches per Minute',
     'Espionage fleets one player may launch in 60 seconds, over all targets',
     'number', '5', 1::NUMERIC, 1000::NUMERIC),
    ('fleet.espionage_launches_per_target', 'Espionage Launches per Target Player',
     'Espionage fleets one player may launch at the same player in 24 hours; 0 is no limit',
     'number', '10', 0, 10000),
    ('fleet.expedition_outcomes', 'Expedition Outcomes',
     'Chance of each expedition outcome in whole percent; together they must make 100',
     'json', '{"nothing": 45, "metal": 30, "darkMatter": 15, "shipLoss": 10}', NULL, NULL),
    ('fleet.expedition_max_metal', 'Largest Expedition Find',
     'Most metal one expedition can find; free cargo space limits it further',
     'number', '655350', 1, 1000000000)
) AS setting (key, name, description, data_type, value, min_value, max_value)
JOIN config_categories AS category ON category.category_name = 'ships'
ON CONFLICT (parameter_key) DO NOTHING;

-- The combat engine fights at most 20 rounds. A higher value would stop every
-- battle.
UPDATE config_parameters
SET max_value = 20,
    current_value = CASE
        WHEN current_value ~ '^[0-9]{1,9}(\.0+)?$' AND current_value::NUMERIC > 20 THEN '20'
        ELSE current_value
    END
WHERE parameter_key = 'combat.max_battle_rounds';

DO $$
DECLARE
    missing TEXT;
BEGIN
    SELECT string_agg(required.key, ', ' ORDER BY required.key) INTO missing
    FROM (VALUES
        ('fleet.espionage_launches_per_minute'),
        ('fleet.espionage_launches_per_target'),
        ('fleet.expedition_outcomes'),
        ('fleet.expedition_max_metal')
    ) AS required (key)
    WHERE NOT EXISTS (
        SELECT 1 FROM config_parameters WHERE parameter_key = required.key
    );
    IF missing IS NOT NULL THEN
        RAISE EXCEPTION 'fleet settings are missing: %', missing;
    END IF;
END $$;
