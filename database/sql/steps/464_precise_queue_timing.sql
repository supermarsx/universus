-- Scheduling policy only. The interval neither changes order deadlines nor
-- belongs to the event-overridable balance settings.
INSERT INTO config_parameters (
    category_id, parameter_key, parameter_name, description,
    data_type, current_value, default_value, is_public, is_editable
)
SELECT category_id, 'gameplay.precise_queue_timing', 'High-precision queue checks',
       'Target 25 ms between gameplay queue checks instead of 250 ms. More frequent checks can increase database load. Order durations stay the same.',
       'boolean', 'false', 'false', FALSE, TRUE
FROM config_categories
WHERE category_name = 'gameplay'
ON CONFLICT (parameter_key) DO NOTHING;
