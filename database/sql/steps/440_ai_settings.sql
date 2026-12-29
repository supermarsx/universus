INSERT INTO config_categories(category_name, display_name, description, sort_order)
VALUES ('ai','AI assistants','HelpBot selects published guide passages. Anti-cheat opinions require staff review. Provider connections and credentials stay on the server.',69)
ON CONFLICT (category_name) DO NOTHING;
INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,
    default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id, 'ai.' || key, label, help, kind, initial, initial, minimum, maximum,
    CASE WHEN kind='number' THEN '{"integer":true}'::jsonb END, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
 ('help_model','HelpBot model','Model identifier at the configured HelpBot provider. Leave blank for the deployment default.','string','',NULL,NULL),
 ('help_timeout','HelpBot timeout','Maximum seconds to wait for a guide match, also capped by the operator.','number','60',1,60),
 ('review_enabled','Allow anti-cheat opinions','Staff can request opinions only when a provider is configured. An opinion never applies a penalty.','boolean','true',NULL,NULL),
 ('review_model','Anti-cheat model','Model identifier at the configured review provider. Leave blank for the deployment default.','string','',NULL,NULL),
 ('review_limit','Review requests per day','Maximum requests across staff on this shard in 24 hours. The lower of this and the deployment limit applies.','number','100000',1,100000),
 ('review_tokens','Review output tokens','Maximum output tokens per opinion, capped by the provider configuration.','number','65536',256,65536),
 ('review_timeout','Review timeout','Maximum seconds to wait for a staff opinion, capped by the operator.','number','300',1,300)
) AS settings(key,label,help,kind,initial,minimum,maximum)
WHERE category_name='ai' ON CONFLICT (parameter_key) DO NOTHING;
UPDATE config_parameters SET category_id=(SELECT category_id FROM config_categories WHERE category_name='ai')
WHERE parameter_key IN ('gameplay.helpbot_enabled','gameplay.helpbot_questions_per_hour','gameplay.helpbot_max_chars');
