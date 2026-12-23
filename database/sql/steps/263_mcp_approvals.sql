-- Migration 263: staff tools that wait for a second person (MCP-011)
--
-- A call that needs approval is kept here and does nothing. Another member of
-- staff looks at it on the admin site and approves it within 15 minutes; the
-- change, its audit entry and the new status are one transaction. Only in the
-- database that the admin API works on.
CREATE TABLE IF NOT EXISTS mcp_approvals (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    -- Where the change takes effect. NULL: in no universe in particular.
    universe_id BIGINT REFERENCES universes (id) ON DELETE CASCADE DEFERRABLE INITIALLY IMMEDIATE,
    -- Who asked, with which token and from where.
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    token_id BIGINT REFERENCES mcp_tokens (id) ON DELETE SET NULL,
    client TEXT CHECK (char_length(client) <= 100),
    client_address TEXT,
    tool TEXT NOT NULL CHECK (char_length(tool) BETWEEN 1 AND 100),
    permission TEXT NOT NULL,
    command_id TEXT NOT NULL CHECK (command_id ~ '^[A-Za-z0-9_-]{8,50}$'),
    arguments JSONB NOT NULL CHECK (jsonb_typeof(arguments) = 'object'),
    status TEXT NOT NULL DEFAULT 'waiting'
        CHECK (status IN ('waiting', 'done', 'failed', 'refused', 'stopped')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL DEFAULT now() + INTERVAL '15 minutes',
    -- Who approved or refused it. NULL also if it stopped by itself.
    decided_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    decided_at TIMESTAMPTZ,
    decision_reason TEXT CHECK (char_length(decision_reason) <= 500),
    -- Why it failed or stopped, and what the change answered.
    outcome TEXT CHECK (char_length(outcome) <= 100),
    answer JSONB,
    UNIQUE (user_id, command_id),
    CONSTRAINT mcp_approvals_decided CHECK ((status = 'waiting') = (decided_at IS NULL)),
    CONSTRAINT mcp_approvals_second_person CHECK (decided_by IS DISTINCT FROM user_id),
    CONSTRAINT mcp_approvals_short CHECK (expires_at <= created_at + INTERVAL '15 minutes')
);
CREATE INDEX IF NOT EXISTS idx_mcp_approvals_waiting
    ON mcp_approvals (expires_at) WHERE status = 'waiting';
CREATE INDEX IF NOT EXISTS idx_mcp_approvals_universe ON mcp_approvals (universe_id);
CREATE INDEX IF NOT EXISTS idx_mcp_approvals_token ON mcp_approvals (token_id);
CREATE INDEX IF NOT EXISTS idx_mcp_approvals_decided_by ON mcp_approvals (decided_by);

-- What is decided stays as it is, except that an erased account is let go of.
CREATE OR REPLACE FUNCTION mcp_approvals_stay()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF to_jsonb(NEW) - ARRAY['token_id', 'decided_by', 'universe_id']
       = to_jsonb(OLD) - ARRAY['token_id', 'decided_by', 'universe_id'] THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'this request has been decided' USING ERRCODE = '42501';
END;
$$;
DROP TRIGGER IF EXISTS mcp_approvals_stay ON mcp_approvals;
CREATE TRIGGER mcp_approvals_stay
    BEFORE UPDATE OF status, arguments, tool, command_id, user_id, decided_at, outcome, answer
    ON mcp_approvals
    FOR EACH ROW WHEN (OLD.status <> 'waiting') EXECUTE FUNCTION mcp_approvals_stay();

ALTER TABLE mcp_calls ADD COLUMN IF NOT EXISTS approval_id BIGINT
    REFERENCES mcp_approvals (id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_mcp_calls_approval
    ON mcp_calls (approval_id) WHERE approval_id IS NOT NULL;
ALTER TABLE mcp_calls DROP CONSTRAINT IF EXISTS mcp_calls_result_check;
ALTER TABLE mcp_calls ADD CONSTRAINT mcp_calls_result_check
    CHECK (result IN ('done', 'refused', 'failed', 'waiting'));

INSERT INTO permissions (name, description) VALUES
    ('mcp:approve', 'Approve what an AI assistant of another staff member asks for')
ON CONFLICT (name) DO NOTHING;
