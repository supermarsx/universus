-- The daily permission covers both halves of the player check-in. Bind the
-- exact UTC day or earned item to a single turn so an old plan cannot drift.
CREATE FUNCTION bot_matrix_next(person INTEGER) RETURNS JSONB
LANGUAGE SQL STABLE SET search_path = public, pg_temp AS $$
WITH account AS (
    SELECT u.universe_id, (statement_timestamp() AT TIME ZONE 'UTC')::DATE AS today
    FROM users u WHERE u.id = person AND bot_society_enabled(person,'daily')
      AND NOT COALESCE(u.is_locked,FALSE) AND u.email_verified
), eligible AS (
    SELECT a.universe_id, step.level, step.cosmetic_code
    FROM account a CROSS JOIN matrix_levels step
    JOIN cosmetics c ON c.code = step.cosmetic_code
    WHERE step.points <= (SELECT COALESCE(SUM(points),0) FROM matrix_progress WHERE user_id = person)
      AND c.active AND c.stock_limit IS NULL AND portrait_available(c.code)
      AND (c.kind NOT IN ('badge','avatar') OR bot_society_enabled(person, CASE WHEN c.kind='badge' THEN 'badges' ELSE 'avatar' END))
      AND NOT EXISTS (SELECT 1 FROM matrix_claims m WHERE m.user_id=person AND m.level=step.level)
    ORDER BY step.level LIMIT 1
)
SELECT CASE WHEN EXISTS (SELECT 1 FROM matrix_sources WHERE source='visit')
    AND NOT EXISTS (SELECT 1 FROM matrix_progress m WHERE m.user_id=person
        AND m.source='visit' AND m.last_day >= a.today)
    THEN jsonb_build_object('universeId', a.universe_id,'day',a.today)
    ELSE (SELECT jsonb_build_object('universeId', e.universe_id,'level',e.level,'code',e.cosmetic_code) FROM eligible e)
    END FROM account a
$$;
