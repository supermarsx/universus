-- Staff roles (RBA-001 to RBA-010). Roles and permissions come from steps 42
-- to 44; who holds a role is now recorded in staff_role_grants.
--
-- users.is_admin is no longer an input. It is derived: TRUE exactly while the
-- account holds the superadmin role. Code that still reads it therefore agrees
-- with the roles, and writing it gives nobody anything.

-- Step 45 logged these changes to the old table and failed on an empty
-- setting. The trigger at the end of this step replaces it.
DROP TRIGGER IF EXISTS trigger_role_permissions_audit ON role_permissions;
DROP TRIGGER IF EXISTS trigger_roles_audit ON roles;
DROP TRIGGER IF EXISTS trigger_admin_users_role_audit ON admin_users;

INSERT INTO permissions (name, description) VALUES
    ('user:impersonate', 'View the game as a player, read-only'),
    ('payments:read', 'Read orders and payments'),
    ('payments:refund', 'Refund payments and adjust Dark Matter'),
    ('payments:reconcile', 'Reconcile payments with providers'),
    ('payments:retention', 'Set how long financial records are kept'),
    ('privacy:read', 'Read privacy requests'),
    ('privacy:manage', 'Decide privacy requests, holds and restrictions'),
    ('privacy:retention', 'Set and run retention'),
    ('ads:manage', 'Manage advertising placements and campaigns'),
    ('ads:consent', 'Read advertising consent totals'),
    ('security:manage', 'Set session limits and allowed addresses of the admin site'),
    ('server:migrations', 'Read and run tenant migrations')
ON CONFLICT (name) DO NOTHING;

INSERT INTO roles (name, description, protected) VALUES
    ('finance', 'Payments and refunds', TRUE),
    ('privacy_officer', 'Privacy requests', TRUE),
    ('ads_manager', 'Advertising', TRUE)
ON CONFLICT (name) DO NOTHING;

UPDATE roles SET protected = TRUE
WHERE name IN ('superadmin', 'super_game_master', 'game_master', 'super_mod', 'mod',
               'auditor', 'support', 'finance', 'privacy_officer', 'ads_manager');
UPDATE roles SET protected = FALSE WHERE protected IS NULL;
ALTER TABLE roles ALTER COLUMN protected SET NOT NULL;
COMMENT ON COLUMN roles.protected IS 'A default role: it can be copied, but not changed or deleted.';

