-- Personal browser-wide preferences alongside the existing bell settings.
-- Never persist a browser permission or a push subscription.
ALTER TABLE theme_preferences ADD COLUMN browser_notifications JSONB NOT NULL DEFAULT '{}'
    CHECK (jsonb_typeof(browser_notifications) = 'object');

-- Carry existing channel opt-ins forward once. Later per-type choices must
-- never turn the master switch on behind a player's back.
INSERT INTO theme_preferences (user_id, browser_notifications)
SELECT DISTINCT p.user_id, '{"enabled":true}'::jsonb
FROM notification_preferences p JOIN users u ON u.id = p.user_id
WHERE p.desktop_enabled IS TRUE AND u.privacy_erased_at IS NULL AND u.deleted_at IS NULL
ON CONFLICT (user_id) DO UPDATE SET browser_notifications = EXCLUDED.browser_notifications;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, key, label, help, 'boolean', 'true', 'true', FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('notifications.browser_enabled', 'Allow browser notifications',
     'Let players opt into browser notifications for their selected notification types.'),
    ('notifications.browser_preview_allowed', 'Allow browser notification previews',
     'Let players include message text in their browser notifications.'),
    ('notifications.browser_prompt_enabled', 'Allow browser notification prompts',
     'Offer an opt-in prompt. Turning it off still allows manual opt-in in Settings.')
) AS settings(key, label, help)
WHERE category_name = 'notifications' ON CONFLICT (parameter_key) DO NOTHING;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules,
     is_public, is_editable)
SELECT category_id, key, label, help, 'number', minimum::text, minimum::text, minimum, maximum,
       '{"integer":true}'::jsonb, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('notifications.browser_min_priority', 'Minimum browser notification priority',
     'Only notifications at or above this priority can appear in the browser.', 1, 5),
    ('notifications.browser_min_cooldown_seconds', 'Minimum interval between browser notifications',
     'Minimum time in seconds between browser notifications. Zero adds no delay.', 0, 3600)
) AS settings(key, label, help, minimum, maximum)
WHERE category_name = 'notifications' ON CONFLICT (parameter_key) DO NOTHING;
