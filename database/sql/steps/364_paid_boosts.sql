-- Unset universes inherit the global shop rules. Preserve existing purchases.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'gameplay.paid_boosts', 'Paid gameplay advantages',
       'Allow all, none, officers, boosters (including time reductions), or no_packs. Cosmetics and earned rewards remain available.',
       'string', 'all', 'all', FALSE, TRUE
FROM config_categories WHERE category_name = 'gameplay'
ON CONFLICT (parameter_key) DO NOTHING;

CREATE OR REPLACE FUNCTION paid_boosts_policy(world BIGINT)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT CASE WHEN policy IN ('all', 'none', 'officers', 'boosters', 'no_packs')
                THEN policy ELSE 'none' END
    FROM (
        SELECT COALESCE(
            (SELECT u.game_settings->>'gameplay.paid_boosts' FROM universes u WHERE u.id = world),
            (SELECT current_value FROM config_parameters
             WHERE parameter_key = 'gameplay.paid_boosts' AND retired_at IS NULL)
        ) AS policy
    ) AS effective
$$;

CREATE OR REPLACE FUNCTION paid_item_allowed(policy TEXT, category TEXT)
RETURNS BOOLEAN LANGUAGE sql IMMUTABLE AS $$
    SELECT CASE category
        WHEN 'booster' THEN policy IN ('all', 'boosters', 'no_packs')
        WHEN 'officer' THEN policy IN ('all', 'officers', 'no_packs')
        WHEN 'resource_pack' THEN policy = 'all'
        ELSE FALSE
    END
$$;
