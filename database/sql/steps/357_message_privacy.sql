-- Existing inboxes remain open. No account is identified as staff by default.
ALTER TABLE theme_preferences
    ADD COLUMN IF NOT EXISTS dm_privacy TEXT NOT NULL DEFAULT 'everyone'
        CHECK (dm_privacy IN ('everyone', 'alliance', 'nobody')),
    ADD COLUMN IF NOT EXISTS show_staff_badge BOOLEAN NOT NULL DEFAULT FALSE;

-- Resolve protected roles in the sender's own universe at display time.
-- Never trust a client-supplied title, a custom role or an expired grant.
CREATE OR REPLACE FUNCTION eligible_staff_badge(person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT CASE WHEN r.name IN ('super_mod', 'mod') THEN 'moderator' ELSE 'admin' END
    FROM staff_role_grants AS g
    JOIN users AS u ON u.id = g.user_id
    JOIN roles AS r ON r.id = g.role_id
    WHERE g.user_id = person AND (g.universe_id IS NULL OR g.universe_id = u.universe_id)
      AND (g.expires_at IS NULL OR g.expires_at > now())
      AND r.protected AND r.name IN ('superadmin', 'super_game_master', 'game_master', 'super_mod', 'mod')
      AND NOT u.is_banned AND NOT u.privacy_restriction_active AND NOT u.privacy_erasure_pending
      AND u.privacy_erased_at IS NULL AND u.account_status = 'active'
    ORDER BY r.name IN ('super_mod', 'mod')
    LIMIT 1
$$;

CREATE OR REPLACE FUNCTION visible_staff_badge(person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT eligible_staff_badge(person)
    FROM theme_preferences WHERE user_id = person AND show_staff_badge
$$;
