INSERT INTO config_categories(category_name, display_name, description, sort_order)
VALUES ('content','Site content','Schedule sections on the player site and control the server cache.',70)
ON CONFLICT (category_name) DO NOTHING;
INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,
    default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id, 'content.' || key, label, help, kind, initial, initial, minimum, maximum,
    CASE WHEN kind='number' THEN '{"integer":true}'::jsonb END, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
 ('blocks','Content blocks','Enabled blocks and their schedules are public. Disabled drafts remain in Admin.','string','[]',NULL,NULL),
 ('cache_seconds','Cache lifetime in seconds','The player site refreshes branding and content after this interval. Zero disables caching.','number','20',0,900)
) AS settings(key,label,help,kind,initial,minimum,maximum)
WHERE category_name='content' ON CONFLICT (parameter_key) DO NOTHING;
