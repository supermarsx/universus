-- Password login only. This preference grants no session assurance on its own.
ALTER TABLE users ADD COLUMN IF NOT EXISTS email_login_enabled BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE auth_action_tokens
    ADD COLUMN IF NOT EXISTS login_failures SMALLINT NOT NULL DEFAULT 0 CHECK (login_failures BETWEEN 0 AND 5),
    DROP CONSTRAINT IF EXISTS auth_action_tokens_purpose_check;
ALTER TABLE auth_action_tokens ADD CONSTRAINT auth_action_tokens_purpose_check
    CHECK (purpose IN ('password_reset', 'email_verification', 'email_change', 'email_change_undo', 'email_login'));
CREATE INDEX IF NOT EXISTS auth_email_login_last ON auth_action_tokens(user_id, created_at DESC)
    WHERE purpose = 'email_login';
INSERT INTO communication_templates (channel, template_key, category, provider_template_key)
VALUES ('email', 'email_login', 'security', 'universus.email.email_login.v1')
ON CONFLICT (channel, template_key) DO NOTHING;

CREATE OR REPLACE FUNCTION email_login_allowed(person INTEGER)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT EXISTS (
        SELECT FROM users u WHERE u.id = person AND u.email_verified
            AND u.password_hash <> '' AND u.password_hash NOT LIKE '!%'
            AND u.universe_id IS NOT NULL AND NOT u.is_bot AND NOT u.is_admin
            AND NOT u.is_banned AND NOT u.privacy_erasure_pending AND u.privacy_erased_at IS NULL
            AND NOT EXISTS (
                SELECT FROM staff_role_grants g WHERE g.user_id = u.id
                    AND (g.expires_at IS NULL OR g.expires_at > now())
            )
    )
$$;

-- A change away and back again must never revive an old login link.
CREATE OR REPLACE FUNCTION invalidate_email_login() RETURNS TRIGGER
LANGUAGE plpgsql SET search_path = public, pg_temp AS $$
BEGIN
    IF NEW.privacy_erased_at IS NOT NULL THEN NEW.email_login_enabled := FALSE; END IF;
    IF NEW.email IS DISTINCT FROM OLD.email OR NEW.password_hash IS DISTINCT FROM OLD.password_hash
        OR NEW.email_verified IS DISTINCT FROM OLD.email_verified
        OR NEW.email_login_enabled IS DISTINCT FROM OLD.email_login_enabled
        OR NEW.auth_epoch IS DISTINCT FROM OLD.auth_epoch THEN
        UPDATE auth_action_tokens SET revoked_at = now()
        WHERE user_id = OLD.id AND purpose = 'email_login' AND consumed_at IS NULL AND revoked_at IS NULL;
    END IF;
    RETURN NEW;
END
$$;
DROP TRIGGER IF EXISTS users_invalidate_email_login ON users;
CREATE TRIGGER users_invalidate_email_login
BEFORE UPDATE OF email, password_hash, email_verified, email_login_enabled, auth_epoch, privacy_erased_at
ON users FOR EACH ROW EXECUTE FUNCTION invalidate_email_login();
