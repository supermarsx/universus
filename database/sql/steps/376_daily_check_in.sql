-- The existing unique ledger reference (player, kind, UTC date) is the claim.
INSERT INTO config_parameters
    (category_id,parameter_key,parameter_name,description,data_type,current_value,
     default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id, key, label, help, kind, initial, initial,
       CASE WHEN kind='number' THEN 0 END, CASE WHEN kind='number' THEN 1000 END,
       CASE WHEN kind='number' THEN '{"integer":true}'::JSONB ELSE '{}'::JSONB END,
       FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('gameplay.daily_reward_enabled','Daily check-in',
     'Allow players to claim Dark Matter on Achievements once per UTC day. Turning this off disables bonuses too.', 'boolean','true'),
    ('gameplay.daily_reward_dm','Daily Dark Matter',
     'Base amount for each daily check-in. Set to zero for bonus days only.', 'number','5'),
    ('gameplay.daily_bonus_dm','Season and event bonus',
     'Extra Dark Matter during an active universe season or on a bonus date. Overlapping bonuses count once.', 'number','5'),
    ('gameplay.daily_bonus_dates','Extra bonus dates (UTC)',
     'Comma-separated calendar dates in YYYY-MM-DD format. Leave empty for active seasons only.', 'string','')
) AS settings(key,label,help,kind,initial)
WHERE category_name='gameplay'
ON CONFLICT (parameter_key) DO NOTHING;
