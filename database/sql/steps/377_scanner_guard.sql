INSERT INTO config_categories(category_name, display_name, description, sort_order)
VALUES ('scanner_guard','Security / scanner protection','Player site. Counts since process start. Apply changes within 30 seconds. Monitor before enabling custom signatures.',76)
ON CONFLICT (category_name) DO NOTHING;
INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,is_public,is_editable)
SELECT category_id,'security.scanner_'||key,label,help,kind,initial,initial,FALSE,TRUE
FROM config_categories CROSS JOIN (VALUES
 ('enabled','Inspect requests','Check the path and browser identification on the public player site.','boolean','true'),
 ('observe','Monitor only','Count matches without denying access. Enabling this clears temporary blocks.','boolean','false'),
 ('agents','Scanner user agents','Match dedicated web vulnerability scanner identifiers. A match is a signal only.','boolean','true'),
 ('paths','Administrative probes','Reject common admin, sadmin and credential file probes.','boolean','true'),
 ('extra','Additional agent markers','Comma separated names of scanning clients. Minimum 5 characters each. Use monitor mode to check broad matches.','string',''),
 ('anonymous','Missing browser identity','Count an empty user agent on registration requests as one signal. Off by default.','boolean','false')
) s(key,label,help,kind,initial) WHERE category_name='scanner_guard' ON CONFLICT(parameter_key) DO NOTHING;
INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id,'security.scanner_'||key,label,help,'number',initial::TEXT,initial::TEXT,minimum,maximum,'{"integer":true}'::JSONB,FALSE,TRUE
FROM config_categories CROSS JOIN (VALUES
 ('threshold','Matches to block','Per client address in the observation window. Direct probes are rejected immediately.',3,1,100),
 ('window','Observation window (seconds)','Count repeated detections in this interval.',90,10,3600),
 ('hold','Temporary block (seconds)','No permanent account sanctions. Does not extend on retries.',600,10,86400)
) s(key,label,help,initial,minimum,maximum) WHERE category_name='scanner_guard' ON CONFLICT(parameter_key) DO NOTHING;
