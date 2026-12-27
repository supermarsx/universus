-- Existing published events retain their original schedule and ledger identity.
ALTER TABLE timed_player_events
    ADD COLUMN IF NOT EXISTS enabled BOOLEAN NOT NULL DEFAULT TRUE,
    ADD COLUMN IF NOT EXISTS activation_staff INTEGER[] NOT NULL DEFAULT '{}',
    ADD COLUMN IF NOT EXISTS revision INTEGER NOT NULL DEFAULT 0;
COMMENT ON COLUMN timed_player_events.activation_staff IS
    'Requesters and approvers of activations, excluded with their households from rewards across pause/resume.';
