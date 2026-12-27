-- The owner is local to this shard. Store both identity and epoch so neither a
-- different owner nor a newly authenticated primary account revives an old token.
ALTER TABLE auth_sessions
    ADD COLUMN IF NOT EXISTS season_owner_id INTEGER,
    ADD COLUMN IF NOT EXISTS season_owner_epoch BIGINT;
ALTER TABLE auth_sessions DROP CONSTRAINT IF EXISTS season_session_identity;
ALTER TABLE auth_sessions ADD CONSTRAINT season_session_identity CHECK (
    (season_owner_id IS NULL) = (season_owner_epoch IS NULL)
    AND (season_owner_id IS NULL OR (NOT staff_site AND season_owner_id <> user_id
        AND season_owner_epoch >= 0 AND second_factor_at IS NULL))
);

-- Both access and refresh must make the same check, including after a privacy
-- hold, erasure, password change, sign-out everywhere or ban of the owner.
CREATE OR REPLACE FUNCTION valid_season_session(player users, owner_id INTEGER, owner_epoch BIGINT)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT CASE WHEN (player).season_owner_id IS NULL THEN
        owner_id IS NULL AND owner_epoch IS NULL AND (player).password_hash <> '!season!'
    ELSE (player).season_owner_id = owner_id AND eligible_season_character(player)
        AND EXISTS (SELECT FROM users AS primary_account
                    WHERE primary_account.id = owner_id AND primary_account.auth_epoch = owner_epoch
                      AND eligible_season_owner(primary_account))
    END
$$;
