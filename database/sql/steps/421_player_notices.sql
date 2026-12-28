-- Separate from the public announcement and its public history.
ALTER TABLE universes ADD COLUMN IF NOT EXISTS player_notices JSONB NOT NULL DEFAULT '[]'
    CHECK (jsonb_typeof(player_notices) = 'array' AND jsonb_array_length(player_notices) <= 20);
CREATE SEQUENCE IF NOT EXISTS universe_notice_id_seq;
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        GRANT USAGE ON SEQUENCE universe_notice_id_seq TO universus_app;
    END IF;
END $$;

ALTER TABLE universe_changes DROP CONSTRAINT IF EXISTS universe_changes_action_check;
ALTER TABLE universe_changes ADD CONSTRAINT universe_changes_action_check CHECK (action IN (
    'created', 'seed', 'speed', 'registration', 'announcement', 'state', 'merged',
    'merge_announced', 'merge_started', 'merge_cancelled',
    'access', 'invitation_issued', 'invitation_revoked', 'renamed', 'season', 'description', 'publish', 'withdraw'
));
