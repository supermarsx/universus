-- An existing opt-in covers the generic group only.
ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS staff_badge_style TEXT
    CHECK (staff_badge_style IN ('role', 'group', 'staff'));
UPDATE theme_preferences
SET staff_badge_style = CASE WHEN show_staff_badge THEN 'group' ELSE 'role' END
WHERE staff_badge_style IS NULL;
ALTER TABLE theme_preferences ALTER COLUMN staff_badge_style SET DEFAULT 'role',
                              ALTER COLUMN staff_badge_style SET NOT NULL;

CREATE OR REPLACE FUNCTION eligible_staff_role(person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT r.name::text
    FROM staff_role_grants AS g
    JOIN users AS u ON u.id = g.user_id
    JOIN roles AS r ON r.id = g.role_id
    WHERE g.user_id = person AND (g.universe_id IS NULL OR g.universe_id = u.universe_id)
      AND (g.expires_at IS NULL OR g.expires_at > now())
      AND r.protected AND r.name IN ('superadmin', 'super_game_master', 'game_master', 'super_mod', 'mod')
      AND NOT u.is_banned AND NOT u.privacy_restriction_active AND NOT u.privacy_erasure_pending
      AND u.privacy_erased_at IS NULL AND u.account_status = 'active'
    ORDER BY array_position(ARRAY['superadmin','super_game_master','game_master','super_mod','mod'], r.name::text)
    LIMIT 1
$$;

CREATE OR REPLACE FUNCTION staff_badge_label(granted_role TEXT, style TEXT)
RETURNS TEXT LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT CASE style
        WHEN 'staff' THEN 'staff'
        WHEN 'group' THEN CASE WHEN granted_role IN ('super_mod','mod') THEN 'moderator' ELSE 'admin' END
        WHEN 'role' THEN granted_role
    END
$$;

CREATE OR REPLACE FUNCTION eligible_staff_badge(person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT staff_badge_label(eligible_staff_role(person), 'group')
$$;

CREATE OR REPLACE FUNCTION visible_staff_badge(person INTEGER, place TEXT)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT staff_badge_label(eligible_staff_role(person), staff_badge_style)
    FROM theme_preferences
    WHERE user_id = person AND show_staff_badge AND place = ANY(staff_badge_places)
$$;

-- Older chat readers do not say which channel they are displaying. Fail
-- closed there when the user has limited visibility to particular channels.
CREATE OR REPLACE FUNCTION visible_staff_badge(person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT staff_badge_label(eligible_staff_role(person), staff_badge_style)
    FROM theme_preferences
    WHERE user_id = person AND show_staff_badge
      AND staff_badge_places @> ARRAY['global','trade','help','alliance']
$$;
