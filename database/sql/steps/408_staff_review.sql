-- The shortcuts only request review. The staff site always rechecks access.
ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS review_mode TEXT
    NOT NULL DEFAULT 'normal' CHECK (review_mode IN ('off', 'normal', 'highlight'));

CREATE OR REPLACE FUNCTION staff_review_permissions(person INTEGER, world BIGINT)
RETURNS TEXT[] LANGUAGE SQL STABLE AS $$
    SELECT CASE WHEN EXISTS (SELECT FROM staff_role_grants WHERE user_id = person)
        THEN ARRAY(SELECT permission FROM unnest(staff_permissions(person, world)) AS permission
                   WHERE permission IN ('*', 'user:read', 'content:moderate'))
        ELSE ARRAY[]::TEXT[] END;
$$;
