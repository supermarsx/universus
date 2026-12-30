-- Replace only the original factory distribution. Custom tables keep their odds.
UPDATE config_parameters SET parameter_name='Largest Metal Find'
 WHERE parameter_key='fleet.expedition_max_metal';
UPDATE config_parameters SET
 description='Whole percentages for nothing, metal, crystal, deuterium, darkMatter, shipLoss, pirates and aliens. Total must be 100.',
 current_value=CASE WHEN current_value::jsonb='{"nothing":45,"metal":30,"darkMatter":15,"shipLoss":10}'::jsonb
 THEN '{"nothing":25,"metal":30,"crystal":15,"deuterium":10,"darkMatter":5,"shipLoss":5,"pirates":6,"aliens":4}' ELSE current_value END,
 default_value='{"nothing":25,"metal":30,"crystal":15,"deuterium":10,"darkMatter":5,"shipLoss":5,"pirates":6,"aliens":4}'
 WHERE parameter_key='fleet.expedition_outcomes';

INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,min_value,max_value,validation_rules,is_public)
SELECT category_id,'fleet.expedition_'||k,n,d,'number',v,v,1,m,'{"integer":true}'::jsonb,true
FROM config_categories CROSS JOIN (VALUES
 ('max_crystal','Largest Crystal Find','Maximum crystal found before the cargo limit.','327675',1000000000),
 ('max_deuterium','Largest Deuterium Find','Maximum deuterium found before the cargo limit.','218450',1000000000),
 ('pirate_percent','Pirate fleet strength','Percentage of each ship type mirrored before encounter difficulty. Pirates have three fewer combat levels and one fighter escort.','30',200),
 ('alien_percent','Alien fleet strength','Percentage of each ship type mirrored before encounter difficulty. Aliens have three more combat levels and one fighter escort.','50',200)
) AS t(k,n,d,v,m)
WHERE category_name='ships' ON CONFLICT(parameter_key) DO NOTHING;
