-- Viewing the game as another player is reserved for Superadmins and Super
-- Game Masters. Superadmins already hold '*'. Keep the SGM right revocable.
INSERT INTO role_permissions (role_id, permission_id)
SELECT roles.id, permissions.id FROM roles, permissions
WHERE roles.name = 'super_game_master' AND permissions.name = 'user:impersonate'
ON CONFLICT DO NOTHING;

-- Filter before aggregating grants, including those sent to another shard.
-- A copied role, or a scoped SGM role in a different universe combined with
-- a custom role here, must never supply this permission.
CREATE OR REPLACE FUNCTION staff_permissions(p_user_id INTEGER, p_universe_id BIGINT)
RETURNS TEXT[]
LANGUAGE SQL
STABLE
AS $$
    WITH visitor AS (
        SELECT NULLIF(current_setting('app.visiting_staff', TRUE), '')::JSONB AS staff
    )
    SELECT COALESCE(array_agg(DISTINCT name ORDER BY name), ARRAY[]::TEXT[])
    FROM (
        SELECT permissions.name::TEXT AS name
        FROM staff_role_grants AS held
        JOIN users ON users.id = held.user_id
        JOIN roles ON roles.id = held.role_id
        JOIN role_permissions ON role_permissions.role_id = held.role_id
        JOIN permissions ON permissions.id = role_permissions.permission_id
        WHERE held.user_id = p_user_id
          AND (permissions.name <> '*' OR roles.name = 'superadmin')
          AND (permissions.name <> 'user:impersonate'
               OR roles.name IN ('superadmin', 'super_game_master'))
          AND (held.universe_id IS NULL OR held.universe_id = p_universe_id)
          AND (held.expires_at IS NULL OR held.expires_at > now())
          AND NOT users.is_banned
          AND NOT users.privacy_restriction_active
          AND NOT users.privacy_erasure_pending
          AND users.privacy_erased_at IS NULL
        UNION ALL
        SELECT jsonb_array_elements_text(held.value->'permissions')
        FROM visitor, jsonb_array_elements(visitor.staff->'grants') AS held
        WHERE (visitor.staff->>'userId')::INTEGER = p_user_id
          AND (held.value->>'universeId' IS NULL
               OR (held.value->>'universeId')::BIGINT = p_universe_id
               OR (held.value->>'universeId')::BIGINT = ANY (universe_with_merged(p_universe_id)))
    ) AS all_held
$$;
