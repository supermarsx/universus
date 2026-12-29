INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,
                              data_type,current_value,default_value,is_public,is_editable)
SELECT category_id,'gameplay.galaxy_shape','Galaxy shape',
       'Choose a single map shape or a fixed mix based on nearby galaxies. Travel times and distances stay the same.',
       'string','flocculent','flocculent',FALSE,TRUE
FROM config_categories WHERE category_name='gameplay'
ON CONFLICT(parameter_key) DO NOTHING;
