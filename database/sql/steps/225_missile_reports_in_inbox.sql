-- Migration 225: missile reports in the inbox (MSG-003)
--
-- As in step 146 for battles: a reference without text, stored together with the
-- report. The missile report itself decides what its reader may see.

ALTER TABLE messages
    ADD COLUMN IF NOT EXISTS missile_attack_id INTEGER
        REFERENCES missile_attacks(id) ON DELETE CASCADE,
    DROP CONSTRAINT IF EXISTS messages_message_type_check,
    ADD CONSTRAINT messages_message_type_check CHECK (message_type IN (
        'player_message', 'combat_report', 'espionage_report', 'missile_report',
        'system_notification', 'alliance_message', 'alliance_circular'
    ));
-- One row for each reader, however often an impact is processed.
CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_missile_attack
    ON messages (missile_attack_id, to_user_id) WHERE missile_attack_id IS NOT NULL;

-- Who has a report: the attacker of every impact, and the defender if the
-- missiles met the planet.
CREATE OR REPLACE FUNCTION missile_report_readers(p_attack missile_attacks)
RETURNS SETOF INTEGER LANGUAGE SQL IMMUTABLE AS $$
    SELECT p_attack.attacker_id WHERE p_attack.status = 'resolved'
    UNION
    SELECT p_attack.defender_id
    WHERE p_attack.status = 'resolved' AND p_attack.outcome IN ('hit', 'intercepted')
$$;

CREATE OR REPLACE FUNCTION messages_add_missile_report()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO messages (to_user_id, subject, content, message_type, missile_attack_id)
    SELECT reader, '', '', 'missile_report', NEW.id
    FROM missile_report_readers(NEW) AS reader
    ORDER BY reader
    ON CONFLICT DO NOTHING;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS missile_attacks_to_inbox ON missile_attacks;
CREATE TRIGGER missile_attacks_to_inbox
AFTER UPDATE OF status ON missile_attacks
FOR EACH ROW
WHEN (OLD.status = 'in_flight' AND NEW.status = 'resolved')
EXECUTE FUNCTION messages_add_missile_report();

-- Earlier reports, as already read. Not for erased accounts.
INSERT INTO messages
    (to_user_id, subject, content, message_type, missile_attack_id, is_read, created_at, sent_at)
SELECT reader.id, '', '', 'missile_report', attack.id, TRUE,
       attack.resolved_at AT TIME ZONE 'UTC', attack.resolved_at
FROM missile_attacks AS attack
CROSS JOIN LATERAL missile_report_readers(attack) AS side (id)
JOIN users AS reader ON reader.id = side.id AND reader.privacy_erased_at IS NULL
ORDER BY attack.resolved_at, attack.id, reader.id
ON CONFLICT DO NOTHING;
