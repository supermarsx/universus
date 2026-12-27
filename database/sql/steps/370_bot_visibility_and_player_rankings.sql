-- The visible mark is optional. Only is_bot determines account privileges.
ALTER TABLE users ADD COLUMN IF NOT EXISTS show_bot_badge BOOLEAN NOT NULL DEFAULT TRUE;
ALTER TABLE users DROP CONSTRAINT IF EXISTS users_bot_mark;
ALTER TABLE users ADD CONSTRAINT users_bot_mark CHECK (
    privacy_erased_at IS NOT NULL OR (is_bot AND show_bot_badge) = (RIGHT(username, 6) = ' [BOT]')
) NOT VALID;

-- Staff who play appear in the ordinary standings. The stricter ranked_accounts
-- remains the source of eligibility for competitive seasons and their prizes.
CREATE OR REPLACE VIEW leaderboard_accounts AS
SELECT account.id AS user_id, account.universe_id
FROM users AS account
WHERE account.privacy_erased_at IS NULL
  AND NOT account.privacy_erasure_pending
  AND NOT account.privacy_restriction_active
  AND account.deleted_at IS NULL
  AND account.account_status IS DISTINCT FROM 'deleted'
  AND NOT account.is_bot
  AND NOT EXISTS (SELECT 1 FROM generated_bots AS bot WHERE bot.user_id = account.id)
  AND NOT EXISTS (
      SELECT 1 FROM account_suspensions AS ban
      WHERE ban.user_id = account.id AND ban.is_active AND ban.lifted_at IS NULL
        AND ban.expires_at IS NULL)
  AND (EXISTS (SELECT 1 FROM planets AS planet
               WHERE planet.user_id = account.id AND planet.universe_id = account.universe_id)
       OR (NOT account.is_admin AND NOT EXISTS (
           SELECT 1 FROM staff_role_grants AS held
           WHERE held.user_id = account.id AND (held.expires_at IS NULL OR held.expires_at > now()))));
