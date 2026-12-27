INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'gameplay.season_prize_transfers_enabled', 'Season prize transfers',
       'Allow winners to move a paid season prize from this universe to another verified account on this shard. The source universe decides.',
       'boolean', 'false', 'false', FALSE, TRUE
FROM config_categories WHERE category_name = 'gameplay'
ON CONFLICT (parameter_key) DO NOTHING;

-- A simple, lockable view: a proof depends on the source settings revision
-- and, only while inheriting, the last global switch change.
CREATE OR REPLACE VIEW enabled_season_prize_sources AS
SELECT u.id AS universe_id,
       u.game_settings_revision::TEXT || ':' ||
       CASE WHEN u.game_settings ? setting.parameter_key THEN 'local'
            ELSE EXTRACT(EPOCH FROM setting.updated_at)::TEXT END AS policy_revision
FROM universes u JOIN config_parameters setting
    ON setting.parameter_key = 'gameplay.season_prize_transfers_enabled'
WHERE u.id > 0 AND u.merged_into IS NULL AND setting.retired_at IS NULL
  AND COALESCE(u.game_settings ->> setting.parameter_key, setting.current_value) = 'true';
