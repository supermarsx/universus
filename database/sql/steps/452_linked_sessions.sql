-- A character may return only through the exact primary session consumed
-- when entering linked play. Older sessions have no such proof. Never infer
-- the root from a matching user or a different login on the same device.
ALTER TABLE auth_sessions ADD COLUMN IF NOT EXISTS season_root_sid TEXT;
ALTER TABLE auth_sessions DROP CONSTRAINT IF EXISTS season_session_root;
ALTER TABLE auth_sessions ADD CONSTRAINT season_session_root CHECK (
    season_root_sid IS NULL OR (season_owner_id IS NOT NULL AND season_root_sid <> session_id)
);

-- A switch rotates the session id but keeps its refresh-token lineage.
-- Replaying an older credential must revoke the current session too. There
-- can still be only one unrevoked session in a family, including at handoff.
DROP INDEX IF EXISTS idx_auth_sessions_family_id;
CREATE UNIQUE INDEX idx_auth_sessions_family_id
    ON auth_sessions (family_id) WHERE revoked_at IS NULL;
