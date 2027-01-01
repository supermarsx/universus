ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS confirm_queue_payment BOOLEAN;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'buildings.confirm_queue_payment', 'Confirm at-risk construction orders',
       'Ask before queuing a building that may lack resources at the start. Players can change this in Appearance.',
       'boolean', 'true', 'true', FALSE, TRUE
FROM config_categories WHERE category_name = 'buildings'
ON CONFLICT (parameter_key) DO NOTHING;
