-- Global, advisory only. The auth.* prefix requires the security permission.
-- Nothing marks the account permanently, sends mail or schedules erasure.
INSERT INTO config_categories (category_name, display_name, description, sort_order)
VALUES ('inactivity', 'Account inactivity',
        'Staff review only. Counts full days since registration, sign-in or authenticated activity. Never sends messages or changes accounts.', 75)
ON CONFLICT (category_name) DO NOTHING;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, is_public, is_editable)
SELECT category_id, 'auth.inactivity_' || key, label, help, 'boolean', initial, initial, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('enabled', 'Review inactivity', 'Show review badges in Players to staff with personal data access. Excludes bots, bans and restricted accounts.', 'false'),
    ('vacation', 'Exempt vacation mode', 'Skip accounts while vacation mode is active.', 'true'),
    ('staff', 'Exempt staff', 'Skip administrators and holders of current staff roles.', 'true'),
    ('paid', 'Exempt paying players', 'Skip players with a confirmed live purchase, including a gift purchase.', 'true')
) AS settings(key, label, help, initial)
WHERE category_name = 'inactivity'
ON CONFLICT (parameter_key) DO NOTHING;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules,
     is_public, is_editable)
SELECT category_id, 'auth.inactivity_' || key, label, help, 'number', initial::TEXT, initial::TEXT,
       minimum, 3650, '{"integer":true}'::JSONB, FALSE, TRUE
FROM config_categories CROSS JOIN (VALUES
    ('days', 'Days until inactive', 'Mark inactive after this many complete days without activity.', 30, 1),
    ('warning', 'Advance warning (days)', 'Show a staff warning before inactivity, starting after at least one full day. Zero disables warnings.', 7, 0),
    ('grace', 'Additional days until long inactive', 'After the inactivity threshold, wait this many more days before escalating the badge.', 60, 1)
) AS settings(key, label, help, initial, minimum)
WHERE category_name = 'inactivity'
ON CONFLICT (parameter_key) DO NOTHING;

-- Evaluate with the same snapshot as the scoped player search. No retained
-- activity log, preview side effects, or need for a background job.
CREATE OR REPLACE FUNCTION account_inactivity(player users, rules JSONB)
RETURNS TEXT LANGUAGE plpgsql STABLE AS $$
DECLARE
    idle_days INTEGER;
    threshold INTEGER;
BEGIN
    IF rules ->> 'enabled' IS DISTINCT FROM 'true' OR player.is_bot OR player.is_banned
       OR player.privacy_erased_at IS NOT NULL OR player.privacy_erasure_pending
       OR player.privacy_restriction_active
       OR (player.vacation_mode AND rules ->> 'vacation' IS DISTINCT FROM 'false') THEN
        RETURN NULL;
    END IF;
    idle_days := floor(extract(epoch FROM (now() - greatest(
        player.created_at, player.last_login, player.last_login_at,
        (SELECT max(last_used_at) FROM auth_sessions WHERE user_id = player.id)
    ))) / 86400)::INTEGER;
    threshold := (rules ->> 'days')::INTEGER;
    IF idle_days IS NULL OR threshold IS NULL OR idle_days < greatest(1, threshold - (rules ->> 'warning')::INTEGER) THEN
        RETURN NULL;
    END IF;
    IF rules ->> 'staff' IS DISTINCT FROM 'false' AND (player.is_admin OR EXISTS (
        SELECT 1 FROM staff_role_grants WHERE user_id = player.id
            AND (expires_at IS NULL OR expires_at > now())
    )) THEN
        RETURN NULL;
    END IF;
    IF rules ->> 'paid' IS DISTINCT FROM 'false' AND EXISTS (
        SELECT 1 FROM payment_orders WHERE user_id = player.id AND mode = 'live'
            AND status IN ('paid', 'chargeback_won')
    ) THEN
        RETURN NULL;
    END IF;
    RETURN CASE
        WHEN idle_days >= threshold + (rules ->> 'grace')::INTEGER THEN 'long'
        WHEN idle_days >= threshold THEN 'inactive'
        ELSE 'warning'
    END;
END $$;
