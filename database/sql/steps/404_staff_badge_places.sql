-- Preserve existing chat visibility without disclosing staff elsewhere.
ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS staff_badge_places TEXT[]
    NOT NULL DEFAULT ARRAY['global','trade','help','alliance']
    CHECK (cardinality(staff_badge_places) <= 7 AND
           staff_badge_places <@ ARRAY['global','trade','help','alliance','profile','leaderboard','messages']);

CREATE OR REPLACE FUNCTION visible_staff_badge(person INTEGER, place TEXT)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT eligible_staff_badge(person)
    FROM theme_preferences
    WHERE user_id = person AND show_staff_badge AND place = ANY(staff_badge_places)
$$;

-- Older chat readers do not say which channel they are displaying. Fail
-- closed there when the user has limited visibility to particular channels.
CREATE OR REPLACE FUNCTION visible_staff_badge(person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT eligible_staff_badge(person)
    FROM theme_preferences
    WHERE user_id = person AND show_staff_badge
      AND staff_badge_places @> ARRAY['global','trade','help','alliance']
$$;
