-- Awarded points are snapshots. Do not recalculate existing unlocks or alter
-- Dark Matter, boosts, badge grants or Matrix progression.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, is_public, is_editable)
SELECT category_id, 'gameplay.achievement_points_multiplier', 'Achievement points multiplier',
       'Multiply new achievement points by 0 to 10 and round to the nearest whole point. Existing points and rewards stay unchanged.',
       'number', '1', '1', 0, 10, FALSE, TRUE
FROM config_categories WHERE category_name = 'gameplay'
ON CONFLICT (parameter_key) DO NOTHING;

CREATE OR REPLACE FUNCTION achievement_points_multiplier(person INTEGER)
RETURNS NUMERIC LANGUAGE sql STABLE AS $$
    SELECT COALESCE((
        SELECT COALESCE(world.game_settings ->> setting.parameter_key, setting.current_value)::NUMERIC
        FROM users player
        JOIN universes world ON world.id = player.universe_id
        JOIN config_parameters setting ON setting.parameter_key = 'gameplay.achievement_points_multiplier'
        WHERE player.id = person AND setting.retired_at IS NULL
    ), 1)
$$;

CREATE OR REPLACE FUNCTION achievement_points_for(base_points INTEGER, multiplier NUMERIC)
RETURNS INTEGER LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT LEAST(2147483647, round(base_points * multiplier))::INTEGER
$$;
