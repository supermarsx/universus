INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type, current_value,
     default_value, is_public, is_editable, sort_order)
SELECT category_id, field, label, explanation, 'string', initial, initial, FALSE, TRUE, position
FROM config_categories CROSS JOIN (VALUES
    (20, 'legal.complaints_url', 'Livro de Reclamações URL', 'HTTPS link to the complaints book. Clear to hide.', 'https://www.livroreclamacoes.pt/'),
    (21, 'legal.complaints_label', 'Complaints link label', 'Optional replacement for the translated complaints link label.', ''),
    (22, 'legal.footer_links', 'Custom footer links', 'One per line, in display order. Use Label | https://example.org/path . Up to 16 links. Clear to remove.', '')
) AS fields(position, field, label, explanation, initial)
WHERE category_name = 'legal'
ON CONFLICT (parameter_key) DO NOTHING;
