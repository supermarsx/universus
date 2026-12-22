-- SMS: verified numbers, codes and spending limits (DLV-006, DLV-007).
--
-- The older table sms_verifications holds codes in plain text. Nothing writes
-- to it and it stays unused.

CREATE TABLE IF NOT EXISTS communication_sms_settings (
    singleton BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (singleton),
    enabled BOOLEAN NOT NULL DEFAULT FALSE,
    -- What one part of a message costs at most, in millionths of the
    -- currency of the provider account.
    part_price_micros BIGINT NOT NULL DEFAULT 100000 CHECK (part_price_micros > 0),
    player_daily_micros BIGINT NOT NULL DEFAULT 500000 CHECK (player_daily_micros >= 0),
    player_monthly_micros BIGINT NOT NULL DEFAULT 3000000 CHECK (player_monthly_micros >= 0),
    total_daily_micros BIGINT NOT NULL DEFAULT 10000000 CHECK (total_daily_micros >= 0),
    total_monthly_micros BIGINT NOT NULL DEFAULT 100000000 CHECK (total_monthly_micros >= 0),
    -- Numbers must start with one of these. Empty means no number is accepted,
    -- so that nobody can run up a bill with expensive destinations.
    allowed_prefixes TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[]
        CHECK (cardinality(allowed_prefixes) <= 250),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
INSERT INTO communication_sms_settings (singleton) VALUES (TRUE) ON CONFLICT DO NOTHING;

-- One row per attempt that may cost money. A row is removed only if the
-- provider certainly did not take the message.
CREATE TABLE IF NOT EXISTS communication_sms_spend (
    outbox_id BIGINT NOT NULL REFERENCES communication_outbox (id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    parts INTEGER NOT NULL CHECK (parts > 0),
    amount_micros BIGINT NOT NULL CHECK (amount_micros >= 0),
    spent_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (outbox_id, attempt)
);
CREATE INDEX IF NOT EXISTS idx_communication_sms_spend_time
    ON communication_sms_spend (spent_at);
CREATE INDEX IF NOT EXISTS idx_communication_sms_spend_player
    ON communication_sms_spend (user_id, spent_at);

-- The code is an HMAC of event_id under a key that is not in the database.
CREATE TABLE IF NOT EXISTS communication_phone_verifications (
    event_id TEXT PRIMARY KEY CHECK (event_id ~ '^[0-9a-f]{64}$'),
    universe_id BIGINT NOT NULL,
    user_id INTEGER NOT NULL,
    -- Removed as soon as the request is over.
    phone_number TEXT CHECK (phone_number ~ '^\+[1-9][0-9]{6,14}$'),
    phone_hmac BYTEA NOT NULL CHECK (octet_length(phone_hmac) = 32),
    tries INTEGER NOT NULL DEFAULT 0 CHECK (tries BETWEEN 0 AND 5),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    closed_at TIMESTAMPTZ,
    CONSTRAINT communication_phone_verifications_closed
        CHECK ((closed_at IS NULL) = (phone_number IS NOT NULL)),
    CONSTRAINT communication_phone_verifications_user_fk
        FOREIGN KEY (universe_id, user_id)
        REFERENCES users (universe_id, id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_communication_phone_verifications_open
    ON communication_phone_verifications (user_id) WHERE closed_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_communication_phone_verifications_user
    ON communication_phone_verifications (user_id, created_at);
CREATE INDEX IF NOT EXISTS idx_communication_phone_verifications_number
    ON communication_phone_verifications (phone_hmac, created_at);

COMMENT ON TABLE communication_phone_verifications IS
    'Requests to verify a phone number. phone_number is personal data and is removed when the request ends.';

-- Erasure keeps a pseudonymous users row, so foreign keys remove nothing.
CREATE OR REPLACE FUNCTION communication_erase_phone_verifications()
RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM communication_phone_verifications WHERE user_id = NEW.id;
    RETURN NULL;
END;
$$;
DROP TRIGGER IF EXISTS communication_users_erase_phone_verifications ON users;
CREATE TRIGGER communication_users_erase_phone_verifications
    AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW
    WHEN (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL)
    EXECUTE FUNCTION communication_erase_phone_verifications();

-- Policy rows can switch a category off. Without one email is on. SMS needs the
-- switch above as well. Security email cannot be switched off (DLV-006).
CREATE OR REPLACE FUNCTION communication_channel_enabled(
    wanted_universe BIGINT, wanted_channel TEXT, wanted_category TEXT
) RETURNS BOOLEAN
LANGUAGE SQL STABLE AS $$
    SELECT (wanted_channel = 'email' AND wanted_category = 'security')
        OR (COALESCE((SELECT enabled FROM communication_channel_policies
                      WHERE universe_id = wanted_universe AND channel = wanted_channel
                        AND category = wanted_category), TRUE)
            AND (wanted_channel = 'email'
                 OR COALESCE((SELECT enabled FROM communication_sms_settings), FALSE)))
$$;
