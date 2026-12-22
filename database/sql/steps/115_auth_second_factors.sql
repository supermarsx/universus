-- Time-based one-time codes and recovery codes.
--
-- The older table two_factor_auth holds the secret in plain text. Nothing
-- writes to it and it stays unused.

CREATE TABLE IF NOT EXISTS auth_second_factors (
    user_id INTEGER PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    -- AES-256-GCM, bound to the account. The key is not in the database.
    secret_key_id TEXT NOT NULL CHECK (secret_key_id ~ '^[A-Za-z0-9_-]{1,64}$'),
    secret_nonce BYTEA NOT NULL CHECK (octet_length(secret_nonce) = 12),
    secret_ciphertext BYTEA NOT NULL CHECK (octet_length(secret_ciphertext) BETWEEN 32 AND 128),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- NULL until the first valid code. An unconfirmed factor protects nothing.
    confirmed_at TIMESTAMPTZ,
    -- Highest 30-second step already used. A code for it or an earlier one is refused.
    last_used_step BIGINT NOT NULL DEFAULT 0 CHECK (last_used_step >= 0)
);

CREATE TABLE IF NOT EXISTS auth_recovery_codes (
    user_id INTEGER NOT NULL REFERENCES auth_second_factors (user_id) ON DELETE CASCADE,
    code_digest BYTEA NOT NULL CHECK (octet_length(code_digest) = 32),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    used_at TIMESTAMPTZ,
    PRIMARY KEY (user_id, code_digest)
);

COMMENT ON TABLE auth_second_factors IS
    'One TOTP factor per account. The secret is encrypted with a key held by the gateway.';
COMMENT ON TABLE auth_recovery_codes IS
    'Keyed digests of single-use recovery codes.';