INSERT INTO role_permissions (role_id, permission_id)
SELECT roles.id, permissions.id
FROM (VALUES
    ('finance', 'payments:read'), ('finance', 'payments:refund'),
    ('finance', 'payments:reconcile'), ('finance', 'payments:retention'),
    ('privacy_officer', 'privacy:read'), ('privacy_officer', 'privacy:manage'),
    ('privacy_officer', 'privacy:retention'),
    ('ads_manager', 'ads:manage'), ('ads_manager', 'ads:consent')
) AS wanted (role_name, permission_name)
JOIN roles ON roles.name = wanted.role_name
JOIN permissions ON permissions.name = wanted.permission_name
ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS staff_role_grants (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role_id INTEGER NOT NULL REFERENCES roles (id) ON DELETE RESTRICT,
    -- NULL means every universe.
    universe_id BIGINT REFERENCES universes (id) ON DELETE CASCADE,
    -- NULL means until it is removed.
    expires_at TIMESTAMPTZ,
    granted_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    granted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    reason TEXT NOT NULL CHECK (char_length(BTRIM(reason)) BETWEEN 1 AND 500)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_staff_role_grants_once
    ON staff_role_grants (user_id, role_id, COALESCE(universe_id, 0));
CREATE INDEX IF NOT EXISTS idx_staff_role_grants_role ON staff_role_grants (role_id);

-- Permissions an account has now. Without a universe only grants for every
-- universe count. Banned, restricted and erased accounts have none.
CREATE OR REPLACE FUNCTION staff_permissions(p_user_id INTEGER, p_universe_id BIGINT)
RETURNS TEXT[]
LANGUAGE sql STABLE
AS $$
    SELECT COALESCE(array_agg(DISTINCT permissions.name::TEXT ORDER BY permissions.name::TEXT),
                    ARRAY[]::TEXT[])
    FROM staff_role_grants AS held
    JOIN users ON users.id = held.user_id
    JOIN role_permissions ON role_permissions.role_id = held.role_id
    JOIN permissions ON permissions.id = role_permissions.permission_id
    WHERE held.user_id = p_user_id
      AND (held.universe_id IS NULL OR held.universe_id = p_universe_id)
      AND (held.expires_at IS NULL OR held.expires_at > now())
      AND NOT users.is_banned
      AND NOT users.privacy_restriction_active
      AND NOT users.privacy_erasure_pending
      AND users.privacy_erased_at IS NULL
$$;

CREATE OR REPLACE FUNCTION staff_can(p_user_id INTEGER, p_universe_id BIGINT, p_permission TEXT)
RETURNS BOOLEAN
LANGUAGE sql STABLE
AS $$
    SELECT staff_permissions(p_user_id, p_universe_id) && ARRAY['*', p_permission]
$$;

CREATE OR REPLACE FUNCTION staff_handles_privacy(p_user_id INTEGER, p_universe_id BIGINT)
RETURNS BOOLEAN
LANGUAGE sql STABLE
AS $$
    SELECT staff_permissions(p_user_id, p_universe_id)
           && ARRAY['*', 'privacy:manage', 'privacy:retention']
$$;

-- Refuses to end with no superadmin who can sign in. The lock makes two
-- simultaneous removals wait for each other; the second one then sees the first.
CREATE OR REPLACE FUNCTION staff_require_a_superadmin()
RETURNS VOID
LANGUAGE plpgsql
AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(7614882138);
    IF NOT EXISTS (
        SELECT 1
        FROM staff_role_grants AS held
        JOIN roles ON roles.id = held.role_id AND roles.name = 'superadmin'
        JOIN users ON users.id = held.user_id
        WHERE NOT users.is_banned
          AND NOT users.privacy_restriction_active
          AND NOT users.privacy_erasure_pending
          AND users.privacy_erased_at IS NULL
    ) THEN
        RAISE EXCEPTION 'the last superadmin cannot be removed, banned, restricted or erased'
            USING ERRCODE = 'UV001';
    END IF;
END;
$$;

CREATE OR REPLACE FUNCTION staff_check_grant()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF TG_OP = 'UPDATE' THEN
        IF (NEW.id, NEW.user_id, NEW.role_id, NEW.universe_id, NEW.expires_at)
           IS DISTINCT FROM (OLD.id, OLD.user_id, OLD.role_id, OLD.universe_id, OLD.expires_at) THEN
            RAISE EXCEPTION 'a staff grant is replaced, not changed' USING ERRCODE = '42501';
        END IF;
        RETURN NEW;
    END IF;
    IF (NEW.universe_id IS NOT NULL OR NEW.expires_at IS NOT NULL)
       AND EXISTS (SELECT 1 FROM roles WHERE id = NEW.role_id AND name = 'superadmin') THEN
        RAISE EXCEPTION 'superadmin cannot be limited in time or to a universe'
            USING ERRCODE = '23514';
    END IF;
    IF EXISTS (SELECT 1 FROM users WHERE id = NEW.user_id
               AND (is_banned OR privacy_restriction_active OR privacy_erasure_pending
                    OR privacy_erased_at IS NOT NULL)) THEN
        RAISE EXCEPTION 'this account cannot hold a staff role' USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END;
$$;
DROP TRIGGER IF EXISTS staff_role_grants_check ON staff_role_grants;
CREATE TRIGGER staff_role_grants_check
    BEFORE INSERT OR UPDATE ON staff_role_grants
    FOR EACH ROW EXECUTE FUNCTION staff_check_grant();

CREATE OR REPLACE FUNCTION staff_superadmin_changed()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    changed RECORD;
BEGIN
    IF TG_OP = 'DELETE' THEN changed := OLD; ELSE changed := NEW; END IF;
    IF EXISTS (SELECT 1 FROM roles WHERE id = changed.role_id AND name = 'superadmin') THEN
        IF TG_OP = 'DELETE' THEN
            PERFORM staff_require_a_superadmin();
        END IF;
        -- The trigger on users puts the derived value in place, and the change
        -- of the flag ends the sessions of the account in every service.
        UPDATE users SET is_admin = (TG_OP = 'INSERT') WHERE id = changed.user_id;
    END IF;
    RETURN NULL;
END;
$$;
DROP TRIGGER IF EXISTS staff_role_grants_superadmin ON staff_role_grants;
CREATE TRIGGER staff_role_grants_superadmin
    AFTER INSERT OR DELETE ON staff_role_grants
    FOR EACH ROW EXECUTE FUNCTION staff_superadmin_changed();

CREATE OR REPLACE FUNCTION staff_derive_admin_flag()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    NEW.is_admin := EXISTS (
        SELECT 1 FROM staff_role_grants AS held
        JOIN roles ON roles.id = held.role_id AND roles.name = 'superadmin'
        WHERE held.user_id = NEW.id
    );
    RETURN NEW;
END;
$$;

CREATE OR REPLACE FUNCTION staff_account_disabled()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF NEW.privacy_restriction_active OR NEW.privacy_erasure_pending
       OR NEW.privacy_erased_at IS NOT NULL THEN
        DELETE FROM staff_role_grants WHERE user_id = NEW.id;
    ELSIF NEW.is_banned AND NEW.is_admin THEN
        PERFORM staff_require_a_superadmin();
    END IF;
    RETURN NULL;
END;
$$;

-- A role that is in use or a default role cannot disappear, and only
-- superadmin holds the permission for everything.
CREATE OR REPLACE FUNCTION staff_protect_roles()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF TG_TABLE_NAME = 'role_permissions' THEN
        IF EXISTS (SELECT 1 FROM permissions WHERE id = NEW.permission_id AND name = '*')
           AND NOT EXISTS (SELECT 1 FROM roles WHERE id = NEW.role_id AND name = 'superadmin') THEN
            RAISE EXCEPTION 'only superadmin can hold every permission' USING ERRCODE = '42501';
        END IF;
        RETURN NEW;
    END IF;
    IF OLD.protected AND (TG_OP = 'DELETE' OR NEW.name <> OLD.name OR NOT NEW.protected) THEN
        RAISE EXCEPTION 'a default role cannot be deleted or renamed' USING ERRCODE = '42501';
    END IF;
    IF TG_OP = 'DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END;
$$;
DROP TRIGGER IF EXISTS staff_roles_protected ON roles;
CREATE TRIGGER staff_roles_protected
    BEFORE UPDATE OR DELETE ON roles
    FOR EACH ROW EXECUTE FUNCTION staff_protect_roles();
DROP TRIGGER IF EXISTS staff_role_permissions_protected ON role_permissions;
CREATE TRIGGER staff_role_permissions_protected
    BEFORE INSERT OR UPDATE ON role_permissions
    FOR EACH ROW EXECUTE FUNCTION staff_protect_roles();

-- The service writes one full entry per action and says so with this setting.
-- A change made in any other way still leaves a trace.
CREATE OR REPLACE FUNCTION staff_audit_direct_change()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF COALESCE(current_setting('app.staff_audited', TRUE), '') <> 'yes' THEN
        INSERT INTO staff_audit_log (source, action, target_type, before_state, after_state, result)
        VALUES ('database', 'database.' || lower(TG_OP), TG_TABLE_NAME,
                CASE WHEN TG_OP <> 'INSERT' THEN to_jsonb(OLD) END,
                CASE WHEN TG_OP <> 'DELETE' THEN to_jsonb(NEW) END,
                'done');
    END IF;
    RETURN NULL;
END;
$$;
DO $$
DECLARE
    watched TEXT;
BEGIN
    FOREACH watched IN ARRAY ARRAY['roles', 'role_permissions', 'staff_role_grants',
                                   'staff_security_settings'] LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS staff_audit_direct ON %I', watched);
        EXECUTE format('CREATE TRIGGER staff_audit_direct AFTER INSERT OR UPDATE OR DELETE ON %I
                        FOR EACH ROW EXECUTE FUNCTION staff_audit_direct_change()', watched);
    END LOOP;
END;
$$;

-- Existing administrators. The old flag opened every admin route and nothing
-- records who the owner is, so an account with the flag becomes superadmin.
-- An active admin_users row that names a lower level gives that role instead.
INSERT INTO staff_role_grants (user_id, role_id, reason)
SELECT users.id, roles.id, 'Converted from the old admin flag'
FROM users
LEFT JOIN admin_users ON admin_users.user_id = users.id AND admin_users.is_active
JOIN roles ON roles.name = CASE admin_users.admin_level
    WHEN 'game_admin' THEN 'game_master'
    WHEN 'moderator' THEN 'mod'
    WHEN 'support' THEN 'support'
    ELSE 'superadmin'
END
WHERE users.is_admin
  AND NOT users.is_banned
  AND NOT users.privacy_restriction_active
  AND NOT users.privacy_erasure_pending
  AND users.privacy_erased_at IS NULL
ON CONFLICT DO NOTHING;

-- Runs before auth_users_security_epoch (triggers fire in order of name), which
-- must compare the derived value.
DROP TRIGGER IF EXISTS a_staff_admin_flag_is_derived ON users;
CREATE TRIGGER a_staff_admin_flag_is_derived
    BEFORE INSERT OR UPDATE OF is_admin ON users
    FOR EACH ROW EXECUTE FUNCTION staff_derive_admin_flag();
UPDATE users SET is_admin = FALSE WHERE is_admin;

DROP TRIGGER IF EXISTS staff_users_disabled ON users;
CREATE TRIGGER staff_users_disabled
    AFTER UPDATE OF is_banned, privacy_restriction_active, privacy_erasure_pending,
        privacy_erased_at ON users
    FOR EACH ROW
    WHEN ((NEW.is_banned AND NOT OLD.is_banned)
          OR (NEW.privacy_restriction_active AND NOT OLD.privacy_restriction_active)
          OR (NEW.privacy_erasure_pending AND NOT OLD.privacy_erasure_pending)
          OR (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL))
    EXECUTE FUNCTION staff_account_disabled();

COMMENT ON COLUMN users.is_admin IS
    'Derived from staff_role_grants: the account holds superadmin. Writing it has no effect.';

-- The privacy functions of steps 52 and 117 accept administrators. They now ask
-- for a privacy permission. Only that condition changes.
DO $$
DECLARE
    target RECORD;
    changed INTEGER := 0;
BEGIN
    FOR target IN
        SELECT oid, pg_get_functiondef(oid) AS definition
        FROM pg_proc
        WHERE pronamespace = 'public'::regnamespace
          AND prolang = (SELECT oid FROM pg_language WHERE lanname = 'plpgsql')
          AND prosrc LIKE '%AND is_admin = TRUE%'
    LOOP
        EXECUTE replace(target.definition, 'AND is_admin = TRUE',
                        'AND staff_handles_privacy(users.id, users.universe_id)');
        changed := changed + 1;
    END LOOP;
    IF changed <> 5 THEN
        RAISE EXCEPTION 'expected 5 privacy functions that check the admin flag, found %', changed;
    END IF;
END;
$$;
