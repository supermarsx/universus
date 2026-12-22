-- Migration 236: the right to use the staff MCP server with tokens of one's own
--
-- Superadmin holds '*' and thereby this one too. No other default role gets it:
-- a role that has it is made and granted by hand. Losing it ends the tokens at
-- their next call.
INSERT INTO permissions (name, description) VALUES
    ('mcp:use', 'Connect an AI assistant to the administration with tokens of one''s own')
ON CONFLICT (name) DO NOTHING;
