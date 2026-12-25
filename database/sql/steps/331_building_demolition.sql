-- Universe overrides live in universes.game_settings. Leave every universe
-- unpinned so it follows subsequent changes to this global default.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'buildings.demolition_enabled', 'Building demolition',
       'Allow players to demolish one building level at a time.',
       'boolean', 'true', 'true', TRUE, TRUE
FROM config_categories WHERE category_name = 'buildings'
ON CONFLICT (parameter_key) DO NOTHING;
