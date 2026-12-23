-- Migration 262: what players had an assistant do (MCP-011, MCP-020, MCP-022)
--
-- One command of an MCP client runs once, however often it is sent. The row is
-- written before the route runs. It is also the mark by which anti-cheat and
-- the player tell an assistant's actions from the player's own: fleets,
-- messages and listings carry the same command_id, with 'mcp-' before it.
CREATE TABLE IF NOT EXISTS mcp_commands (
    id BIGINT NOT NULL UNIQUE GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    command_id TEXT NOT NULL CHECK (command_id ~ '^[A-Za-z0-9_-]{8,50}$'),
    universe_id BIGINT NOT NULL
        REFERENCES universes (id) ON DELETE CASCADE DEFERRABLE INITIALLY IMMEDIATE,
    call_id BIGINT REFERENCES mcp_calls (id) ON DELETE SET NULL,
    client TEXT CHECK (char_length(client) <= 100),
    tool TEXT NOT NULL CHECK (char_length(tool) BETWEEN 1 AND 100),
    -- The same id with other arguments is refused.
    fingerprint BYTEA NOT NULL CHECK (octet_length(fingerprint) = 32),
    -- Numbers and fixed words; of free text only the length.
    arguments JSONB NOT NULL,
    -- 'unknown': the game did not answer, so it may have happened or not.
    state TEXT NOT NULL DEFAULT 'running' CHECK (state IN ('running', 'done', 'unknown')),
    http_status INTEGER,
    answer JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, command_id),
    CONSTRAINT mcp_commands_answer CHECK ((state = 'done') = (http_status IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_mcp_commands_user ON mcp_commands (user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_mcp_commands_universe ON mcp_commands (universe_id);
CREATE INDEX IF NOT EXISTS idx_mcp_commands_call ON mcp_commands (call_id);

CREATE OR REPLACE FUNCTION mcp_forget_person()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM mcp_commands WHERE user_id = NEW.id;
    DELETE FROM mcp_calls WHERE user_id = NEW.id AND server = 'player';
    DELETE FROM mcp_tokens WHERE user_id = NEW.id;
    RETURN NULL;
END;
$$;
