-- Seek in either direction by the same key and account id, including ties.
CREATE INDEX IF NOT EXISTS idx_staff_players_name
    ON users (lower(username) COLLATE "C", id)
    WHERE universe_id > 0 AND privacy_erased_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_staff_players_universe
    ON users (universe_id, id)
    WHERE universe_id > 0 AND privacy_erased_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_staff_players_registered
    ON users (COALESCE(created_at, 'epoch'), id)
    WHERE universe_id > 0 AND privacy_erased_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_staff_players_state
    ON users ((COALESCE(is_banned, false)::INTEGER), id)
    WHERE universe_id > 0 AND privacy_erased_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_staff_players_vacation
    ON users ((COALESCE(vacation_mode, false)::INTEGER), id)
    WHERE universe_id > 0 AND privacy_erased_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_staff_player_warnings
    ON user_blocks (user_id) WHERE block_type = 'warning';

-- Share the review rules between the small page lookup and the bulk sort.
-- The bulk caller supplies grouped facts, avoiding three queries per account.
CREATE OR REPLACE FUNCTION account_inactivity_at(player users, rules JSONB,
    last_used TIMESTAMPTZ, has_role BOOLEAN, paid BOOLEAN)
RETURNS TEXT LANGUAGE plpgsql STABLE AS $$
DECLARE
    idle_days INTEGER;
    threshold INTEGER;
BEGIN
    IF rules ->> 'enabled' IS DISTINCT FROM 'true' OR player.is_bot OR player.is_banned
       OR player.privacy_erased_at IS NOT NULL OR player.privacy_erasure_pending
       OR player.privacy_restriction_active
       OR (player.vacation_mode AND rules ->> 'vacation' IS DISTINCT FROM 'false')
       OR ((player.is_admin OR has_role) AND rules ->> 'staff' IS DISTINCT FROM 'false')
       OR (paid AND rules ->> 'paid' IS DISTINCT FROM 'false') THEN
        RETURN NULL;
    END IF;
    idle_days := floor(extract(epoch FROM (now() - greatest(
        player.created_at, player.last_login, player.last_login_at, last_used
    ))) / 86400)::INTEGER;
    threshold := (rules ->> 'days')::INTEGER;
    IF idle_days IS NULL OR threshold IS NULL OR idle_days < greatest(1, threshold - (rules ->> 'warning')::INTEGER) THEN
        RETURN NULL;
    END IF;
    RETURN CASE
        WHEN idle_days >= threshold + (rules ->> 'grace')::INTEGER THEN 'long'
        WHEN idle_days >= threshold THEN 'inactive'
        ELSE 'warning'
    END;
END $$;

CREATE OR REPLACE FUNCTION account_inactivity(player users, rules JSONB)
RETURNS TEXT LANGUAGE sql STABLE AS $$
    SELECT CASE WHEN rules ->> 'enabled' = 'true' THEN account_inactivity_at(
        player, rules,
        (SELECT max(last_used_at) FROM auth_sessions WHERE user_id = (player).id),
        EXISTS (SELECT FROM staff_role_grants WHERE user_id = (player).id
                AND (expires_at IS NULL OR expires_at > now())),
        EXISTS (SELECT FROM payment_orders WHERE user_id = (player).id AND mode = 'live'
                AND status IN ('paid', 'chargeback_won'))
    ) END
$$;
