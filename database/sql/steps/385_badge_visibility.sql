-- Legacy users who already chose badges keep their own ordering.
ALTER TABLE users ADD COLUMN IF NOT EXISTS badge_visibility TEXT NOT NULL DEFAULT 'auto'
    CHECK (badge_visibility IN ('auto', 'selected', 'none'));
UPDATE users u SET badge_visibility='selected'
WHERE u.badge_visibility='auto' AND EXISTS (
    SELECT 1 FROM user_badges m WHERE m.user_id=u.id AND m.display_slot IS NOT NULL
);

-- A publicly displayed badge cannot give away a secret or retired achievement.
CREATE OR REPLACE FUNCTION badge_is_public(badge INTEGER) RETURNS BOOLEAN
LANGUAGE SQL STABLE SET search_path = public, pg_temp AS $$
    SELECT NOT EXISTS (SELECT 1 FROM achievements
                       WHERE badge_id=badge AND (is_secret OR NOT is_active))
$$;

CREATE OR REPLACE FUNCTION shown_player_badges(person INTEGER) RETURNS SETOF user_badges
LANGUAGE SQL STABLE SET search_path = public, pg_temp AS $$
    SELECT m.* FROM user_badges m JOIN users u ON u.id=m.user_id
    WHERE m.user_id=person AND badge_is_public(m.badge_id)
      AND (u.badge_visibility='auto' OR (u.badge_visibility='selected' AND m.display_slot IS NOT NULL))
$$;
