-- Keep step 187's denial for every unplanned or disabled bot action. Only
-- normal gameplay transactions create memberships, invitations and applications.
CREATE OR REPLACE FUNCTION bot_society_enabled(person INTEGER, ability TEXT)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT EXISTS (
        SELECT 1 FROM bots b JOIN users u ON u.id = b.user_id
        JOIN universes w ON w.id = u.universe_id
        WHERE b.user_id = person AND b.state = 'active' AND u.is_bot
          AND b.capabilities @> jsonb_build_object(ability, TRUE)
          AND u.account_status = 'active' AND NOT u.is_banned AND NOT u.vacation_mode
          AND NOT u.privacy_restriction_active AND NOT u.privacy_erasure_pending
          AND u.privacy_erased_at IS NULL AND u.deleted_at IS NULL
          AND w.state = 'online' AND NOT w.bots_paused
          AND (w.launch_at IS NULL OR w.launch_at <= statement_timestamp())
          AND COALESCE(w.game_settings ->> 'bots.enabled', 'true') = 'true'
          AND EXISTS (SELECT 1 FROM config_parameters WHERE parameter_key = 'bots.enabled'
                      AND retired_at IS NULL AND current_value = 'true')
    )
$$;

CREATE OR REPLACE FUNCTION bot_society_planned(person INTEGER, move_kind TEXT, facts JSONB)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT EXISTS (
        SELECT 1 FROM bot_turns p JOIN users u ON u.id = p.user_id
        WHERE p.user_id = person AND p.kind = move_kind AND p.state = 'planned'
          AND p.created_at > statement_timestamp() - INTERVAL '1 minute'
          AND p.action @> facts AND p.action @> jsonb_build_object('universeId', u.universe_id)
    )
$$;

CREATE OR REPLACE FUNCTION check_bot_society() RETURNS trigger
LANGUAGE plpgsql SET search_path = public, pg_temp AS $$
BEGIN
    IF TG_OP = 'UPDATE' THEN
        IF NEW.status = 'accepted' AND OLD.status = 'pending'
           AND EXISTS (SELECT 1 FROM users WHERE id = NEW.reviewed_by AND is_bot)
           AND NOT (bot_society_enabled(NEW.reviewed_by, 'alliance_create')
                AND EXISTS (SELECT 1 FROM alliances WHERE id = NEW.alliance_id
                            AND founder_id = NEW.reviewed_by AND is_recruiting)
                AND bot_society_planned(NEW.reviewed_by, 'alliance_accept',
                    jsonb_build_object('applicationId', NEW.id, 'allianceId', NEW.alliance_id))) THEN
            RAISE EXCEPTION 'a bot cannot approve this application'
                USING ERRCODE = 'check_violation', CONSTRAINT = 'no_bots';
        END IF;
        RETURN NEW;
    END IF;
    IF NOT EXISTS (SELECT 1 FROM users WHERE id = NEW.user_id AND is_bot) THEN
        RETURN NEW;
    END IF;
    IF TG_TABLE_NAME = 'alliance_applications' THEN
        IF NEW.status = 'pending' AND bot_society_enabled(NEW.user_id, 'alliance_join')
           AND bot_society_planned(NEW.user_id, 'alliance_apply', jsonb_build_object('allianceId', NEW.alliance_id))
           AND EXISTS (SELECT 1 FROM alliances a JOIN users f ON f.id = a.founder_id
                       WHERE a.id = NEW.alliance_id AND a.is_recruiting AND f.is_bot AND f.show_bot_badge)
           AND NOT EXISTS (SELECT 1 FROM alliance_applications WHERE user_id = NEW.user_id
                          AND (status = 'pending' OR created_at > now() - INTERVAL '24 hours')) THEN
            RETURN NEW;
        END IF;
    ELSIF NEW.rank = 'founder' THEN
        IF bot_society_enabled(NEW.user_id, 'alliance_create')
           AND EXISTS (SELECT 1 FROM alliances a WHERE a.id = NEW.alliance_id AND a.founder_id = NEW.user_id
                       AND bot_society_planned(NEW.user_id, 'alliance_create',
                           jsonb_build_object('tag', a.tag, 'name', a.name))) THEN
            RETURN NEW;
        END IF;
    ELSIF NEW.rank = 'recruit' AND bot_society_enabled(NEW.user_id, 'alliance_join') THEN
        -- An officer can approve an application many turns after it was sent.
        -- Require the approval itself to belong to this admission transaction.
        IF EXISTS (SELECT 1 FROM alliance_applications a
                   WHERE a.alliance_id = NEW.alliance_id AND a.user_id = NEW.user_id
                     AND a.status = 'accepted' AND a.reviewed_at = CURRENT_TIMESTAMP)
           OR EXISTS (SELECT 1 FROM alliance_invitations i
                      WHERE i.alliance_id = NEW.alliance_id AND i.user_id = NEW.user_id
                        AND i.status = 'accepted' AND i.answered_at = CURRENT_TIMESTAMP
                        AND bot_society_planned(NEW.user_id, 'alliance_join',
                            jsonb_build_object('invitationId', i.id, 'allianceId', NEW.alliance_id))) THEN
            RETURN NEW;
        END IF;
    END IF;
    RAISE EXCEPTION 'a bot cannot have a row in %', TG_TABLE_NAME
        USING ERRCODE = 'check_violation', CONSTRAINT = 'no_bots';
END $$;

DROP TRIGGER IF EXISTS no_bots ON alliance_members;
CREATE TRIGGER no_bots BEFORE INSERT ON alliance_members
    FOR EACH ROW EXECUTE FUNCTION check_bot_society();
DROP TRIGGER IF EXISTS no_bots ON alliance_applications;
CREATE TRIGGER no_bots BEFORE INSERT OR UPDATE OF status ON alliance_applications
    FOR EACH ROW EXECUTE FUNCTION check_bot_society();
