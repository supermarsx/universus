-- A handover is a joint request for human review, never a reassignment of
-- a login. Historical fleet and colony ownership stays intact.
INSERT INTO config_parameters
 (category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,
  min_value,max_value,validation_rules,is_public,is_editable)
SELECT category_id,'fair_play.handover_' || name,label,help,
       CASE WHEN minimum IS NULL THEN 'boolean' ELSE 'number' END,
       initial,initial,minimum,maximum,
       CASE WHEN minimum IS NOT NULL THEN '{"integer":true}'::jsonb END,FALSE,TRUE
FROM config_categories CROSS JOIN (VALUES
 ('enabled','Empire handover reviews','Let two verified players ask support to review a gameplay-only handover. This does not transfer a login or move any assets.','false',NULL,NULL),
 ('cooldown_days','Handover review cooldown','Minimum days between jointly submitted requests for either account.','90',1,365),
 ('recipient_days','Maximum recipient age','Maximum age in days of the receiving account when the request is submitted.','7',1,30)
) settings(name,label,help,initial,minimum,maximum)
WHERE category_name='fair_play' ON CONFLICT(parameter_key) DO NOTHING;

-- One durable consent receipt for both actions and any withdrawal. Never
-- copy a password, session token, email address or personal correspondence.
CREATE TABLE handover_reviews (
    id BIGSERIAL PRIMARY KEY,
    universe_id BIGINT NOT NULL REFERENCES universes(id),
    owner_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    recipient_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    owner_epoch BIGINT NOT NULL,
    recipient_epoch BIGINT,
    requested_at TIMESTAMPTZ NOT NULL DEFAULT statement_timestamp(),
    expires_at TIMESTAMPTZ NOT NULL DEFAULT statement_timestamp()+INTERVAL '72 hours',
    accepted_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    revoked_by INTEGER,
    case_id BIGINT UNIQUE REFERENCES support_cases(id) ON DELETE CASCADE,
    CHECK (owner_id<>recipient_id),
    CHECK ((accepted_at IS NULL)=(recipient_epoch IS NULL) AND (accepted_at IS NULL)=(case_id IS NULL)),
    CHECK ((revoked_at IS NULL)=(revoked_by IS NULL) AND (revoked_by IS NULL OR revoked_by IN (owner_id,recipient_id)))
);
CREATE INDEX handover_outgoing ON handover_reviews (owner_id,requested_at DESC);
CREATE INDEX handover_incoming ON handover_reviews (recipient_id,requested_at DESC);

CREATE FUNCTION handover_eligible(person INTEGER, world BIGINT, receiving BOOLEAN)
RETURNS boolean LANGUAGE sql STABLE AS $$
 SELECT EXISTS (
   SELECT FROM users p JOIN universes u ON p.universe_id=u.id
   WHERE p.id=person AND u.id=world AND u.season_id IS NULL AND NOT universe_is_held(u.id)
     AND sitting_player(p) AND p.season_owner_id IS NULL AND p.deleted_at IS NULL
     AND NOT p.vacation_mode AND p.dark_matter>=0
     AND NOT EXISTS(SELECT FROM staff_role_grants g WHERE g.user_id=person AND (g.expires_at IS NULL OR g.expires_at>now()))
     AND NOT EXISTS(SELECT FROM alliance_members WHERE user_id=person)
     AND NOT EXISTS(SELECT FROM player_sitting WHERE person IN (owner_id,sitter_id) AND ended_at IS NULL AND expires_at>statement_timestamp())
     AND NOT EXISTS(SELECT FROM fair_play_transfers WHERE person IN (user_id,recipient_id) AND loan_cents>0)
     AND NOT EXISTS(SELECT FROM market_listings WHERE person IN (seller_id,buyer_id) AND status IN ('open','under_way'))
     AND NOT EXISTS(SELECT FROM fleets WHERE person IN (user_id,target_owner_id) AND status IN ('outbound','holding','returning'))
     AND NOT EXISTS(SELECT FROM missile_attacks WHERE person IN (attacker_id,defender_id) AND status='in_flight')
     AND NOT EXISTS(SELECT FROM research_queue WHERE user_id=person AND status IN ('queued','processing','waiting'))
     AND NOT EXISTS(SELECT FROM construction_queue WHERE status IN ('queued','processing','waiting')
        AND (planet_id IN (SELECT id FROM planets WHERE user_id=person) OR moon_id IN (SELECT id FROM moons WHERE user_id=person)))
     AND NOT EXISTS(SELECT FROM shipyard_queue WHERE status IN ('queued','processing','waiting')
        AND (planet_id IN (SELECT id FROM planets WHERE user_id=person) OR moon_id IN (SELECT id FROM moons WHERE user_id=person)))
     AND EXISTS(SELECT FROM planets WHERE user_id=person)
     AND (NOT receiving OR (
        p.created_at>statement_timestamp()-make_interval(days=>fair_play_value(world,'handover_recipient_days')::int)
        AND 1=(SELECT count(*) FROM planets WHERE user_id=person)
        AND NOT EXISTS(SELECT FROM moons WHERE user_id=person)
     ))
 )
$$;
