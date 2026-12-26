-- Minimum time since registration. Existing universes keep immediate access.
INSERT INTO config_categories (category_name, display_name, description, sort_order)
VALUES ('account_age', 'Account age limits',
        'Hours since registration before each action is available. Zero allows immediate access.', 66)
ON CONFLICT (category_name) DO NOTHING;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules,
     is_public, is_editable)
SELECT category_id, key, label, help, 'number', '0', '0', 0, 8760,
       '{"integer":true}'::JSONB, TRUE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('access.trade_min_age_hours', 'Trading (hours)',
     'Both players must meet this minimum to trade on the marketplace. Listing cancellation stays available.'),
    ('access.chat_min_age_hours', 'Chat (hours)',
     'Minimum account age to send messages in any chat channel. Reading and reporting remain available.'),
    ('access.attack_min_age_hours', 'Attacks (hours)',
     'Applies to fleet attacks, joint attacks, moon destruction and missile strikes. Does not stop flights already launched.')
) AS settings(key, label, help)
WHERE category_name = 'account_age'
ON CONFLICT (parameter_key) DO NOTHING;
