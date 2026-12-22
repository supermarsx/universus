-- Migration 146: messages that players send, and reports in the inbox
--
-- Each side deletes for itself, so the row stays and carries one mark per side.
-- A battle or espionage report is in the inbox as a reference only: its row here
-- has no text, and the report tables decide what the reader may see.

ALTER TABLE messages
    ADD COLUMN IF NOT EXISTS sent_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS command_id VARCHAR(64),
    ADD COLUMN IF NOT EXISTS request_fingerprint BYTEA,
    ADD COLUMN IF NOT EXISTS sender_deleted_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS recipient_deleted_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS espionage_report_id INTEGER
        REFERENCES espionage_reports(id) ON DELETE CASCADE;

UPDATE messages SET sent_at = COALESCE(created_at AT TIME ZONE 'UTC', now()) WHERE sent_at IS NULL;
UPDATE messages SET is_read = FALSE WHERE is_read IS NULL;
UPDATE messages
SET message_type = CASE WHEN from_user_id IS NULL THEN 'system_notification' ELSE 'player_message' END
WHERE message_type IS NULL;
-- The old default, 'player', has been refused by the check since step 20.
ALTER TABLE messages
    ALTER COLUMN sent_at SET DEFAULT now(),
    ALTER COLUMN sent_at SET NOT NULL,
    ALTER COLUMN is_read SET NOT NULL,
    ALTER COLUMN message_type SET DEFAULT 'player_message',
    ALTER COLUMN message_type SET NOT NULL,
    ADD CONSTRAINT messages_sent_by_player_check CHECK (
        command_id IS NULL OR (
            message_type = 'player_message'
            AND request_fingerprint IS NOT NULL
            AND char_length(command_id) > 0
            AND char_length(subject) BETWEEN 1 AND 100
            AND char_length(content) BETWEEN 1 AND 5000
        )
    );

CREATE UNIQUE INDEX IF NOT EXISTS messages_one_per_command
    ON messages (from_user_id, command_id) WHERE command_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_messages_inbox
    ON messages (to_user_id, id DESC) WHERE recipient_deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_messages_outbox
    ON messages (from_user_id, id DESC)
    WHERE sender_deleted_at IS NULL AND message_type = 'player_message';
CREATE INDEX IF NOT EXISTS idx_messages_sent_recently
    ON messages (from_user_id, sent_at DESC) WHERE message_type = 'player_message';
CREATE INDEX IF NOT EXISTS idx_messages_sent_at ON messages (sent_at);
CREATE INDEX IF NOT EXISTS idx_messages_combat_report
    ON messages (combat_report_id) WHERE combat_report_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_messages_espionage_report
    ON messages (espionage_report_id) WHERE espionage_report_id IS NOT NULL;

-- A report and its place in the inbox are stored together or not at all.
CREATE OR REPLACE FUNCTION messages_add_combat_report()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO messages (to_user_id, subject, content, message_type, combat_report_id)
    SELECT DISTINCT reader.id, '', '', 'combat_report', NEW.id
    FROM (VALUES (NEW.attacker_id), (NEW.defender_id)) AS reader (id)
    WHERE reader.id IS NOT NULL;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS combat_reports_to_inbox ON combat_reports;
CREATE TRIGGER combat_reports_to_inbox
AFTER INSERT ON combat_reports
FOR EACH ROW EXECUTE FUNCTION messages_add_combat_report();

-- Only the spy. The target is told by a notification, not by this report.
CREATE OR REPLACE FUNCTION messages_add_espionage_report()
RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO messages (to_user_id, subject, content, message_type, espionage_report_id)
    VALUES (NEW.spy_id, '', '', 'espionage_report', NEW.id);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS espionage_reports_to_inbox ON espionage_reports;
CREATE TRIGGER espionage_reports_to_inbox
AFTER INSERT ON espionage_reports
FOR EACH ROW EXECUTE FUNCTION messages_add_espionage_report();

-- Earlier reports, as already read. Not for erased accounts.
INSERT INTO messages
    (to_user_id, subject, content, message_type, combat_report_id, is_read, created_at, sent_at)
SELECT DISTINCT reader.id, '', '', 'combat_report', report.id, TRUE,
       report.fought_at AT TIME ZONE 'UTC', report.fought_at
FROM combat_reports AS report
CROSS JOIN LATERAL (VALUES (report.attacker_id), (report.defender_id)) AS side (id)
JOIN users AS reader ON reader.id = side.id AND reader.privacy_erased_at IS NULL
WHERE NOT EXISTS (
    SELECT 1 FROM messages AS present
    WHERE present.combat_report_id = report.id AND present.to_user_id = reader.id
)
ORDER BY report.fought_at, report.id;
INSERT INTO messages
    (to_user_id, subject, content, message_type, espionage_report_id, is_read, created_at, sent_at)
SELECT report.spy_id, '', '', 'espionage_report', report.id, TRUE,
       report.created_at AT TIME ZONE 'UTC', report.created_at
FROM espionage_reports AS report
JOIN users AS reader ON reader.id = report.spy_id AND reader.privacy_erased_at IS NULL
WHERE NOT EXISTS (
    SELECT 1 FROM messages AS present WHERE present.espionage_report_id = report.id
)
ORDER BY report.created_at, report.id;

INSERT INTO config_parameters
    (category_id, parameter_key, parameter_name, description, data_type,
     current_value, default_value, min_value, max_value, validation_rules, is_public)
SELECT category_id, 'messages.per_minute', 'Messages per Minute',
       'Private messages one player may send in 60 seconds', 'number',
       '10', '10', 1, 1000, '{"integer": true}'::jsonb, TRUE
FROM config_categories WHERE category_name = 'moderation'
ON CONFLICT (parameter_key) DO NOTHING;
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM config_parameters WHERE parameter_key = 'messages.per_minute'
    ) THEN
        RAISE EXCEPTION 'the setting category moderation is missing';
    END IF;
END $$;
