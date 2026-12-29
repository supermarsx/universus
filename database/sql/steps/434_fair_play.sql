INSERT INTO config_categories(category_name, display_name, description, sort_order)
VALUES ('fair_play','Fair play','Account sitting, attacks, resource transfers and public chat.',67)
ON CONFLICT (category_name) DO NOTHING;
INSERT INTO config_parameters(category_id,parameter_key,parameter_name,description,data_type,current_value,
    default_value,min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id, 'fair_play.' || key, label, help, kind, initial, initial, minimum, maximum,
    CASE WHEN kind='number' THEN '{"integer":true}'::jsonb END, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('sitting_enabled','Account sitting','Allow a verified player to invite a named caretaker without sharing passwords.','boolean','false',NULL,NULL),
    ('sitting_hours','Sitting duration','Maximum hours from the time an invitation is issued.','number','24',1,168),
    ('sitting_cooldown_days','Sitting cooldown','Days after a sitting period before the owner can issue another invitation.','number','7',0,365),
    ('sitting_vacation','Emergency vacation','Allow a sitter to start vacation under the usual attack and fleet restrictions.','boolean','true',NULL,NULL),
    ('sitting_deploy','Defensive fleet save','Allow a sitter to deploy ships only between planets owned by the account.','boolean','true',NULL,NULL),
    ('language','Public chat language','Set one required language for global, help and trade chat. Uncertain messages are left alone.','number','0',0,6),
    ('language_report_only','Language review','Send likely language violations to moderation instead of refusing messages.','boolean','true',NULL,NULL),
    ('language_min_words','Minimum sample','Minimum words before checking a message. Private messages and alliance chat are exempt.','number','5',3,100),
    ('exceptions','Temporary exceptions','Separate entries with commas. Use rule:playerID:UTC-date, for example bash:42:2027-01-31. Rules are bash, transfer or language. A player ID of 0 covers the whole universe through the end of the date.','string','',NULL,NULL),
    ('code','Universe conduct rules','Additional rules for this universe. Displayed to players with the game rules.','string','',NULL,NULL)
) AS settings(key,label,help,kind,initial,minimum,maximum)
WHERE category_name='fair_play' ON CONFLICT (parameter_key) DO NOTHING;

CREATE FUNCTION fair_play_value(p_world bigint, p_key text) RETURNS text
LANGUAGE sql STABLE AS $$
 SELECT COALESCE(w.game_settings ->> c.parameter_key,c.current_value)
 FROM universes w CROSS JOIN config_parameters c
 WHERE w.id=p_world AND c.parameter_key='fair_play.'||p_key AND c.retired_at IS NULL
$$;

CREATE FUNCTION fair_play_exempt(p_user integer,p_world bigint,p_rule text) RETURNS boolean
LANGUAGE sql STABLE AS $$
 SELECT EXISTS (SELECT FROM unnest(string_to_array(fair_play_value(p_world,'exceptions'),',')) AS item
   WHERE split_part(item,':',1)=p_rule AND split_part(item,':',2) IN ('0',p_user::text)
   AND split_part(item,':',3)>=to_char(statement_timestamp() AT TIME ZONE 'UTC','YYYY-MM-DD'))
$$;

CREATE TABLE player_sitting (
    id BIGSERIAL PRIMARY KEY,
    universe_id BIGINT NOT NULL REFERENCES universes(id) ON DELETE CASCADE,
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    sitter_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash BYTEA UNIQUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    expires_at TIMESTAMPTZ NOT NULL,
    accepted_at TIMESTAMPTZ,
    ended_at TIMESTAMPTZ,
    vacations INTEGER NOT NULL DEFAULT 0,
    deployments INTEGER NOT NULL DEFAULT 0,
    CHECK (owner_id <> sitter_id)
);
CREATE INDEX player_sitting_owner ON player_sitting(owner_id,expires_at DESC);
CREATE INDEX player_sitting_sitter ON player_sitting(sitter_id,expires_at DESC);
CREATE FUNCTION sitting_player(p users) RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT p.email_verified AND NOT p.is_admin AND NOT p.is_bot AND NOT p.is_banned
    AND NOT p.is_locked AND p.account_status='active'
    AND NOT p.privacy_restriction_active AND NOT p.privacy_erasure_pending
    AND p.privacy_erased_at IS NULL AND cardinality(staff_role_names(p.id))=0
    AND NOT EXISTS (SELECT FROM account_suspensions s WHERE s.user_id=p.id
        AND s.is_active AND s.lifted_at IS NULL AND (s.expires_at IS NULL OR s.expires_at>now()))
$$;

CREATE FUNCTION sitting_open(g player_sitting) RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT g.ended_at IS NULL AND g.expires_at > statement_timestamp()
    AND g.created_at + make_interval(hours=>fair_play_value(g.universe_id,'sitting_hours')::int)>statement_timestamp()
    AND fair_play_value(g.universe_id,'sitting_enabled')::boolean
    AND EXISTS (SELECT FROM users p WHERE p.id=g.owner_id AND p.universe_id=g.universe_id AND sitting_player(p))
    AND EXISTS (SELECT FROM users p WHERE p.id=g.sitter_id AND p.universe_id=g.universe_id AND sitting_player(p))
$$;
