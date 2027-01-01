-- Leave existing players on the inherited display. Older clients omit the
-- column on inserts and updates, so changing appearance preserves this choice.
ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS order_end_time BOOLEAN;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'buildings.order_end_time', 'Show order completion times',
       'Show the finish date and time instead of the remaining duration by default. Players can choose their own display.',
       'boolean', 'false', 'false', FALSE, TRUE
FROM config_categories WHERE category_name = 'buildings'
ON CONFLICT (parameter_key) DO NOTHING;
