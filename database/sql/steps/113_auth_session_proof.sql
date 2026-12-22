-- When and how a session proved who is using it, and the throttles that the
-- account recovery and second factor routes need.

ALTER TABLE auth_sessions
    ADD COLUMN IF NOT EXISTS authenticated_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS second_factor_at TIMESTAMPTZ;

COMMENT ON COLUMN auth_sessions.authenticated_at IS
    'Last time the password was confirmed in this session. Sensitive actions need a recent value. NULL means never.';
COMMENT ON COLUMN auth_sessions.second_factor_at IS
    'Last time a second factor was confirmed in this session. NULL means never.';

ALTER TABLE auth_login_throttles
    DROP CONSTRAINT IF EXISTS auth_login_throttles_scope_check;
ALTER TABLE auth_login_throttles
    ADD CONSTRAINT auth_login_throttles_scope_check CHECK (scope IN (
        'account', 'ip', 'registration_ip',
        'recovery_ip', 'recovery_account', 'verification_account',
        'second_factor', 'password_confirmation'
    ));
