-- Migration 158: settings of joint attacks and the alliance depot (ACS-002, ACS-004, ACS-011)
--
-- Apart from step 230, which needs step 220: reading any rule setting needs these
-- rows, also while the later steps are still to come.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, 'number',
       setting.value, setting.value, setting.min_value, setting.max_value,
       '{"integer": true}'::jsonb, TRUE
FROM (VALUES
    ('fleet.acs_max_participants', 'Players in a Joint Attack',
     'Most players in one joint attack, the leader included. For new groups', '5', 2, 16),
    ('fleet.acs_max_delay_percent', 'Delay of a Joint Attack',
     'How much a joining fleet may delay the group, in percent of the remaining time',
     '30', 0, 100),
    ('fleet.depot_deuterium_per_hour', 'Alliance Depot Supply',
     'Deuterium one level of an alliance depot can hand out in an hour',
     '10000', 0, 1000000000)
) AS setting (key, name, description, value, min_value, max_value)
JOIN config_categories AS category ON category.category_name = 'ships'
ON CONFLICT (parameter_key) DO NOTHING;
DO $$
BEGIN
    IF (SELECT COUNT(*) FROM config_parameters WHERE parameter_key IN (
            'fleet.acs_max_participants', 'fleet.acs_max_delay_percent',
            'fleet.depot_deuterium_per_hour')) <> 3 THEN
        RAISE EXCEPTION 'joint attack settings are missing';
    END IF;
END $$;
