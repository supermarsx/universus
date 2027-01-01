INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,is_public,is_editable)
SELECT category_id,'security.scanner_'||key,label,help,'boolean',initial,initial,FALSE,TRUE
FROM config_categories CROSS JOIN (VALUES
 ('files','Sensitive file probes','Check nested paths for exposed repositories, environment files, private keys and server diagnostics. Counts under path probes.','true'),
 ('auth_bots','Automated login and signup','Block sign-in and registration submissions from common scripting clients and headless browsers. Counts under scanner agents. Test in Monitor only first.','false')
) s(key,label,help,initial) WHERE category_name='scanner_guard' ON CONFLICT(parameter_key) DO NOTHING;
UPDATE config_parameters SET description='Reject malformed paths and unusual requests. Repeated matches count toward the temporary block threshold.'
WHERE parameter_key='security.scanner_unusual';
