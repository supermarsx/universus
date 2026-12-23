-- The second that a moment is in, as a number.
--
-- A cast rounds: half a second before noon would be noon already. A program that
-- compares such a number with another moment then finds something that is still
-- to come in the past, or the other way round. How long somebody still waits is
-- seconds_left() of step 255, which counts the second that has begun.
CREATE OR REPLACE FUNCTION unix_seconds(moment TIMESTAMPTZ)
RETURNS BIGINT
LANGUAGE sql
IMMUTABLE
STRICT
PARALLEL SAFE
AS $$
    SELECT FLOOR(EXTRACT(EPOCH FROM moment))::BIGINT
$$;

-- Takes the passwords of the old mail settings out of the history of settings.
-- Step 275 took the services the right to change that history, so this function
-- does it with the rights of the owner: these settings only, and only emptied.
CREATE OR REPLACE FUNCTION erase_old_mail_secret_history()
RETURNS BIGINT
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    emptied BIGINT;
BEGIN
    UPDATE config_change_history SET old_value = NULL, new_value = NULL
    WHERE (COALESCE(old_value, '') <> '' OR COALESCE(new_value, '') <> '')
      AND parameter_id IN (
          SELECT parameter_id FROM config_parameters
          WHERE retired_at IS NOT NULL AND parameter_key LIKE 'notifications.%'
            AND (is_secret OR parameter_key = 'notifications.smtp_username'));
    GET DIAGNOSTICS emptied = ROW_COUNT;
    RETURN emptied;
END;
$$;
REVOKE EXECUTE ON FUNCTION erase_old_mail_secret_history() FROM PUBLIC;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        GRANT EXECUTE ON FUNCTION erase_old_mail_secret_history() TO universus_app;
    END IF;
END $$;

-- What became of a staff request at the gateway or the bot API (ADM-014). The
-- request is on record before it begins; its outcome is an entry of its own,
-- because entries never change. A request without one is unclear: the service
-- stopped in between.
ALTER TABLE staff_audit_log
    ADD COLUMN IF NOT EXISTS request_id BIGINT;
COMMENT ON COLUMN staff_audit_log.request_id IS
    'On the outcome of a request: the entry with result "requested" that it ends.';
CREATE UNIQUE INDEX IF NOT EXISTS idx_staff_audit_log_request
    ON staff_audit_log (request_id) WHERE request_id IS NOT NULL;

ALTER TABLE staff_audit_log DROP CONSTRAINT IF EXISTS staff_audit_log_result_check;
ALTER TABLE staff_audit_log ADD CONSTRAINT staff_audit_log_result_check
    CHECK (result IN ('requested', 'done', 'refused', 'failed'));
ALTER TABLE staff_audit_log DROP CONSTRAINT IF EXISTS staff_audit_log_refusal;
ALTER TABLE staff_audit_log ADD CONSTRAINT staff_audit_log_refusal
    CHECK ((result IN ('refused', 'failed')) = (refusal IS NOT NULL));
ALTER TABLE staff_audit_log DROP CONSTRAINT IF EXISTS staff_audit_log_outcome;
ALTER TABLE staff_audit_log ADD CONSTRAINT staff_audit_log_outcome
    CHECK (request_id IS NULL OR (result <> 'requested' AND request_id < id));
