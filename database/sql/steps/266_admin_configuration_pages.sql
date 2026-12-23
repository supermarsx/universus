-- Migration 266: what the configuration, platform and access pages of the admin
-- site need (ADM-001, RBA-010, DLV-010, NOT-004)

-- Which transaction made a change. A page remembers a snapshot of when it was
-- read; a change that this snapshot does not contain came later. Older entries
-- have none. The column is added before its default, so nothing is rewritten.
ALTER TABLE staff_audit_log ADD COLUMN IF NOT EXISTS transaction_id xid8;
ALTER TABLE staff_audit_log ALTER COLUMN transaction_id SET DEFAULT pg_current_xact_id();
COMMENT ON COLUMN staff_audit_log.transaction_id IS
    'Finds changes made after a page was read. Means nothing after a restore into another server.';

-- Game notices by email, for everyone. Messages about the account and receipts
-- cannot be switched off.
CREATE TABLE IF NOT EXISTS communication_email_settings (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    notices_enabled BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO communication_email_settings (singleton) VALUES (TRUE) ON CONFLICT DO NOTHING;

CREATE OR REPLACE FUNCTION communication_channel_enabled(
    wanted_universe BIGINT, wanted_channel TEXT, wanted_category TEXT
) RETURNS BOOLEAN
LANGUAGE SQL STABLE AS $$
    SELECT (wanted_channel = 'email' AND wanted_category = 'security')
        OR (COALESCE((SELECT enabled FROM communication_channel_policies
                      WHERE universe_id = wanted_universe AND channel = wanted_channel
                        AND category = wanted_category), TRUE)
            AND CASE
                WHEN wanted_channel <> 'email'
                THEN COALESCE((SELECT enabled FROM communication_sms_settings), FALSE)
                WHEN wanted_category = 'gameplay_digest'
                THEN COALESCE((SELECT notices_enabled FROM communication_email_settings), TRUE)
                ELSE TRUE END)
$$;

-- Whether a kind of notice may leave the game by email. outbound_category says
-- whether it may leave at all, sms_allowed whether by SMS.
ALTER TABLE notification_types
    ADD COLUMN IF NOT EXISTS email_allowed BOOLEAN NOT NULL DEFAULT TRUE;

-- Which groups of a sign-in provider give which role. The API gateway writes
-- what its settings say when it starts; staff may put a map of their own in
-- its place, which then counts alone.
CREATE TABLE IF NOT EXISTS sign_in_provider_roles (
    provider TEXT PRIMARY KEY CHECK (char_length(provider) BETWEEN 1 AND 40),
    label TEXT NOT NULL CHECK (char_length(label) <= 40),
    has_groups BOOLEAN NOT NULL,
    offered BOOLEAN NOT NULL DEFAULT TRUE,
    configured JSONB NOT NULL DEFAULT '{}'::JSONB CHECK (jsonb_typeof(configured) = 'object'),
    chosen JSONB CHECK (jsonb_typeof(chosen) = 'object'),
    reported_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    changed_at TIMESTAMPTZ
);
COMMENT ON COLUMN sign_in_provider_roles.chosen IS
    'Group to role name, as staff set it. NULL: the settings of the server count.';
