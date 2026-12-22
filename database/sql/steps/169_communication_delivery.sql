-- Email and SMS delivery (DLV-001 to DLV-010): attempts counted when sending
-- starts, messages that expire, blocked addresses, the state of each channel,
-- and the link from in-game notifications to the outbox.

-- The player's language (I18-009). NULL means that nobody chose one.
ALTER TABLE users ADD COLUMN IF NOT EXISTS language TEXT;
DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_constraint
                   WHERE conrelid = 'users'::regclass AND conname = 'users_language_shape') THEN
        ALTER TABLE users ADD CONSTRAINT users_language_shape
            CHECK (language ~ '^[a-z]{2}-[A-Z]{2}$');
    END IF;
END $$;

ALTER TABLE communication_outbox
    -- Set while a provider may have the message without our knowing the result.
    ADD COLUMN IF NOT EXISTS send_started_at TIMESTAMPTZ,
    -- After this time the message is of no use. NULL means 72 hours.
    ADD COLUMN IF NOT EXISTS expires_at TIMESTAMPTZ,
    -- A dead message can be queued again once (DLV-009).
    ADD COLUMN IF NOT EXISTS requeued_at TIMESTAMPTZ,
    -- notification_types.type_name of a notice, for grouping (NOT-007).
    ADD COLUMN IF NOT EXISTS notice_type TEXT,
    -- Five attempts were used up within four minutes; ten last about two hours.
    ALTER COLUMN max_attempts SET DEFAULT 10;

CREATE INDEX IF NOT EXISTS idx_communication_outbox_receipt
    ON communication_outbox (provider_message_hmac)
    WHERE provider_message_hmac IS NOT NULL;

ALTER TABLE communication_outbox_events
    DROP CONSTRAINT IF EXISTS communication_outbox_events_event_type_check;
ALTER TABLE communication_outbox_events
    ADD CONSTRAINT communication_outbox_events_event_type_check CHECK (event_type IN (
        'enqueued', 'leased', 'lease_reclaimed', 'retry_scheduled',
        'sent', 'dead', 'suppressed', 'contact_evidence_redacted',
        'send_started', 'requeued'
    ));

-- Addresses and numbers that must get nothing more, as keyed digests.
CREATE TABLE IF NOT EXISTS communication_blocks (
    channel TEXT NOT NULL CHECK (channel IN ('email', 'sms')),
    address_hmac BYTEA NOT NULL CHECK (octet_length(address_hmac) = 32),
    reason TEXT NOT NULL CHECK (reason IN ('bounce', 'complaint', 'stop')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (channel, address_hmac)
);
COMMENT ON TABLE communication_blocks IS
    'bounce and stop end every message to the address, complaint all but security messages.';

-- Written by the delivery services, read by the admin site (DLV-010).
CREATE TABLE IF NOT EXISTS communication_channel_status (
    channel TEXT PRIMARY KEY CHECK (channel IN ('email', 'sms')),
    state TEXT NOT NULL CHECK (state IN ('off', 'ready', 'failing')),
    reason TEXT CHECK (reason ~ '^[a-z][a-z0-9_.:-]{1,63}$'),
    provider_key TEXT,
    last_sent_at TIMESTAMPTZ,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO communication_channel_status (channel, state, reason)
VALUES ('email', 'off', 'service_not_started'), ('sms', 'off', 'service_not_started')
ON CONFLICT DO NOTHING;

-- What leaves the game for a notification type, if the player wants it.
-- NULL: the type never leaves the game. Password and sign-in messages are
-- queued by the account code itself.
ALTER TABLE notification_types
    ADD COLUMN IF NOT EXISTS outbound_category TEXT DEFAULT 'gameplay_digest'
        CHECK (outbound_category IN ('gameplay_digest', 'transactional')),
    ADD COLUMN IF NOT EXISTS sms_allowed BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE notification_types SET outbound_category = NULL
WHERE type_name IN ('security_notice', 'privacy_notice');
UPDATE notification_types SET sms_allowed = TRUE WHERE type_name = 'under_attack';

INSERT INTO notification_types
    (type_name, category, description, default_priority, icon, is_mandatory, outbound_category)
VALUES
    ('private_message', 'system', 'A player wrote to you', 2, 'message', FALSE, 'gameplay_digest'),
    ('purchase_receipt', 'system', 'Receipt for a purchase', 3, 'shop', TRUE, 'transactional'),
    ('purchase_notice', 'system', 'Changes to a purchase, such as a refund', 3, 'shop', FALSE,
     'gameplay_digest')
ON CONFLICT (type_name) DO NOTHING;

INSERT INTO communication_templates (channel, template_key, category, provider_template_key)
VALUES
    ('email', 'notice', 'gameplay_digest', 'universus.email.notice.v1'),
    ('email', 'receipt', 'transactional', 'universus.email.receipt.v1'),
    ('sms', 'notice', 'gameplay_digest', 'universus.sms.notice.v1'),
    ('sms', 'phone_verification', 'transactional', 'universus.sms.phone_verification.v1')
ON CONFLICT (channel, template_key) DO NOTHING;
-- Passwords are never recovered by SMS.
UPDATE communication_templates SET active = FALSE
WHERE channel = 'sms' AND template_key IN ('password_reset', 'account_verification');

-- Withdrawing consent, on whatever page, switches every type off, so that the
-- settings show what really happens and one new "on" does not revive the rest.
CREATE OR REPLACE FUNCTION communication_clear_notice_choices()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.channel = 'email' THEN
        UPDATE notification_preferences SET email_enabled = FALSE
        WHERE user_id = NEW.user_id AND email_enabled;
    ELSIF NEW.channel = 'sms' THEN
        UPDATE notification_preferences SET sms_enabled = FALSE
        WHERE user_id = NEW.user_id AND sms_enabled;
    END IF;
    RETURN NULL;
END;
$$;
DROP TRIGGER IF EXISTS communication_consent_withdrawn ON privacy_communication_preferences;
CREATE TRIGGER communication_consent_withdrawn
    AFTER INSERT OR UPDATE OF enabled ON privacy_communication_preferences
    FOR EACH ROW
    WHEN (NEW.category = 'gameplay_digest' AND NOT NEW.enabled)
    EXECUTE FUNCTION communication_clear_notice_choices();
