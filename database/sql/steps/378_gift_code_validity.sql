-- Outstanding codes retain their original terms. Every new issue or rotation
-- stamps a fixed deadline without changing the value of the paid order.
ALTER TABLE payment_gifts ADD COLUMN IF NOT EXISTS code_expires_at TIMESTAMPTZ;

INSERT INTO config_parameters
    (category_id,parameter_key,parameter_name,description,data_type,current_value,
     default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id,'gameplay.gift_code_days','Gift code validity (days)',
       'New Dark Matter gift codes expire this many days after issue. Buyers can replace unclaimed codes. Existing deadlines stay unchanged.',
       'number','30','30',1,3650,'{"integer":true}'::JSONB,FALSE,TRUE
FROM config_categories WHERE category_name='gameplay'
ON CONFLICT (parameter_key) DO NOTHING;
