-- Migration 172: versions of the MCP policy (MCP-013 to MCP-015)
--
-- The newest version is in force. A version is never changed: going back to an
-- old one adds a copy of it. The services read the document of the database
-- that the admin API uses.
CREATE TABLE IF NOT EXISTS mcp_policy_versions (
    version BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    document JSONB NOT NULL CHECK (jsonb_typeof(document) = 'object'),
    reason TEXT NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    -- NULL for the first version and after the account is gone.
    created_by INTEGER REFERENCES users (id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    restored_from BIGINT REFERENCES mcp_policy_versions (version)
);

CREATE OR REPLACE FUNCTION mcp_policy_versions_stay()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF TG_OP = 'UPDATE' AND NEW.created_by IS NULL
       AND to_jsonb(NEW) - 'created_by' = to_jsonb(OLD) - 'created_by' THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a version of the MCP policy is never changed' USING ERRCODE = '42501';
END;
$$;
DROP TRIGGER IF EXISTS mcp_policy_versions_stay ON mcp_policy_versions;
CREATE TRIGGER mcp_policy_versions_stay
    BEFORE UPDATE OR DELETE ON mcp_policy_versions
    FOR EACH ROW EXECUTE FUNCTION mcp_policy_versions_stay();

-- Players may read their own game. Staff tools stay off until a superadmin
-- turns the staff server on. Tools that change something have other names and
-- are therefore denied until a rule allows them.
INSERT INTO mcp_policy_versions (document, reason)
SELECT '{
    "format": 1,
    "servers": {"player": true, "staff": false},
    "rules": [
        {
            "id": "players-read",
            "description": "Players read what the site shows them",
            "enabled": true,
            "effect": "allow",
            "servers": ["player"],
            "tools": ["get_*", "list_*", "search_*", "read_message"],
            "rates": [{"calls": 120, "seconds": 60, "per": "person"}]
        },
        {
            "id": "staff-read",
            "description": "Staff read what their roles show them",
            "enabled": true,
            "effect": "allow",
            "servers": ["staff"],
            "tools": ["get_*", "list_*", "search_*"],
            "rates": [{"calls": 120, "seconds": 60, "per": "person"}]
        }
    ]
}'::JSONB, 'First version'
WHERE NOT EXISTS (SELECT 1 FROM mcp_policy_versions);
