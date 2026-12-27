-- A seasonal character is an independent player within its universe. It has
-- no login identity of its own. Preserve the link even after anonymisation.
ALTER TABLE users ADD COLUMN IF NOT EXISTS season_owner_id INTEGER REFERENCES users(id);
CREATE UNIQUE INDEX IF NOT EXISTS users_one_character_per_season_world
    ON users(season_owner_id, universe_id) WHERE season_owner_id IS NOT NULL;
ALTER TABLE users DROP CONSTRAINT IF EXISTS season_character_identity;
ALTER TABLE users ADD CONSTRAINT season_character_identity CHECK (
    season_owner_id IS NULL OR (season_owner_id <> id AND universe_id IS NOT NULL
       AND (privacy_erased_at IS NOT NULL OR (password_hash = '!season!' AND NOT is_admin AND NOT is_bot)))
);

CREATE OR REPLACE FUNCTION eligible_season_owner(account users)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT (account).season_owner_id IS NULL AND (account).password_hash <> '!season!'
       AND (account).email_verified AND NOT (account).is_bot AND NOT (account).is_banned
       AND (account).account_status = 'active' AND NOT (account).privacy_restriction_active
       AND NOT (account).privacy_erasure_pending AND (account).privacy_erased_at IS NULL
       AND COALESCE((account).registration_review, 'approved') = 'approved'
$$;

CREATE OR REPLACE FUNCTION eligible_season_character(account users)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT (account).season_owner_id IS NOT NULL AND (account).password_hash = '!season!'
       AND (account).email_verified AND NOT (account).is_admin AND NOT (account).is_bot AND NOT (account).is_banned
       AND (account).account_status = 'active' AND NOT (account).privacy_restriction_active
       AND NOT (account).privacy_erasure_pending AND (account).privacy_erased_at IS NULL
       AND COALESCE((account).registration_review, 'approved') = 'approved'
       AND NOT EXISTS (SELECT FROM staff_role_grants g WHERE g.user_id=(account).id
                         AND (g.expires_at IS NULL OR g.expires_at > now()))
$$;
