-- Ordinary standings only. Competitive ranked_accounts and prize selection
-- retain the human-only population.
INSERT INTO config_parameters
    (category_id,parameter_key,parameter_name,description,data_type,current_value,default_value,is_public)
SELECT category_id,'bots.in_leaderboard','Show bots on the leaderboard',
    'Include bots in player rankings and universe positions. Bots remain ineligible for season prizes.',
    'boolean','false','false',FALSE
FROM config_parameters WHERE parameter_key = 'bots.enabled'
ON CONFLICT (parameter_key) DO NOTHING;

CREATE OR REPLACE VIEW bot_leaderboard_worlds AS
SELECT id AS universe_id FROM universes
WHERE COALESCE(game_settings ->> 'bots.in_leaderboard',
               (SELECT current_value FROM config_parameters WHERE parameter_key = 'bots.in_leaderboard'),
               'false') = 'true';

CREATE OR REPLACE VIEW leaderboard_accounts AS
SELECT account.id AS user_id, account.universe_id
FROM users AS account
WHERE account.privacy_erased_at IS NULL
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

DROP TRIGGER IF EXISTS bot_leaderboard_default ON config_parameters;
CREATE TRIGGER bot_leaderboard_default AFTER UPDATE OF current_value ON config_parameters
    FOR EACH ROW WHEN (NEW.parameter_key = 'bots.in_leaderboard' AND NEW.current_value IS DISTINCT FROM OLD.current_value)
    EXECUTE FUNCTION note_ranking_change();
DROP TRIGGER IF EXISTS bot_leaderboard_override ON universes;
CREATE TRIGGER bot_leaderboard_override AFTER UPDATE OF game_settings ON universes
    FOR EACH ROW WHEN ((NEW.game_settings ->> 'bots.in_leaderboard') IS DISTINCT FROM (OLD.game_settings ->> 'bots.in_leaderboard'))
    EXECUTE FUNCTION note_ranking_change();
INSERT INTO ranking_changes DEFAULT VALUES;
