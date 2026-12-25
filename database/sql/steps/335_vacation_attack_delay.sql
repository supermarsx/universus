-- Pending attacks delay protection, never the deadline of an existing wait.
ALTER TABLE users ADD COLUMN IF NOT EXISTS vacation_pending_until TIMESTAMPTZ;

INSERT INTO config_categories (category_name, display_name, description, sort_order)
VALUES ('vacation', 'Vacation mode', 'Protection while attacks are approaching.', 85)
ON CONFLICT (category_name) DO NOTHING;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules,
     is_public, is_editable)
SELECT category_id, key, label, help, 'number', initial, initial, minimum, 1440,
       '{"integer":true}'::JSONB, TRUE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('vacation.attack_window_minutes', 'Incoming attack window (minutes)',
     'Delay vacation for attacks arriving within this many minutes. Set to zero to disable the delay.', '60', 0),
    ('vacation.max_pending_minutes', 'Maximum attack delay (minutes)',
     'Maximum time an incoming attack may delay a vacation. Further attacks cannot extend this deadline.', '360', 1)
) AS settings(key, label, help, initial, minimum)
WHERE category_name = 'vacation'
ON CONFLICT (parameter_key) DO NOTHING;
