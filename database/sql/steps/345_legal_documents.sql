-- Global public documents, exposed only by the explicit legal allowlist.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type, current_value,
     default_value, is_public, is_editable, sort_order)
SELECT category_id, field, label,
       'Public plain text, up to 50,000 characters. Line breaks are preserved. This takes precedence over the URL. Clear it to restore the URL or placeholder.',
       'string', '', '', FALSE, TRUE, position
FROM config_categories CROSS JOIN (VALUES
    (18, 'legal.terms_text', 'Terms of use text'),
    (19, 'legal.privacy_text', 'Privacy policy text')
) AS fields(position, field, label)
WHERE category_name = 'legal'
ON CONFLICT (parameter_key) DO NOTHING;
