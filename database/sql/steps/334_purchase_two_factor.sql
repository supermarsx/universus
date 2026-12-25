-- Global, protected by the same security permission as other auth settings.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'auth.require_2fa_for_purchases', 'Require two-factor authentication (2FA) for purchases',
       'Require a two-factor sign-in to buy Dark Matter, spend it, accept gifts or activate premium products.',
       'boolean', 'false', 'false', FALSE, TRUE
FROM config_categories WHERE category_name = 'economy'
ON CONFLICT (parameter_key) DO NOTHING;
