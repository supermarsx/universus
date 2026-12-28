-- Limit the role to community chat and player lookup. Never promote an
-- existing custom role, or restore revoked permissions on a repeated run.
WITH added AS (
    INSERT INTO roles (name, description, protected)
    VALUES ('community_mod', 'Community chat moderation', TRUE)
    ON CONFLICT (name) DO NOTHING
    RETURNING id
)
INSERT INTO role_permissions (role_id, permission_id)
SELECT added.id, p.id
FROM added CROSS JOIN permissions p
WHERE p.name IN ('staff:chat', 'user:read', 'user:mute', 'content:moderate');

-- Only protected grants in the player's universe may supply a public role.
-- Lower-priority roles never displace a previously eligible badge.
CREATE OR REPLACE FUNCTION eligible_staff_role(person INTEGER)
RETURNS TEXT LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT r.name::text
    FROM staff_role_grants AS g
    JOIN users AS u ON u.id = g.user_id
    JOIN roles AS r ON r.id = g.role_id
    JOIN unnest(ARRAY['superadmin','super_game_master','game_master','super_mod',
                      'mod','community_mod','support']) WITH ORDINALITY AS badge(role_name, priority)
      ON badge.role_name = r.name
    WHERE g.user_id = person AND (g.universe_id IS NULL OR g.universe_id = u.universe_id)
      AND (g.expires_at IS NULL OR g.expires_at > now())
      AND r.protected AND NOT u.is_banned AND NOT u.privacy_restriction_active
      AND NOT u.privacy_erasure_pending AND u.privacy_erased_at IS NULL AND u.account_status = 'active'
    ORDER BY badge.priority
    LIMIT 1
$$;

CREATE OR REPLACE FUNCTION staff_badge_label(granted_role TEXT, style TEXT)
RETURNS TEXT LANGUAGE sql IMMUTABLE STRICT AS $$
    SELECT CASE style
        WHEN 'staff' THEN 'staff'
        WHEN 'group' THEN CASE
            WHEN granted_role IN ('super_mod','mod','community_mod') THEN 'moderator'
            WHEN granted_role = 'support' THEN 'support'
            WHEN granted_role IN ('superadmin','super_game_master','game_master') THEN 'admin'
        END
        WHEN 'role' THEN granted_role
    END
$$;
