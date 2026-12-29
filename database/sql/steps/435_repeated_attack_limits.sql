-- Count orders, not arrival jobs. The attacker's account lock serializes
-- concurrent launches and a joint attack leader keeps the same fleet id.
INSERT INTO config_parameters
    (category_id,parameter_key,parameter_name,description,data_type,current_value,
     default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id, key, label, help, kind, initial, initial, minimum, maximum,
       CASE WHEN kind='number' THEN '{"integer":true}'::jsonb END, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('fair_play.bash_enabled','Repeated attack protection',
     'Limit attacks, joint attacks, moon destruction and escorted espionage. Pure probe missions do not count.', 'boolean','false',NULL,NULL),
    ('fair_play.bash_observe_only','Observe repeated attacks',
     'When protection is enabled, record excess launches in the fleet dispatch activity log instead of refusing them.', 'boolean','false',NULL,NULL),
    ('fair_play.bash_limit','Attack limit',
     'Maximum launches by one player against the same target within the rolling window.', 'number','6',1,1000),
    ('fair_play.bash_window_hours','Rolling window (hours)',
     'Look back this many real hours from each launch, with no midnight reset.', 'number','24',1,720),
    ('fair_play.bash_per_player','Combine all locations of the defender',
     'When off, each planet and each moon has its own limit.', 'boolean','false',NULL,NULL),
    ('fair_play.bash_exempt_wars','Exempt active alliance wars',
     'Allow excess launches between members of opposing alliances during an active war.', 'boolean','true',NULL,NULL),
    ('fair_play.bash_exempt_inactive','Exempt inactive targets',
     'Allow excess launches against accounts inactive for at least the configured number of days.', 'boolean','false',NULL,NULL),
    ('fair_play.bash_inactive_days','Inactivity threshold (days)',
     'Full days without a login or session interaction for the inactive target exemption.', 'number','7',1,365),
    ('fair_play.bash_exempt_bots','Exempt bot targets',
     'Allow excess launches against bots. Other bot protections remain in force.', 'boolean','false',NULL,NULL),
    ('fair_play.bash_count_recalls','Count recalled fleets',
     'Include fleets recalled before arrival in the rolling total.', 'boolean','false',NULL,NULL),
    ('fair_play.bash_count_defender_wins','Count defender victories',
     'When off, exclude only resolved battles won by the defender. Pending launches and draws still count.', 'boolean','true',NULL,NULL)
) AS settings(key,label,help,kind,initial,minimum,maximum)
WHERE category_name='fair_play' ON CONFLICT (parameter_key) DO NOTHING;

CREATE INDEX fleets_bash_window ON fleets (universe_id,user_id,target_owner_id,departed_at DESC)
    WHERE mission_type IN ('attack','acs_attack','acs_join','destroy','espionage');
