-- Unpinned universes follow both global merchant settings.
INSERT INTO config_parameters
    (category_id,parameter_key,parameter_name,description,data_type,current_value,
     default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id,'gameplay.scrap_percent','Scrap return (%)',
       'Percent of each unit material returned when dismantling stationed ships or defences.',
       'number','35','35',1,100,'{"integer":true}'::jsonb,FALSE,TRUE
FROM config_categories WHERE category_name='gameplay'
ON CONFLICT (parameter_key) DO NOTHING;

INSERT INTO config_parameters
    (category_id,parameter_key,parameter_name,description,data_type,current_value,
     default_value,is_public,is_editable)
SELECT category_id,'gameplay.scrap_enabled','Scrap merchant',
       'Allow players to dismantle ships and defences stationed on their planets.',
       'boolean','false','false',FALSE,TRUE
FROM config_categories WHERE category_name='gameplay'
ON CONFLICT (parameter_key) DO NOTHING;
