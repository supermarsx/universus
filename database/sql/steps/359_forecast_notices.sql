-- NULL inherits the universe or platform default. Dismissing a notice
-- never changes the forecast itself or other appearance choices.
ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS show_forecast_notice BOOLEAN;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'buildings.forecast_notice', 'Construction forecast notice',
       'Show the explanation above building cards by default. Players can dismiss it or restore it in Appearance.',
       'boolean', 'true', 'true', FALSE, TRUE
FROM config_categories WHERE category_name = 'buildings'
ON CONFLICT (parameter_key) DO NOTHING;
