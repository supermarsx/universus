-- Migration 108: notification channels, mandatory types and further types.
--
-- The tables of step 06 are authoritative. Older binaries tried to create
-- their own versions at runtime; on this schema that only left a second copy
-- of idx_notifications_user behind.

DROP INDEX IF EXISTS idx_notifications_user_created;

ALTER TABLE notification_types
    ADD COLUMN IF NOT EXISTS is_mandatory BOOLEAN NOT NULL DEFAULT FALSE;
COMMENT ON COLUMN notification_types.is_mandatory IS
    'Security and privacy notices: always stored, whatever the player prefers';

-- Every channel except the in-game list starts off (NOT-005, DLV-006).
ALTER TABLE notification_preferences
    ADD COLUMN IF NOT EXISTS email_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS sms_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    ALTER COLUMN sound_enabled SET DEFAULT FALSE,
    ALTER COLUMN desktop_enabled SET DEFAULT FALSE;

INSERT INTO notification_types
    (type_name, category, description, default_priority, icon, is_mandatory)
VALUES
    ('espionage_report', 'combat', 'Espionage report available', 2, 'report', FALSE),
    ('espionage_detected', 'combat', 'Foreign probes were detected', 3, 'alert', FALSE),
    ('shipyard_complete', 'resource', 'Ships or defences completed', 1, 'building', FALSE),
    ('security_notice', 'system', 'Password, sign-in method or ban', 5, 'alert', TRUE),
    ('privacy_notice', 'system', 'Progress of a privacy request', 4, 'alert', TRUE)
ON CONFLICT (type_name) DO UPDATE SET is_mandatory = EXCLUDED.is_mandatory;
