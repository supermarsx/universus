-- Preserve existing explicit choices. NULL inherits independently per channel,
-- including on a row created only to store email or browser preferences.
ALTER TABLE notification_preferences
    ALTER COLUMN enabled DROP DEFAULT,
    ALTER COLUMN sound_enabled DROP DEFAULT;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'notifications.default_preset', 'Default notification preset',
       'In-game notifications and sounds for players who follow the server default.',
       'string', 'standard', 'standard', FALSE, TRUE
FROM config_categories WHERE category_name = 'notifications'
ON CONFLICT (parameter_key) DO NOTHING;

CREATE OR REPLACE FUNCTION notification_default_preset(person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT COALESCE(
        (SELECT u.game_settings->>'notifications.default_preset'
           FROM users p JOIN universes u ON p.universe_id = u.id WHERE p.id = person),
        (SELECT current_value FROM config_parameters
          WHERE parameter_key = 'notifications.default_preset' AND retired_at IS NULL),
        'standard')
$$;

CREATE OR REPLACE FUNCTION notification_in_app(preset TEXT, kind TEXT, group_name TEXT, mandatory BOOLEAN)
RETURNS BOOLEAN LANGUAGE sql IMMUTABLE AS $$
    SELECT mandatory OR CASE preset
        WHEN 'quiet' THEN FALSE
        WHEN 'essentials' THEN COALESCE(group_name = 'system', FALSE)
            OR kind IN ('under_attack', 'combat_report', 'order_failed',
                        'joint_attack_invitation', 'private_message')
        ELSE TRUE END
$$;

CREATE OR REPLACE FUNCTION notification_sound(preset TEXT, kind TEXT)
RETURNS BOOLEAN LANGUAGE sql IMMUTABLE AS $$
    SELECT preset = 'everything' OR (preset = 'balanced' AND kind IN ('under_attack', 'order_failed'))
$$;
