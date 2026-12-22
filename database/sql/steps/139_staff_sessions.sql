-- Admin sessions, approval of second factors, and the audit of privacy decisions
-- (ADM-007, ADM-008, ADM-014).

-- An ordinary session opens the admin site only after it was opened for that
-- purpose with a second factor. It ends on its own timers.
CREATE TABLE IF NOT EXISTS staff_sessions (
    session_id TEXT PRIMARY KEY REFERENCES auth_sessions (session_id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    opened_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_staff_sessions_user ON staff_sessions (user_id);

-- Whoever knows a staff password could enrol a factor of their own. A factor
-- therefore counts only after a one-time code from another admin or the host,
-- and only the factor that was confirmed at that moment.
CREATE TABLE IF NOT EXISTS staff_factor_approvals (
    user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    factor_confirmed_at TIMESTAMPTZ NOT NULL,
    approved_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS staff_activation_codes (
    user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    code_digest BYTEA NOT NULL CHECK (octet_length(code_digest) = 32),
    -- NULL when it was issued on the host.
    issued_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    issued_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);

-- Whether a session may use staff rights now: opened for it, within its timers,
-- and with the approved factor. Services that only know the session ask this.
CREATE OR REPLACE FUNCTION staff_session_is_open(p_session_id TEXT)
RETURNS BOOLEAN
LANGUAGE sql
STABLE
AS $$
    SELECT EXISTS (
        SELECT 1
        FROM staff_sessions AS staff
        JOIN auth_sessions AS session ON session.session_id = staff.session_id
        JOIN auth_second_factors AS factor
          ON factor.user_id = staff.user_id AND session.second_factor_at >= factor.confirmed_at
        JOIN staff_factor_approvals AS approval
          ON approval.user_id = staff.user_id
         AND approval.factor_confirmed_at = factor.confirmed_at
        CROSS JOIN staff_security_settings AS settings
        WHERE staff.session_id = p_session_id
          AND staff.last_used_at > now() - make_interval(mins => settings.idle_minutes)
          AND staff.opened_at > now() - make_interval(mins => settings.absolute_minutes)
    )
$$;

-- The privacy repository commits its own transactions. These triggers put the
-- entry into the same one.
CREATE OR REPLACE FUNCTION staff_audit_privacy()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    entry JSONB := to_jsonb(NEW);
    actor INTEGER;
BEGIN
    actor := COALESCE(entry ->> 'admin_user_id', entry ->> 'changed_by_admin_id',
                      entry ->> 'actor_user_id')::INTEGER;
    INSERT INTO staff_audit_log (
        source, actor_user_id, actor_roles, action, target_type, target_id, universe_id,
        reason, after_state, result
    ) VALUES (
        'admin', actor,
        ARRAY(SELECT roles.name::TEXT FROM staff_role_grants AS held
              JOIN roles ON roles.id = held.role_id
              WHERE held.user_id = actor AND (held.expires_at IS NULL OR held.expires_at > now())
              ORDER BY 1),
        TG_ARGV[0], TG_ARGV[1],
        COALESCE(entry ->> TG_ARGV[2], entry ->> 'universe_id'),
        (entry ->> 'universe_id')::BIGINT, entry ->> 'reason_code',
        entry - 'reason_code', 'done'
    );
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS staff_audit_privacy ON privacy_admin_decisions;
CREATE TRIGGER staff_audit_privacy AFTER INSERT ON privacy_admin_decisions
    FOR EACH ROW EXECUTE FUNCTION staff_audit_privacy('privacy.decision', 'privacy_request', 'request_id');
DROP TRIGGER IF EXISTS staff_audit_privacy ON privacy_restriction_events;
CREATE TRIGGER staff_audit_privacy AFTER INSERT ON privacy_restriction_events
    FOR EACH ROW WHEN (NEW.actor_type = 'admin')
    EXECUTE FUNCTION staff_audit_privacy('privacy.restriction_released', 'player', 'user_id');
DROP TRIGGER IF EXISTS staff_audit_privacy ON privacy_retention_settings;
CREATE TRIGGER staff_audit_privacy AFTER INSERT ON privacy_retention_settings
    FOR EACH ROW EXECUTE FUNCTION staff_audit_privacy('privacy.retention_changed', 'universe', 'universe_id');
DROP TRIGGER IF EXISTS staff_audit_privacy ON privacy_retention_runs;
CREATE TRIGGER staff_audit_privacy AFTER INSERT ON privacy_retention_runs
    FOR EACH ROW WHEN (NEW.actor_type = 'admin')
    EXECUTE FUNCTION staff_audit_privacy('privacy.retention_run', 'universe', 'universe_id');
