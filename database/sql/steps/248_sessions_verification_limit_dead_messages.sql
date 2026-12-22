-- What a player needs to recognise a session (IDN-015): the device is in
-- device_label, for example "Firefox on Windows", and this is the network of the
-- last sign-in or renewal, /24 or /48. The whole address is never stored. Both
-- go with the row.
ALTER TABLE auth_sessions ADD COLUMN IF NOT EXISTS client_network TEXT
    CHECK (char_length(client_network) BETWEEN 1 AND 43);
COMMENT ON COLUMN auth_sessions.client_network IS
    'Coarse client address (/24 or /48) for the session list of the player.';

-- Open connections look again when the time to verify the address changes
-- (IDN-005). When it runs out they notice by themselves, and a verified address
-- ends no connection.
DROP TRIGGER IF EXISTS live_verification_changed ON users;
CREATE TRIGGER live_verification_changed AFTER UPDATE OF email_verified, verification_due_at ON users
FOR EACH ROW WHEN (
    NOT NEW.email_verified
    AND (OLD.email_verified OR OLD.verification_due_at IS DISTINCT FROM NEW.verification_due_at)
) EXECUTE FUNCTION live_row_changed('session.check', 'id', 'universeId', 'universe_id');

-- The list of failed messages for staff (DLV-009).
CREATE INDEX IF NOT EXISTS idx_communication_outbox_dead ON communication_outbox (id DESC)
    WHERE state = 'dead';
