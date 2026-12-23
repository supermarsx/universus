-- Evidence that a service cannot remove (RET-007, PRV-014, ADM-016): who allowed
-- the daily deletion, what staff decided about the requests of assistants, legal
-- holds and privacy requests. Old rows go through the functions here and in step
-- 256, which decide themselves whether the period of a row is over. The reason
-- for each table is in crates/platform-db/tests/service_role_rights.txt.

CREATE OR REPLACE FUNCTION retention_forget_evidence(p_table TEXT, p_limit INTEGER)
RETURNS BIGINT
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    removed BIGINT;
BEGIN
    CASE p_table
    WHEN 'mcp_approvals' THEN
        DELETE FROM mcp_approvals WHERE id = ANY (ARRAY(
            SELECT id FROM mcp_approvals
            WHERE created_at < retention_cutoff('staff_audit')
            ORDER BY created_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    WHEN 'privacy_legal_holds' THEN
        -- One that was not released has no such date and stays.
        DELETE FROM privacy_legal_holds WHERE id = ANY (ARRAY(
            SELECT id FROM privacy_legal_holds AS entry
            WHERE released_at < now() - make_interval(
                      months => privacy_evidence_retention_months(entry.universe_id))
              AND NOT EXISTS (SELECT 1 FROM privacy_held_accounts AS held
                              WHERE held.user_id = entry.user_id)
            ORDER BY released_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    ELSE
        RAISE EXCEPTION 'no old evidence is deleted from this table' USING ERRCODE = '22023';
    END CASE;
    GET DIAGNOSTICS removed = ROW_COUNT;
    RETURN removed;
END;
$$;

-- The requests themselves, after their evidence, which has a guard of its own.
CREATE OR REPLACE FUNCTION retention_forget_requests(p_ids INTEGER[])
RETURNS BIGINT
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    removed BIGINT;
BEGIN
    DELETE FROM gdpr_requests AS entry
    WHERE id = ANY (p_ids) AND retention_until < now()
      AND status IN ('completed', 'cancelled', 'rejected')
      AND NOT EXISTS (SELECT 1 FROM privacy_held_accounts AS held
                      WHERE held.user_id = entry.user_id);
    GET DIAGNOSTICS removed = ROW_COUNT;
    RETURN removed;
END;
$$;

REVOKE EXECUTE ON FUNCTION retention_forget_evidence(TEXT, INTEGER) FROM PUBLIC;
REVOKE EXECUTE ON FUNCTION retention_forget_requests(INTEGER[]) FROM PUBLIC;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        -- Step 157 has said that the services use the owner of the tables.
        RETURN;
    END IF;
    GRANT EXECUTE ON FUNCTION retention_forget_evidence(TEXT, INTEGER) TO universus_app;
    GRANT EXECUTE ON FUNCTION retention_forget_requests(INTEGER[]) TO universus_app;
    REVOKE UPDATE, DELETE ON retention_approvals, retention_settings FROM universus_app;
    REVOKE DELETE ON mcp_approvals, privacy_legal_holds, gdpr_requests FROM universus_app;
END $$;

-- ---------------------------------------------------------------------------
-- One step forward, and then nothing
-- ---------------------------------------------------------------------------

-- The migrations and the keys to other tables change rows as the owner of the
-- tables; what a merge of universes moves does not come here. A service is only a member of universus_app.
CREATE OR REPLACE FUNCTION changed_by_the_owner(p_table REGCLASS)
RETURNS BOOLEAN
LANGUAGE SQL
STABLE
AS $$
    SELECT pg_has_role(current_user, relowner, 'USAGE') FROM pg_class WHERE oid = p_table
$$;

-- A request is decided once: done (approved and carried out in one transaction),
-- failed, refused or stopped. Who asked, what for and until when is fixed from
-- the start, so nobody approves something else than what the page showed. That
-- it has expired follows from the time and is not written down.
CREATE OR REPLACE FUNCTION mcp_approvals_stay()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    free TEXT[] := '{}';
BEGIN
    IF changed_by_the_owner(TG_RELID) THEN
        free := ARRAY['token_id', 'created_at', 'expires_at'];
        IF NEW.decided_by IS NULL THEN
            free := free || 'decided_by'::TEXT;
        END IF;
    END IF;
    IF OLD.status = 'waiting' AND NEW.status <> 'waiting' THEN
        free := free || ARRAY['status', 'decided_by', 'decided_at', 'decision_reason',
                              'outcome', 'answer'];
    END IF;
    IF to_jsonb(NEW) - free = to_jsonb(OLD) - free THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a request of an assistant is only decided, once' USING ERRCODE = '42501';
END;
$$;
DROP TRIGGER IF EXISTS mcp_approvals_stay ON mcp_approvals;
CREATE TRIGGER mcp_approvals_stay BEFORE UPDATE ON mcp_approvals
    FOR EACH ROW EXECUTE FUNCTION mcp_approvals_stay();
SELECT universe_merge_exempt_trigger('mcp_approvals', 'mcp_approvals_stay');

-- A hold is reviewed while it lasts and released once.
CREATE OR REPLACE FUNCTION privacy_legal_holds_stay()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    free TEXT[] := '{}';
BEGIN
    IF changed_by_the_owner(TG_RELID) THEN
        IF NEW.placed_by IS NULL THEN
            free := free || 'placed_by'::TEXT;
        END IF;
        IF NEW.released_by IS NULL THEN
            free := free || 'released_by'::TEXT;
        END IF;
        IF OLD.released_at IS NOT NULL AND NEW.reason = '(erased account)'
           AND NEW.release_reason = '(erased account)' THEN
            free := free || ARRAY['reason', 'release_reason'];
        END IF;
    END IF;
    IF OLD.released_at IS NULL THEN
        free := free || ARRAY['review_on'];
        IF NEW.released_at IS NOT NULL THEN
            free := free || ARRAY['released_at', 'released_by', 'release_reason'];
        END IF;
    END IF;
    IF to_jsonb(NEW) - free = to_jsonb(OLD) - free THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a legal hold is only reviewed, and released once' USING ERRCODE = '42501';
END;
$$;
DROP TRIGGER IF EXISTS privacy_legal_holds_stay ON privacy_legal_holds;
CREATE TRIGGER privacy_legal_holds_stay BEFORE UPDATE ON privacy_legal_holds
    FOR EACH ROW EXECUTE FUNCTION privacy_legal_holds_stay();
SELECT universe_merge_exempt_trigger('privacy_legal_holds', 'privacy_legal_holds_stay');

-- An erasure takes out what staff wrote about the person. A hold that lasts
-- stops the erasure before this.
CREATE OR REPLACE FUNCTION privacy_legal_holds_forget_person()
RETURNS TRIGGER
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
BEGIN
    UPDATE privacy_legal_holds
    SET reason = '(erased account)', release_reason = '(erased account)'
    WHERE user_id = NEW.id AND released_at IS NOT NULL;
    RETURN NULL;
END;
$$;
REVOKE EXECUTE ON FUNCTION privacy_legal_holds_forget_person() FROM PUBLIC;
DROP TRIGGER IF EXISTS privacy_legal_holds_forget_person ON users;
CREATE TRIGGER privacy_legal_holds_forget_person
    AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW
    WHEN (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL)
    EXECUTE FUNCTION privacy_legal_holds_forget_person();
