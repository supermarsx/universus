-- Migration 237: MCP clients that ask a player for access (MCP-001, OAuth)
--
-- A connection is a token of step 171 that a client got from the player's
-- consent instead of by hand. Bans, a new password, revocation and the limits
-- on tokens therefore count for it as for the others.

-- Clients that registered themselves. Only in the database that all shards
-- share. Anybody can add one, so a row says nothing about who is behind it.
-- It ends a day after it was made, or 90 days after a player last agreed.
CREATE TABLE IF NOT EXISTS mcp_clients (
    client_id TEXT PRIMARY KEY CHECK (char_length(client_id) BETWEEN 20 AND 100),
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 60),
    redirect_uris TEXT[] NOT NULL CHECK (cardinality(redirect_uris) BETWEEN 1 AND 10),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_mcp_clients_end ON mcp_clients (expires_at);

-- mcp_tokens.expires_at is the end of the connection, its secret_digest the
-- newest access token. Each access token is short-lived and replaces the last.
CREATE TABLE IF NOT EXISTS mcp_connections (
    token_id BIGINT PRIMARY KEY REFERENCES mcp_tokens (id) ON DELETE CASCADE,
    -- An address, or the id of a client that registered itself.
    client_id TEXT NOT NULL CHECK (char_length(client_id) BETWEEN 1 AND 2000),
    redirect_uri TEXT NOT NULL CHECK (char_length(redirect_uri) BETWEEN 1 AND 2000),
    -- The MCP address the player agreed to.
    resource TEXT NOT NULL CHECK (char_length(resource) BETWEEN 1 AND 2000),
    code_digest BYTEA NOT NULL UNIQUE CHECK (octet_length(code_digest) = 32),
    code_challenge TEXT NOT NULL CHECK (char_length(code_challenge) = 43),
    code_expires_at TIMESTAMPTZ NOT NULL,
    -- Until then the client has nothing yet.
    code_used_at TIMESTAMPTZ,
    access_expires_at TIMESTAMPTZ,
    CONSTRAINT mcp_connections_access CHECK (
        (code_used_at IS NULL) = (access_expires_at IS NULL))
);

-- Used ones stay until they would have ended, to notice one that comes twice.
CREATE TABLE IF NOT EXISTS mcp_refresh_tokens (
    secret_digest BYTEA PRIMARY KEY CHECK (octet_length(secret_digest) = 32),
    token_id BIGINT NOT NULL REFERENCES mcp_connections (token_id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    used_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS idx_mcp_refresh_tokens_connection ON mcp_refresh_tokens (token_id);
