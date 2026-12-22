-- Migration 171: access tokens for MCP clients (MCP-004 to MCP-006)
--
-- The token itself is shown once and never stored. It counts only while the
-- account is as it was when the token was made: a ban, a new password or
-- anything else that ends the sessions raises users.auth_epoch and ends the
-- token with them. A staff token also needs the second factor of that moment.
CREATE TABLE IF NOT EXISTS mcp_tokens (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    universe_id BIGINT NOT NULL
        REFERENCES universes (id) ON DELETE CASCADE DEFERRABLE INITIALLY IMMEDIATE,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    server TEXT NOT NULL CHECK (server IN ('player', 'staff')),
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
    secret_digest BYTEA NOT NULL UNIQUE CHECK (octet_length(secret_digest) = 32),
    scopes TEXT[] NOT NULL CHECK (cardinality(scopes) BETWEEN 1 AND 50),
    auth_epoch_at_issue BIGINT NOT NULL,
    factor_confirmed_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    last_used_at TIMESTAMPTZ,
    -- The name the client gave itself.
    last_client TEXT CHECK (char_length(last_client) <= 100),
    revoked_at TIMESTAMPTZ,
    CONSTRAINT mcp_tokens_life CHECK (
        expires_at > created_at AND expires_at <= created_at + interval '366 days'),
    CONSTRAINT mcp_tokens_staff_factor CHECK (
        server = 'player' OR factor_confirmed_at IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_mcp_tokens_user ON mcp_tokens (user_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_mcp_tokens_universe ON mcp_tokens (universe_id);
