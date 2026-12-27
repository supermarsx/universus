-- Raise the shipped limit while preserving custom global values, explicit
-- universe overrides and the quantities of already accepted orders.
UPDATE config_parameters
SET max_value = 100000000,
    current_value = CASE WHEN current_value = '100000' AND default_value = '100000'
                         THEN '10000000' ELSE current_value END,
    default_value = CASE WHEN default_value = '100000' THEN '10000000' ELSE default_value END
WHERE parameter_key = 'ships.max_units_per_order';
