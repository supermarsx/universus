-- What an assistant of the staff changes on another shard than that of the person
-- who asked (MCP-011, SHD-015).
--
-- The request and the token are on the shard of that person, and the change is
-- made on another one, so they are not one transaction:
--
--   1. Approving writes "running" here, with a new number for the change.
--   2. The change and a receipt with that number are one transaction there.
--   3. The request becomes what the receipt says.
--
-- After a crash between two of them the admin API goes on. If the change is not to
-- happen any more, it first leaves a receipt that says so: from then on a late
-- transaction with that number is refused. A request is never closed without a
-- receipt. Where both are on one shard, all is one transaction as before.

ALTER TABLE mcp_approvals
    -- Random, because two shards can have a request with the same number.
    ADD COLUMN IF NOT EXISTS change_id UUID,
    ADD COLUMN IF NOT EXISTS target_shard_id TEXT CHECK (char_length(target_shard_id) <= 100),
    -- Where the account of the person who approved is.
    ADD COLUMN IF NOT EXISTS approver_universe_id BIGINT,
    -- The sign-in proof the approval was given with. That session must still be
    -- open when the change is made.
    ADD COLUMN IF NOT EXISTS approver_proof_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS finished_at TIMESTAMPTZ;

ALTER TABLE mcp_approvals DROP CONSTRAINT IF EXISTS mcp_approvals_status_check;
ALTER TABLE mcp_approvals ADD CONSTRAINT mcp_approvals_status_check
    CHECK (status IN ('waiting', 'running', 'done', 'failed', 'refused', 'stopped'));
ALTER TABLE mcp_approvals DROP CONSTRAINT IF EXISTS mcp_approvals_running;
ALTER TABLE mcp_approvals ADD CONSTRAINT mcp_approvals_running
    CHECK (status <> 'running'
           OR (change_id IS NOT NULL AND target_shard_id IS NOT NULL
               AND approver_universe_id IS NOT NULL AND approver_proof_at IS NOT NULL));
CREATE UNIQUE INDEX IF NOT EXISTS idx_mcp_approvals_change
    ON mcp_approvals (change_id) WHERE change_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_mcp_approvals_running
    ON mcp_approvals (decided_at) WHERE status = 'running';

-- As in step 279, with the way over "running". While it runs, only the place can
-- change, because the player moved to another shard; the change then gets a new
-- number.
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
    IF OLD.status = 'waiting' AND NEW.status = 'running' THEN
        free := free || ARRAY['status', 'decided_by', 'decided_at', 'change_id',
                              'target_shard_id', 'approver_universe_id', 'approver_proof_at'];
    ELSIF OLD.status = 'waiting' AND NEW.status <> 'waiting' THEN
        free := free || ARRAY['status', 'decided_by', 'decided_at', 'decision_reason',
                              'outcome', 'answer'];
    ELSIF OLD.status = 'running' AND NEW.status = 'running' THEN
        IF NEW.change_id <> OLD.change_id THEN
            free := free || ARRAY['change_id', 'target_shard_id'];
        END IF;
    ELSIF OLD.status = 'running' AND NEW.status IN ('done', 'failed', 'stopped') THEN
        free := free || ARRAY['status', 'outcome', 'answer', 'finished_at'];
    END IF;
    IF to_jsonb(NEW) - free = to_jsonb(OLD) - free THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a request of an assistant is only decided, once' USING ERRCODE = '42501';
END;
$$;

-- On the shard of the change. Written once, in the transaction of the change, or
-- when it is certain that there will be none.
CREATE TABLE IF NOT EXISTS mcp_change_receipts (
    change_id UUID PRIMARY KEY,
    -- Where the request was when the change began. For people who look into it;
    -- the number above is what counts.
    home_shard_id TEXT NOT NULL,
    approval_id BIGINT NOT NULL,
    requested_by INTEGER NOT NULL,
    approved_by INTEGER,
    tool TEXT NOT NULL,
    done BOOLEAN NOT NULL,
    -- Why it was not done, and what the change answered.
    outcome TEXT CHECK (char_length(outcome) <= 100),
    answer JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    CONSTRAINT mcp_change_receipts_outcome CHECK (done = (outcome IS NULL))
);
CREATE INDEX IF NOT EXISTS idx_mcp_change_receipts_time ON mcp_change_receipts (created_at);

-- A receipt stays where the change was made: the request names that shard.
INSERT INTO universe_move_exceptions (table_name, kind) VALUES ('mcp_change_receipts', 'shard')
ON CONFLICT (table_name) DO NOTHING;

-- As in step 279, with the receipts. A change that is still running keeps its
-- request.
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
            WHERE created_at < retention_cutoff('staff_audit') AND status <> 'running'
            ORDER BY created_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    WHEN 'mcp_change_receipts' THEN
        DELETE FROM mcp_change_receipts WHERE change_id = ANY (ARRAY(
            SELECT change_id FROM mcp_change_receipts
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

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        GRANT SELECT, INSERT ON mcp_change_receipts TO universus_app;
        REVOKE UPDATE, DELETE ON mcp_change_receipts FROM universus_app;
    END IF;
END $$;
