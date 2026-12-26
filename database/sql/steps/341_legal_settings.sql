-- One set of operator disclosures for the whole site. Publication is explicit
-- in /api/auth/legal. These are not game balance values or universe options.
INSERT INTO config_categories (category_name, display_name, description, sort_order)
VALUES ('legal', 'Legal notice', 'Public operator details and legal notices. Leave a field empty to omit it.', 92)
ON CONFLICT (category_name) DO NOTHING;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type, current_value,
     default_value, is_public, is_editable, sort_order)
SELECT category_id, 'legal.' || field, label, help, 'string', '', '', FALSE, TRUE, position
FROM config_categories CROSS JOIN (VALUES
    (1, 'operator', 'Operator', 'Full legal name of the site operator.'),
    (2, 'address', 'Postal address', 'Full postal address of the operator.'),
    (3, 'email', 'Email', 'Public contact email address.'),
    (4, 'phone', 'Phone', 'Public contact phone number.'),
    (5, 'representative', 'Representative', 'Who is authorised to represent the operator.'),
    (6, 'register', 'Commercial register', 'Registry and registration number.'),
    (7, 'vat', 'VAT ID', 'Value added tax identification number.'),
    (8, 'authority', 'Supervisory authority', 'Name and contact details of the responsible authority.'),
    (9, 'dpo', 'Data protection contact', 'How to contact the person responsible for data protection.'),
    (10, 'adr', 'Consumer dispute resolution', 'Participation and contact details for dispute resolution.'),
    (11, 'accessibility', 'Accessibility', 'Accessibility information and how to report barriers.'),
    (12, 'notice', 'Additional disclosures', 'Other public information about this service.'),
    (13, 'withdrawal', 'Cancellation and withdrawal', 'How to cancel or withdraw from an agreement.'),
    (14, 'report', 'Report illegal content', 'How to report illegal content.'),
    (15, 'regulated', 'Professional rules', 'Applicable professional rules and where to find them.'),
    (16, 'terms_url', 'Terms of use URL', 'HTTPS link. Leave empty to use the configured terms URL.'),
    (17, 'privacy_url', 'Privacy policy URL', 'HTTPS link. Leave empty to use the configured privacy URL.')
) AS fields(position, field, label, help)
WHERE category_name = 'legal'
ON CONFLICT (parameter_key) DO NOTHING;
