-- Migration 106: settings carry their visibility, and changes their kind

ALTER TABLE config_parameters
    ADD COLUMN IF NOT EXISTS is_public BOOLEAN NOT NULL DEFAULT FALSE,
    ADD COLUMN IF NOT EXISTS is_secret BOOLEAN NOT NULL DEFAULT FALSE;
COMMENT ON COLUMN config_parameters.is_public IS
    'Shown to players at /meta/balance. Never set it for secrets, security limits or anti-cheat thresholds.';
COMMENT ON COLUMN config_parameters.is_secret IS
    'Can be written, but is never returned and never stored in the history.';

ALTER TABLE config_change_history
    ADD COLUMN IF NOT EXISTS change_kind TEXT NOT NULL DEFAULT 'set';
DO $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM pg_constraint
        WHERE conrelid = 'config_change_history'::regclass
          AND conname = 'config_change_history_kind_valid'
    ) THEN
        ALTER TABLE config_change_history
            ADD CONSTRAINT config_change_history_kind_valid
            CHECK (change_kind IN ('set', 'reset'));
    END IF;
END $$;

UPDATE config_parameters SET is_secret = TRUE
WHERE parameter_key IN (
    'notifications.smtp_password', 'notifications.sendgrid_api_key',
    'notifications.ses_access_key', 'notifications.ses_secret_key',
    'notifications.mailersend_api_key'
);
UPDATE config_change_history AS change
SET old_value = NULL, new_value = NULL
FROM config_parameters AS parameter
WHERE parameter.parameter_id = change.parameter_id AND parameter.is_secret;
