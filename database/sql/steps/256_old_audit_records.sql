-- What step 275 takes from the services, and the retention and erasure of steps
-- 254 and 268 still have to do (RET-001, PRV-009). A service cannot change or
-- delete these records itself. It can only ask for what is written here.

-- Old records of the logs that services may not delete from. The table is one of
-- four, the period is that of its category, and a legal hold keeps the rows of
-- an account. The same conditions are in
-- crates/platform-db/src/privacy/inventory_tables.rs.
CREATE OR REPLACE FUNCTION retention_forget_records(p_table TEXT, p_limit INTEGER)
RETURNS BIGINT
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    removed BIGINT;
BEGIN
    CASE p_table
    WHEN 'security_audit_logs' THEN
        DELETE FROM security_audit_logs WHERE id = ANY (ARRAY(
            SELECT id FROM security_audit_logs AS entry
            WHERE created_at < retention_cutoff('security')
              AND NOT EXISTS (SELECT 1 FROM privacy_held_accounts AS held
                              WHERE held.user_id = entry.user_id)
            ORDER BY created_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    WHEN 'admin_audit_log' THEN
        DELETE FROM admin_audit_log WHERE id = ANY (ARRAY(
            SELECT id FROM admin_audit_log AS entry
            WHERE created_at < retention_cutoff('staff_audit')
              AND NOT EXISTS (SELECT 1 FROM privacy_held_accounts AS held
                              WHERE held.user_id = entry.user_id)
            ORDER BY created_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    WHEN 'admin_audit_logs' THEN
        DELETE FROM admin_audit_logs WHERE id = ANY (ARRAY(
            SELECT id FROM admin_audit_logs AS entry
            WHERE timestamp < retention_cutoff('staff_audit')
              AND NOT EXISTS (
                  SELECT 1 FROM privacy_held_accounts AS held
                  WHERE held.user_id IN (entry.admin_id, entry.admin_user_id)
                     OR (held.user_id = entry.target_id AND audit_target_is_account(entry.target_type)))
            ORDER BY timestamp LIMIT p_limit FOR UPDATE SKIP LOCKED));
    WHEN 'config_change_history' THEN
        -- The change stays, who made it goes.
        UPDATE config_change_history SET changed_by = NULL, rolled_back_by = NULL
        WHERE change_id = ANY (ARRAY(
            SELECT change_id FROM config_change_history
            WHERE applied_at < retention_cutoff('staff_audit')
              AND (changed_by IS NOT NULL OR rolled_back_by IS NOT NULL)
            ORDER BY applied_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    ELSE
        RAISE EXCEPTION 'no old records are deleted from this table' USING ERRCODE = '22023';
    END CASE;
    GET DIAGNOSTICS removed = ROW_COUNT;
    RETURN removed;
END;
$$;

-- Older versions wrote the same kind of target in several ways.
CREATE OR REPLACE FUNCTION audit_target_is_account(p_target_type TEXT)
RETURNS BOOLEAN
LANGUAGE SQL
IMMUTABLE
AS $$
    SELECT lower(COALESCE(p_target_type, '')) IN (
        'user', 'users', 'account', 'user_account', 'user-account', 'user account', 'account_user')
$$;

REVOKE EXECUTE ON FUNCTION retention_forget_records(TEXT, INTEGER) FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        GRANT EXECUTE ON FUNCTION retention_forget_records(TEXT, INTEGER) TO universus_app;
    END IF;
END $$;

-- An erasure takes the person out of the staff logs of older versions, at the
-- moment in which the account is emptied and for that account only.
CREATE OR REPLACE FUNCTION old_audit_forget_person()
RETURNS TRIGGER
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
BEGIN
    DELETE FROM admin_audit_log WHERE user_id = NEW.id;
    UPDATE admin_audit_logs
    SET target_identifier = NULL, action_details = NULL, before_state = NULL,
        after_state = NULL, old_values = NULL, new_values = NULL, details = NULL,
        error_message = NULL
    WHERE target_id = NEW.id AND audit_target_is_account(target_type);
    UPDATE admin_audit_logs
    SET admin_username = 'deleted', ip_address = NULL, user_agent = NULL,
        action_details = NULL, details = NULL, before_state = NULL, after_state = NULL,
        old_values = NULL, new_values = NULL, error_message = NULL,
        target_identifier = NULL
    WHERE NEW.id IN (admin_id, admin_user_id);
    RETURN NULL;
END;
$$;
REVOKE EXECUTE ON FUNCTION old_audit_forget_person() FROM PUBLIC;
DROP TRIGGER IF EXISTS old_audit_forget_person ON users;
CREATE TRIGGER old_audit_forget_person
    AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW
    WHEN (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL)
    EXECUTE FUNCTION old_audit_forget_person();
