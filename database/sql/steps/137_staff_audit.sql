-- Staff security settings and the append-only audit log (ADM-008 to ADM-010, ADM-014 to ADM-016).
--
-- The older tables admin_audit_logs and admin_audit_log stay as they are.
-- Nothing writes to them any more.

CREATE TABLE IF NOT EXISTS staff_security_settings (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    idle_minutes INTEGER NOT NULL DEFAULT 15 CHECK (idle_minutes BETWEEN 5 AND 60),
    absolute_minutes INTEGER NOT NULL DEFAULT 480 CHECK (absolute_minutes BETWEEN 15 AND 1440),
    step_up_seconds INTEGER NOT NULL DEFAULT 300 CHECK (step_up_seconds BETWEEN 60 AND 900),
    -- Empty means that every address is allowed.
    allowed_networks CIDR[] NOT NULL DEFAULT ARRAY[]::CIDR[]
        CHECK (cardinality(allowed_networks) <= 100),
    audit_retention_months INTEGER NOT NULL DEFAULT 6
        CHECK (audit_retention_months BETWEEN 1 AND 6),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT staff_security_settings_order CHECK (absolute_minutes >= idle_minutes)
);
INSERT INTO staff_security_settings (singleton) VALUES (TRUE) ON CONFLICT DO NOTHING;

CREATE TABLE IF NOT EXISTS staff_audit_log (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    source TEXT NOT NULL CHECK (source IN ('admin', 'host', 'database', 'mcp')),
    -- The account number only. Readers look the name up, so an erased person
    -- appears under the pseudonym without a change to this table.
    actor_user_id INTEGER,
    actor_roles TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    action TEXT NOT NULL CHECK (action ~ '^[a-z][a-z0-9_.]{1,99}$'),
    target_type TEXT CHECK (char_length(target_type) BETWEEN 1 AND 50),
    target_id TEXT CHECK (char_length(target_id) BETWEEN 1 AND 200),
    universe_id BIGINT,
    reason TEXT CHECK (char_length(reason) BETWEEN 1 AND 500),
    before_state JSONB,
    after_state JSONB,
    result TEXT NOT NULL CHECK (result IN ('done', 'refused')),
    refusal TEXT CHECK (char_length(refusal) BETWEEN 1 AND 100),
    client_address TEXT CHECK (char_length(client_address) <= 45),
    CONSTRAINT staff_audit_log_refusal CHECK ((result = 'refused') = (refusal IS NOT NULL)),
    CONSTRAINT staff_audit_log_actor CHECK (source NOT IN ('admin', 'mcp') OR actor_user_id IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_staff_audit_log_time ON staff_audit_log (occurred_at);
CREATE INDEX IF NOT EXISTS idx_staff_audit_log_actor ON staff_audit_log (actor_user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_staff_audit_log_action ON staff_audit_log (action, id DESC);
CREATE INDEX IF NOT EXISTS idx_staff_audit_log_target ON staff_audit_log (target_type, target_id, id DESC);

-- Entries are never changed. They can be deleted only once they are older than
-- the retention period, which is all the retention job needs.
CREATE OR REPLACE FUNCTION staff_audit_append_only()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    months INTEGER;
BEGIN
    IF TG_OP = 'DELETE' THEN
        SELECT audit_retention_months INTO months FROM staff_security_settings;
        IF OLD.occurred_at < now() - make_interval(months => COALESCE(months, 6)) THEN
            RETURN OLD;
        END IF;
    END IF;
    RAISE EXCEPTION 'the staff audit log is append-only' USING ERRCODE = '42501';
END;
$$;

DROP TRIGGER IF EXISTS staff_audit_log_append_only ON staff_audit_log;
CREATE TRIGGER staff_audit_log_append_only
    BEFORE UPDATE OR DELETE ON staff_audit_log
    FOR EACH ROW EXECUTE FUNCTION staff_audit_append_only();
DROP TRIGGER IF EXISTS staff_audit_log_no_truncate ON staff_audit_log;
CREATE TRIGGER staff_audit_log_no_truncate
    BEFORE TRUNCATE ON staff_audit_log
    FOR EACH STATEMENT EXECUTE FUNCTION staff_audit_append_only();

COMMENT ON TABLE staff_audit_log IS
    'Every staff action, done or refused. Append-only; holds no secrets, names or addresses of players.';
