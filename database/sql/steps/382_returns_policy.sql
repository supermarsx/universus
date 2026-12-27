-- Global publication, including the public and in-game legal readers.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type, current_value,
     default_value, is_public, is_editable, sort_order)
SELECT category_id, field, label, help, 'string', '', '', FALSE, TRUE, position
FROM config_categories CROSS JOIN (VALUES
    (22, 'legal.returns_text', 'Returns and refunds policy',
     'Plain text, up to 50,000 characters. Overrides the URL and the built-in policy in every language.'),
    (23, 'legal.returns_url', 'Returns and refunds policy URL',
     'HTTPS publication used when policy text is empty. Clear both settings to use the built-in translated policy.')
) AS fields(position, field, label, help)
WHERE category_name = 'legal'
ON CONFLICT (parameter_key) DO NOTHING;
