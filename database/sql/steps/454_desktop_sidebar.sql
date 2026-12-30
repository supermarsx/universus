-- Leave the familiar fixed sidebar in place until the player opts in.
ALTER TABLE theme_preferences ADD COLUMN IF NOT EXISTS sidebar_mode TEXT
    NOT NULL DEFAULT 'fixed' CHECK (sidebar_mode IN ('fixed', 'manual', 'auto'));

INSERT INTO config_parameters(category_id, parameter_key, parameter_name, description,
                              data_type, current_value, default_value, is_public, is_editable)
SELECT category_id, 'navigation.sidebar_enabled', 'Allow collapsible desktop sidebar',
       'Let players collapse the desktop sidebar manually or automatically. Turning this off keeps it fixed without deleting preferences.',
       'boolean', 'true', 'true', FALSE, TRUE
FROM config_categories WHERE category_name='navigation'
ON CONFLICT(parameter_key) DO NOTHING;

CREATE OR REPLACE FUNCTION desktop_sidebar_allowed(settings JSONB)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT COALESCE(settings ->> 'navigation.sidebar_enabled',
        (SELECT current_value FROM config_parameters
         WHERE parameter_key = 'navigation.sidebar_enabled' AND retired_at IS NULL),
        'true') = 'true'
$$;
