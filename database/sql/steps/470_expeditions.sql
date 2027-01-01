-- Leave every existing table and default unchanged. Ship recovery and
-- black holes require explicit non-zero weights in a ten-outcome table.
UPDATE config_parameters SET
 description='Whole percentages for nothing, metal, crystal, deuterium, darkMatter, shipLoss, pirates, aliens, ships and blackHole. Total must be 100. A black hole destroys the entire fleet.'
 WHERE parameter_key='fleet.expedition_outcomes';

INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,min_value,max_value,validation_rules,is_public)
SELECT category_id,'fleet.expedition_'||k,n,d,'number',v,v,lo,hi,'{"integer":true}'::jsonb,true
FROM config_categories CROSS JOIN (VALUES
 ('max_dark_matter','Dark Matter per find','Base maximum before class bonuses.','255',1,10000),
 ('max_ships','Recovered ships','Base maximum of one recovered type, delivered on return.','3',1,100),
 ('hourly_bonus','Exploration bonus','Resource yield increase per full hour on site, up to 12 hours.','0',0,10)
) AS t(k,n,d,v,lo,hi)
WHERE category_name='ships' ON CONFLICT(parameter_key) DO NOTHING;
