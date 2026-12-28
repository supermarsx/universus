-- Public text shown when choosing a universe. Kept apart from notices
-- and signup policy so editing a description never changes admission.
ALTER TABLE universes ADD COLUMN IF NOT EXISTS description TEXT NOT NULL DEFAULT ''
    CHECK (char_length(description) <= 1000);

ALTER TABLE universe_changes DROP CONSTRAINT IF EXISTS universe_changes_action_check;
ALTER TABLE universe_changes ADD CONSTRAINT universe_changes_action_check CHECK (action IN (
    'created', 'seed', 'speed', 'registration', 'announcement', 'state', 'merged',
    'merge_announced', 'merge_started', 'merge_cancelled',
    'access', 'invitation_issued', 'invitation_revoked', 'renamed', 'season', 'description'
));
