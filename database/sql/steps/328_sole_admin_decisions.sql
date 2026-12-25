-- Only a unique administrator may act alone. A second grant disables the
-- exception even when that administrator is signed out or temporarily banned.
CREATE OR REPLACE FUNCTION sole_staff_admin(person INTEGER)
RETURNS BOOLEAN LANGUAGE sql STABLE SET search_path = public, pg_temp AS $$
    SELECT staff_can(person, NULL, 'mcp:approve')
        AND EXISTS (
            SELECT 1 FROM staff_role_grants g JOIN roles r ON r.id = g.role_id
            WHERE g.user_id = person AND r.name IN ('admin','superadmin')
              AND g.universe_id IS NULL AND (g.expires_at IS NULL OR g.expires_at > now())
        )
        AND NOT EXISTS (
            SELECT 1 FROM staff_role_grants g JOIN roles r ON r.id = g.role_id
            WHERE g.user_id <> person AND (g.expires_at IS NULL OR g.expires_at > now())
              AND (r.name IN ('admin','superadmin')
                   OR staff_can(g.user_id, g.universe_id, 'mcp:approve'))
        )
$$;

-- Check the roster when the decision is made. Later role changes must not
-- invalidate a completed decision or prevent privacy redaction.
CREATE OR REPLACE FUNCTION guard_sole_decision() RETURNS trigger LANGUAGE plpgsql
SET search_path = public, pg_temp AS $$
DECLARE
    requester INTEGER;
BEGIN
    IF NEW.decided_by IS NULL THEN RETURN NEW; END IF;
    IF TG_TABLE_NAME = 'mcp_approvals' THEN requester := NEW.user_id;
    ELSE requester := NEW.requested_by; END IF;
    IF NEW.decided_by = requester AND (
        TG_OP <> 'UPDATE' OR OLD.status <> 'waiting'
        OR NEW.status NOT IN ('approved','done','failed','stopped')
        OR NOT sole_staff_admin(requester)
    ) THEN
        RAISE EXCEPTION 'a second administrator is required' USING ERRCODE = '42501';
    END IF;
    RETURN NEW;
END $$;

ALTER TABLE mcp_approvals DROP CONSTRAINT IF EXISTS mcp_approvals_second_person;
DROP TRIGGER IF EXISTS sole_approval ON mcp_approvals;
CREATE TRIGGER sole_approval BEFORE INSERT OR UPDATE OF decided_by ON mcp_approvals
    FOR EACH ROW EXECUTE FUNCTION guard_sole_decision();

ALTER TABLE staff_grants DROP CONSTRAINT IF EXISTS staff_grants_two_people;
DROP TRIGGER IF EXISTS sole_approval ON staff_grants;
CREATE TRIGGER sole_approval BEFORE INSERT OR UPDATE OF decided_by ON staff_grants
    FOR EACH ROW EXECUTE FUNCTION guard_sole_decision();
