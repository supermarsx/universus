-- Preserve existing boolean server and universe values and legacy clients.
UPDATE config_parameters SET data_type = 'string',
    description = 'Default time display for orders. false = duration, true = finish time, total = duration including queue, both = both durations.'
WHERE parameter_key = 'buildings.order_end_time';

ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS order_duration_mode TEXT
    CHECK (order_duration_mode IN ('total', 'both'));
