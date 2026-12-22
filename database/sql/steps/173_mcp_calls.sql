-- Migration 173: record of MCP calls (MCP-020)
--
-- A row is written before the tool runs and completed afterwards, so a call
-- that cannot be recorded does not run. Arguments hold numbers and fixed words;
-- of free text only the length. Player calls are on the shard of the player,
-- staff calls on the first one.
CREATE TABLE IF NOT EXISTS mcp_calls (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    server TEXT NOT NULL CHECK (server IN ('player', 'staff')),
    universe_id BIGINT NOT NULL
        REFERENCES universes (id) ON DELETE CASCADE DEFERRABLE INITIALLY IMMEDIATE,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    token_id BIGINT REFERENCES mcp_tokens (id) ON DELETE SET NULL,
    client TEXT CHECK (char_length(client) <= 100),
    tool TEXT NOT NULL CHECK (char_length(tool) BETWEEN 1 AND 100),
    arguments JSONB NOT NULL,
    decision TEXT NOT NULL CHECK (decision IN ('allow', 'deny', 'needs_approval')),
    -- Why, for example the word rule, no_rule, scope or permission.
    reason TEXT NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 60),
    rule_id TEXT,
    policy_version BIGINT,
    -- NULL while the call runs, or if the service ended before it did.
    result TEXT CHECK (result IN ('done', 'refused', 'failed')),
    http_status INTEGER,
    duration_ms INTEGER
);
CREATE INDEX IF NOT EXISTS idx_mcp_calls_time ON mcp_calls (occurred_at);
CREATE INDEX IF NOT EXISTS idx_mcp_calls_user ON mcp_calls (user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_mcp_calls_token ON mcp_calls (token_id);
CREATE INDEX IF NOT EXISTS idx_mcp_calls_universe ON mcp_calls (universe_id);

-- An erased account keeps no tokens, and no record of how it played. What it did
-- as staff stays, like the staff audit log, under the account number.
CREATE OR REPLACE FUNCTION mcp_forget_person()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM mcp_calls WHERE user_id = NEW.id AND server = 'player';
    DELETE FROM mcp_tokens WHERE user_id = NEW.id;
    RETURN NULL;
END;
$$;
DROP TRIGGER IF EXISTS mcp_forget_person ON users;
CREATE TRIGGER mcp_forget_person
    AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW
    WHEN (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL)
    EXECUTE FUNCTION mcp_forget_person();
