-- A token requested on the staff site can only replace the first factor of
-- that browser's staff login. Never let a player email token serve as one.
ALTER TABLE auth_action_tokens ADD COLUMN IF NOT EXISTS staff_binding BYTEA
    CHECK (staff_binding IS NULL OR (purpose = 'email_login' AND octet_length(staff_binding) = 32));

CREATE OR REPLACE FUNCTION staff_email_login_allowed(person INTEGER)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT EXISTS (
        SELECT FROM users u
        JOIN auth_second_factors f ON f.user_id = u.id
        JOIN staff_factor_approvals a ON a.user_id = u.id AND a.factor_confirmed_at = f.confirmed_at
        WHERE u.id = person AND u.email_verified AND u.universe_id IS NOT NULL
          AND u.password_hash <> '' AND u.password_hash NOT LIKE '!%'
          AND NOT u.is_bot AND NOT u.is_banned AND u.deleted_at IS NULL
          AND NOT u.privacy_erasure_pending AND u.privacy_erased_at IS NULL
          AND NOT u.privacy_restriction_active AND COALESCE(u.account_status, 'active') = 'active'
          AND EXISTS (SELECT FROM staff_role_grants g WHERE g.user_id = u.id
                      AND (g.expires_at IS NULL OR g.expires_at > now()))
    )
$$;

-- A replacement approval must not revive an earlier mail challenge.
CREATE OR REPLACE FUNCTION invalidate_staff_login_links() RETURNS TRIGGER
LANGUAGE plpgsql SET search_path = public, pg_temp AS $$
BEGIN
    UPDATE auth_action_tokens SET revoked_at = now()
    WHERE user_id = OLD.user_id AND purpose = 'email_login' AND staff_binding IS NOT NULL
      AND consumed_at IS NULL AND revoked_at IS NULL;
    RETURN OLD;
END
$$;
DROP TRIGGER IF EXISTS invalidate_staff_login_links ON staff_factor_approvals;
CREATE TRIGGER invalidate_staff_login_links AFTER UPDATE OR DELETE ON staff_factor_approvals
    FOR EACH ROW EXECUTE FUNCTION invalidate_staff_login_links();
