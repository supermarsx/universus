-- Polling frequency is an operational choice, independent of order durations.
UPDATE config_parameters
SET description = 'Use the configured high-precision interval instead of 250 ms between gameplay queue checks. Order durations stay the same.'
WHERE parameter_key = 'gameplay.precise_queue_timing';

INSERT INTO config_parameters (
    category_id, parameter_key, parameter_name, description,
    data_type, current_value, default_value, min_value, max_value,
    validation_rules, is_public, is_editable
)
SELECT category_id, 'gameplay.queue_interval_ms', 'High-precision queue interval (ms)',
       'Target time between gameplay queue checks when high precision is enabled. Shorter intervals can increase database load.',
       'number', '25', '25', 10, 250, '{"integer":true}'::jsonb, FALSE, TRUE
FROM config_categories
WHERE category_name = 'gameplay'
ON CONFLICT (parameter_key) DO NOTHING;
