ALTER TABLE users ADD COLUMN IF NOT EXISTS honor_points bigint NOT NULL DEFAULT 0;

INSERT INTO config_parameters (
    category_id, parameter_key, parameter_name, description, data_type, current_value,
    default_value, min_value, max_value, validation_rules, is_public, is_editable
)
SELECT category_id, 'combat.' || k, label, details, kind, v, v, lo, hi,
       CASE WHEN kind='number' THEN '{"integer":true}'::jsonb ELSE '{}'::jsonb END, false, true
FROM config_categories CROSS JOIN (VALUES
    ('noob_protection_hours', 'Newcomer truce (hours)', 'Block hostile missions both ways while either player is new. Zero disables the truce.', 'number', '0', 0, 8760),
    ('noob_protection_extended_points', 'Second protection tier (points)', 'Above the first tier, apply another score ratio until this threshold. Zero disables this tier.', 'number', '0', 0, 1000000000),
    ('noob_protection_extended_multiplier', 'Second tier ratio', 'Block hostile missions in either direction when the stronger score exceeds this multiple of the weaker score.', 'number', '10', 1, 1000),
    ('noob_protection_inactive_days', 'Inactive target exception (days)', 'Lift newcomer protection against targets inactive for this many days. Zero keeps protection.', 'number', '0', 0, 365),
    ('noob_protection_espionage', 'Protect against espionage', 'Apply newcomer protection to espionage missions too.', 'boolean', 'true', null, null),
    ('honor_enabled', 'Honor and bandit standings', 'Score fleet battles between players and show honor and bandit rankings.', 'boolean', 'false', null, null),
    ('honor_ratio', 'Honorable attack ratio', 'Attacking a non-bandit with more than this multiple of the defending score loses honor.', 'number', '5', 1, 1000),
    ('honor_cap', 'Honor limit per side', 'Maximum points gained or lost per side per battle, shared across participants.', 'number', '1000', 1, 1000000),
    ('bandit_threshold', 'Bandit threshold', 'A player becomes a bandit when honor reaches the negative of this number.', 'number', '100', 1, 1000000000)
) AS settings(k,label,details,kind,v,lo,hi)
WHERE category_name='combat'
ON CONFLICT (parameter_key) DO NOTHING;

-- One snapshot for global settings and local overrides. No mutable caches.
CREATE OR REPLACE FUNCTION combat_policy(p_world bigint)
RETURNS TABLE (truce_hours integer,
    extended_points integer,
    extended_multiplier integer,
    inactive_days integer,
    espionage boolean,
    honor_enabled boolean,
    honor_ratio integer,
    honor_cap integer,
    bandit_threshold integer)
LANGUAGE SQL STABLE AS $$
    WITH cfg AS (
        SELECT jsonb_object_agg(c.parameter_key, COALESCE(u.game_settings->>c.parameter_key,c.current_value)) AS opts
        FROM universes u CROSS JOIN config_parameters c
        WHERE u.id = p_world AND c.parameter_key IN (
            'combat.noob_protection_hours',
            'combat.noob_protection_extended_points',
            'combat.noob_protection_extended_multiplier',
            'combat.noob_protection_inactive_days',
            'combat.noob_protection_espionage',
            'combat.honor_enabled',
            'combat.honor_ratio',
            'combat.honor_cap',
            'combat.bandit_threshold')
    )
    SELECT
        (opts->>'combat.noob_protection_hours')::integer,
        (opts->>'combat.noob_protection_extended_points')::integer,
        (opts->>'combat.noob_protection_extended_multiplier')::integer,
        (opts->>'combat.noob_protection_inactive_days')::integer,
        (opts->>'combat.noob_protection_espionage')::boolean,
        (opts->>'combat.honor_enabled')::boolean,
        (opts->>'combat.honor_ratio')::integer,
        (opts->>'combat.honor_cap')::integer,
        (opts->>'combat.bandit_threshold')::integer
    FROM cfg
$$;
