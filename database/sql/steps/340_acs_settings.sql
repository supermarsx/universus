-- Group all ACS controls in the same editor. Preserve existing prices, limits,
-- changes and universe overrides by retaining the original parameter keys.
INSERT INTO config_categories (category_name, display_name, description, sort_order)
VALUES ('acs', 'Alliance Combat System (ACS)', 'Joint attacks, joint defence and alliance depots.', 65)
ON CONFLICT (category_name) DO NOTHING;

UPDATE config_parameters
SET category_id = (SELECT category_id FROM config_categories WHERE category_name = 'acs')
WHERE parameter_key IN ('fleet.acs_max_participants', 'fleet.acs_max_delay_percent',
                        'fleet.depot_deuterium_per_hour')
  AND category_id <> (SELECT category_id FROM config_categories WHERE category_name = 'acs');

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, key, label, help, 'boolean', 'true', 'true', TRUE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('fleet.acs_enabled', 'Alliance Combat System (ACS)',
     'Allow new joint attacks and defence missions. Fleets already launched complete their missions.'),
    ('fleet.acs_attack_enabled', 'Joint attacks',
     'Allow players to form attack groups, invite allies and join an attack when ACS is enabled.'),
    ('fleet.acs_defend_enabled', 'Joint defence',
     'Allow players to send defending fleets and extend their stay when ACS is enabled.'),
    ('fleet.acs_pacts_enabled', 'Alliance pacts',
     'Let players in allied alliances participate through a pact when ACS is enabled.')
) AS settings(key, label, help)
WHERE category_name = 'acs'
ON CONFLICT (parameter_key) DO NOTHING;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules,
     is_public, is_editable)
SELECT category_id, key, label, help, 'number', maximum::TEXT, maximum::TEXT, minimum, maximum,
       '{"integer":true}'::JSONB, TRUE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('fleet.acs_max_hold_seconds', 'Maximum defence time (seconds)',
     'Maximum time a defending fleet may stay, including extensions from the alliance depot.', 60, 172800),
    ('fleet.acs_max_invitations', 'Invitations per attack group',
     'Maximum number of invitations an attack group can send in total.', 1, 32),
    ('fleet.acs_max_holding_fleets', 'Maximum defending fleets',
     'Maximum number of defending fleets at one planet, including those still on the way.', 1, 15)
) AS settings(key, label, help, minimum, maximum)
WHERE category_name = 'acs'
ON CONFLICT (parameter_key) DO NOTHING;
