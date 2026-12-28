-- NULL keeps existing and newly registered accounts on the universe default.
ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS notification_popup BOOLEAN;

INSERT INTO config_parameters(category_id, parameter_key, parameter_name, description,
                              data_type, current_value, default_value, is_public, is_editable)
SELECT category_id, key, label, help, 'boolean', 'true', 'true', FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('navigation.notification_popup_enabled', 'Allow notification bell popup',
     'Allow the bell to open a compact notification list. When disabled, the bell opens the full notifications page.'),
    ('navigation.notification_popup_default', 'Open notification popup by default',
     'Use the compact list for players who have not chosen how the bell opens. Requires the notification popup to be allowed.')
) s(key,label,help)
WHERE category_name='navigation' ON CONFLICT(parameter_key) DO NOTHING;
