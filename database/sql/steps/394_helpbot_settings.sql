-- Model connection details and credentials stay on the server.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules,
     is_public, is_editable)
SELECT category_id, key, label, help, kind, initial, initial, minimum, maximum,
       CASE WHEN kind = 'number' THEN '{"integer":true}'::JSONB ELSE '{}'::JSONB END,
       FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('gameplay.helpbot_enabled', 'Enable HelpBot',
     'Configure the language model on the server first. Only questions addressed to @helpbot are sent to the model. Answers use the game guide only.',
     'boolean', 'false', NULL, NULL),
    ('gameplay.helpbot_questions_per_hour', 'HelpBot questions per hour',
     'Maximum number of questions each player can ask HelpBot per hour.',
     'number', '6', 1, 60),
    ('gameplay.helpbot_max_chars', 'HelpBot question length',
     'Maximum number of characters in each question sent to HelpBot.',
     'number', '350', 50, 800)
) AS settings(key, label, help, kind, initial, minimum, maximum)
WHERE category_name = 'gameplay'
ON CONFLICT (parameter_key) DO NOTHING;
