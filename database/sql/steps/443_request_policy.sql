INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,is_public,is_editable)
SELECT category_id,'security.scanner_'||key,label,help,kind,initial,initial,FALSE,TRUE
FROM config_categories CROSS JOIN (VALUES
 ('unusual','Malformed requests','Reject suspicious path encoding, traversal segments, excessive query fields and unusual request methods.','boolean','true'),
 ('geo_allow','Allowed countries','Comma-separated two-letter codes. Requires a trusted country proxy. Blank allows every country. XX means unknown.','string',''),
 ('geo_deny','Blocked countries','Comma-separated two-letter codes. Deny takes priority. Test in monitor mode before enforcement.','string','')
) s(key,label,help,kind,initial) WHERE category_name='scanner_guard' ON CONFLICT(parameter_key) DO NOTHING;
