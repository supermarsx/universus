-- Existing players can replay the guide on demand. Only new accounts
-- receive automatic onboarding after this update.
ALTER TABLE users ADD COLUMN IF NOT EXISTS quick_start_seen BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE users ALTER COLUMN quick_start_seen SET DEFAULT FALSE;

INSERT INTO config_parameters(category_id, parameter_key, parameter_name, description,
                              data_type, current_value, default_value, is_public, is_editable)
SELECT category_id, key, label, help, 'boolean', 'true', 'true', FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('navigation.quick_start_enabled', 'Quick start guide',
     'Allow players to take the tour and replay it from Settings.'),
    ('navigation.quick_start_automatic', 'Offer the guide on first login',
     'Automatically offer the tour to new players. Players can skip it.')
) s(key,label,help)
WHERE category_name='navigation' ON CONFLICT(parameter_key) DO NOTHING;
