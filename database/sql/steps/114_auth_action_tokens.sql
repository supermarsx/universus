-- Single-use tokens sent by email: password reset, address verification,
-- address change and its undo.
--
-- Only the SHA-256 digest of a token is stored. The token itself is an HMAC of
-- the random event_id under a key that is not in the database, so the email
-- worker can write the link without the token ever being stored.
--
-- The older tables password_resets and email_verifications hold raw tokens.
-- Nothing writes to them and they stay unused.

CREATE TABLE IF NOT EXISTS auth_action_tokens (
    event_id TEXT PRIMARY KEY CHECK (event_id ~ '^[0-9a-f]{64}$'),
    token_digest BYTEA NOT NULL UNIQUE CHECK (octet_length(token_digest) = 32),
    purpose TEXT NOT NULL CHECK (purpose IN (
        'password_reset', 'email_verification', 'email_change', 'email_change_undo'
    )),
    universe_id BIGINT NOT NULL,
    user_id INTEGER NOT NULL,
    -- The address the message goes to. For a change it is not the account's yet.
    target_email TEXT NOT NULL CHECK (char_length(target_email) BETWEEN 3 AND 254),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL,
    consumed_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    CONSTRAINT auth_action_tokens_expiry_order CHECK (expires_at > created_at),
    CONSTRAINT auth_action_tokens_user_fk
        FOREIGN KEY (universe_id, user_id)
        REFERENCES users (universe_id, id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS idx_auth_action_tokens_open
    ON auth_action_tokens (user_id, purpose)
    WHERE consumed_at IS NULL AND revoked_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_auth_action_tokens_expiry
    ON auth_action_tokens (expires_at);

COMMENT ON TABLE auth_action_tokens IS
    'Single-use emailed tokens, digest only. target_email is personal data.';

INSERT INTO communication_templates (channel, template_key, category, provider_template_key)
VALUES
    ('email', 'email_change', 'security', 'universus.email.email_change.v1'),
    ('email', 'email_change_undo', 'security', 'universus.email.email_change_undo.v1'),
    ('email', 'password_changed', 'security', 'universus.email.password_changed.v1'),
    ('email', 'second_factor_enabled', 'security', 'universus.email.second_factor_enabled.v1'),
    ('email', 'second_factor_removed', 'security', 'universus.email.second_factor_removed.v1')
ON CONFLICT (channel, template_key) DO NOTHING;
