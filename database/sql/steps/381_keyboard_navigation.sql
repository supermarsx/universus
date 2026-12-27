-- Players opt in individually. An empty map follows the universe's live defaults.
ALTER TABLE theme_preferences
    ADD COLUMN IF NOT EXISTS keyboard_navigation BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS keyboard_keys JSONB NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(keyboard_keys) = 'object');

INSERT INTO config_categories(category_name, display_name, description, sort_order)
VALUES ('navigation', 'Keyboard navigation', 'Optional shortcuts to player pages.', 77)
ON CONFLICT (category_name) DO NOTHING;
INSERT INTO config_parameters(category_id, parameter_key, parameter_name, description,
                              data_type, current_value, default_value, is_public, is_editable)
SELECT category_id, key, label, help, kind, initial, initial, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('navigation.keyboard_enabled', 'Allow keyboard navigation',
     'Players must opt in. Turning this off keeps their preferences.', 'boolean', 'true'),
    ('navigation.keyboard_keys', 'Default shortcuts',
     'Use a different lowercase letter or digit for each shortcut. Leave a destination blank to unbind it.', 'string',
     '{"overview":"o","buildings":"b","research":"r","shipyard":"s","fleet":"f","galaxy":"g","messages":"m","alliance":"a","chat":"c","leaderboard":"l","defences":"d","missiles":"i","moons":"u","reports":"p","simulator":"t","notifications":"n","marketplace":"k","achievements":"h","players":"y","shop":"w","matrix-shop":"x","vacation":"v"}')
) s(key,label,help,kind,initial)
WHERE category_name='navigation' ON CONFLICT(parameter_key) DO NOTHING;
