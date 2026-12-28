-- Global only. The public funding endpoint projects validated values rather than
-- publishing arbitrary raw settings or accepting an operator-defined checkout URL.
INSERT INTO config_categories(category_name, display_name, description, sort_order)
VALUES ('funding','Server funding','Voluntary contributions, banner scheduling and memberships.',78)
ON CONFLICT (category_name) DO NOTHING;

INSERT INTO config_parameters(category_id, parameter_key, parameter_name, description,
                              data_type, current_value, default_value, is_public, is_editable,
                              min_value, max_value, validation_rules)
SELECT category_id, 'funding.' || key, label, help, kind, initial, initial, FALSE, TRUE,
       CASE WHEN kind = 'number' THEN 100 END,
       CASE WHEN kind = 'number' THEN 100000 END,
       CASE WHEN kind = 'number' THEN '{"integer":true}'::jsonb ELSE '{}'::jsonb END
FROM config_categories CROSS JOIN (VALUES
    ('profile','Server profile','How the server is operated.','string','standard'),
    ('donation_enabled','Accept donations','Allow voluntary contributions.','boolean','false'),
    ('suggested_cents','Suggested amounts','Enter up to eight distinct euro cent amounts separated by commas.','string','300,500,1000'),
    ('price_rates','Fixed price multipliers','Use USD=1.10,GBP=0.85. Configure rates before enabling currencies.','string',''),
    ('currencies','Checkout currencies','Comma-separated uppercase codes. EUR is always the base currency.','string','EUR'),
    ('allow_custom','Custom amount','Allow contributions from 100 to 100000 euro cents.','boolean','false'),
    ('monthly_enabled','Monthly donations','Offer recurring monthly contributions.','boolean','false'),
    ('links','External support links','One per line. Label | HTTPS provider page. Voluntary support only.','string',''),
    ('title','Banner title','Optional plain text up to 100 characters.','string',''),
    ('message','Banner message','Optional plain text up to 500 characters.','string',''),
    ('starts_at','Banner start (UTC)','Optional inclusive start time.','string',''),
    ('ends_at','Banner end (UTC)','Optional exclusive end time.','string',''),
    ('top','Top banner','Show a banner at the top during the schedule.','boolean','false'),
    ('bottom','Bottom banner','Show a banner at the bottom during the schedule.','boolean','false'),
    ('overview','Overview button','Permanent support button independent of banner dates.','boolean','false'),
    ('membership_mode','Membership','Off, optional or required. External donations do not grant membership.','string','off'),
    ('membership_cents','Monthly membership price','Monthly price in euro cents.','number','500')
) s(key,label,help,kind,initial)
WHERE category_name='funding' ON CONFLICT(parameter_key) DO NOTHING;

ALTER TABLE users ADD COLUMN preferred_currency TEXT CHECK (preferred_currency ~ '^[A-Z]{3}$');
