-- Public individual standings only. Scores, alliance contributions and
-- season eligibility remain independent of this presentation setting.
ALTER TABLE users ADD COLUMN IF NOT EXISTS leaderboard_hidden BOOLEAN NOT NULL DEFAULT FALSE;

CREATE OR REPLACE VIEW leaderboard_accounts AS
SELECT account.id AS user_id, account.universe_id
FROM users AS account
WHERE NOT account.leaderboard_hidden
  AND account.privacy_erased_at IS NULL
  AND NOT account.privacy_erasure_pending
  AND NOT account.privacy_restriction_active
  AND account.deleted_at IS NULL
  AND account.account_status IS DISTINCT FROM 'deleted'
  AND ((NOT account.is_bot AND NOT EXISTS (
          SELECT 1 FROM generated_bots AS bot WHERE bot.user_id = account.id))
       OR account.universe_id IN (SELECT universe_id FROM bot_leaderboard_worlds))
  AND NOT EXISTS (
      SELECT 1 FROM account_suspensions AS ban
      WHERE ban.user_id = account.id AND ban.is_active AND ban.lifted_at IS NULL
        AND ban.expires_at IS NULL)
  AND (EXISTS (SELECT 1 FROM planets AS planet
               WHERE planet.user_id = account.id AND planet.universe_id = account.universe_id)
       OR (NOT account.is_admin AND NOT EXISTS (
           SELECT 1 FROM staff_role_grants AS held
           WHERE held.user_id = account.id AND (held.expires_at IS NULL OR held.expires_at > now()))));

DROP TRIGGER IF EXISTS leaderboard_visibility ON users;
CREATE TRIGGER leaderboard_visibility AFTER UPDATE OF leaderboard_hidden ON users
    FOR EACH ROW WHEN (NEW.leaderboard_hidden IS DISTINCT FROM OLD.leaderboard_hidden)
    EXECUTE FUNCTION note_ranking_change();
INSERT INTO ranking_changes DEFAULT VALUES;
