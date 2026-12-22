-- Migration 174: settings for request limits and MCP tokens (SEC-008, SEC-009)
--
-- Values an operator has already changed are kept.
INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category.category_id, setting.key, setting.name, setting.description, 'number',
       setting.value, setting.value, setting.min_value, setting.max_value,
       '{"integer": true}'::jsonb, setting.is_public
FROM (VALUES
    ('ships', 'fleet.launches_per_hour', 'Fleet Launches per Hour',
     'Fleets one player may send in 60 minutes, probes included', '30', 1, 10000, TRUE),
    ('moderation', 'chat.attempts_per_minute', 'Chat Attempts per Minute',
     'Chat lines one player may try to post in 60 seconds, refused ones included',
     '30', 1, 1000, TRUE),
    ('moderation', 'limits.requests_per_minute', 'Requests per Minute',
     'Requests of one signed-in player in 60 seconds', '600', 60, 10000, TRUE),
    ('moderation', 'limits.changes_per_minute', 'Changes per Minute',
     'Requests of one player that change something in 60 seconds', '120', 10, 10000, TRUE),
    ('moderation', 'limits.public_requests_per_minute', 'Public Requests per Minute',
     'Requests without a login from one address in 60 seconds', '3000', 60, 100000, FALSE),
    ('moderation', 'limits.sign_in_requests_per_minute', 'Sign-in Requests per Minute',
     'Login, registration and recovery requests from one address in 60 seconds',
     '60', 5, 10000, FALSE),
    ('moderation', 'mcp.token_days_max', 'Longest Life of an MCP Token',
     'Days a player may let an MCP token live', '365', 1, 365, TRUE),
    ('moderation', 'mcp.staff_token_days_max', 'Longest Life of a Staff MCP Token',
     'Days a staff MCP token may live', '7', 1, 30, FALSE),
    ('moderation', 'mcp.tokens_per_person', 'MCP Tokens per Person',
     'Usable MCP tokens one person may have at the same time', '10', 1, 100, TRUE)
) AS setting (category, key, name, description, value, min_value, max_value, is_public)
JOIN config_categories AS category ON category.category_name = setting.category
ON CONFLICT (parameter_key) DO NOTHING;

DO $$
BEGIN
    IF (SELECT COUNT(*) FROM config_parameters
        WHERE parameter_key IN (
            'fleet.launches_per_hour', 'chat.attempts_per_minute',
            'limits.requests_per_minute', 'limits.changes_per_minute',
            'limits.public_requests_per_minute', 'limits.sign_in_requests_per_minute',
            'mcp.token_days_max', 'mcp.staff_token_days_max', 'mcp.tokens_per_person')) <> 9
    THEN
        RAISE EXCEPTION 'request limit settings are missing';
    END IF;
END $$;
