-- Unset preferences follow the universe setting, then the platform default.
ALTER TABLE theme_preferences
    ADD COLUMN IF NOT EXISTS queue_forecasts BOOLEAN,
    ADD COLUMN IF NOT EXISTS compare_forecasts BOOLEAN;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, key, label, help, 'boolean', 'true', 'true', FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('buildings.queue_forecasts', 'Include the queue in building forecasts',
     'By default, show the effects and completion time after all current construction orders.'),
    ('buildings.compare_forecasts', 'Compare building forecasts',
     'By default, compare forecasts with and without the construction queue in tooltips.')
) AS settings(key, label, help)
WHERE category_name = 'buildings'
ON CONFLICT (parameter_key) DO NOTHING;
