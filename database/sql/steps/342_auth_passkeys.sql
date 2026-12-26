-- An optional WebAuthn second factor. TOTP remains the recovery path.
-- Removing that enrollment (including privacy erasure) removes both kinds
-- of record. Never store private keys or raw authentication responses.
CREATE TABLE IF NOT EXISTS auth_passkeys (
    credential_id TEXT COLLATE "C" PRIMARY KEY CHECK (
        octet_length(credential_id) BETWEEN 1 AND 2048 AND credential_id ~ '^[A-Za-z0-9_-]+$'),
    user_id INTEGER NOT NULL REFERENCES auth_second_factors(user_id) ON DELETE CASCADE,
    name TEXT NOT NULL CHECK (char_length(name) BETWEEN 1 AND 64 AND name = btrim(name) AND name !~ '[[:cntrl:]]'),
    credential JSONB NOT NULL CHECK (jsonb_typeof(credential) = 'object'),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    last_used_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS auth_passkeys_by_user ON auth_passkeys(user_id);

CREATE TABLE IF NOT EXISTS auth_passkey_challenges (
    challenge_id TEXT COLLATE "C" PRIMARY KEY CHECK (challenge_id ~ '^[A-Za-z0-9_-]{1,128}$'),
    user_id INTEGER NOT NULL REFERENCES auth_second_factors(user_id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('register', 'login')),
    state JSONB NOT NULL CHECK (jsonb_typeof(state) = 'object'),
    auth_epoch BIGINT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL DEFAULT (clock_timestamp() + INTERVAL '5 minutes')
);
CREATE INDEX IF NOT EXISTS auth_passkey_challenges_by_user ON auth_passkey_challenges(user_id, kind);
CREATE INDEX IF NOT EXISTS auth_passkey_challenges_expiry ON auth_passkey_challenges(expires_at);

-- A reset in place must be as final as deleting the TOTP row. Ordinary
-- sign-ins advance last_used_step without changing the enrollment.
CREATE OR REPLACE FUNCTION auth_clear_passkeys_on_reset() RETURNS TRIGGER
LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM auth_passkey_challenges WHERE user_id = OLD.user_id;
    DELETE FROM auth_passkeys WHERE user_id = OLD.user_id;
    RETURN NULL;
END;
$$;
DROP TRIGGER IF EXISTS auth_passkeys_reset ON auth_second_factors;
CREATE TRIGGER auth_passkeys_reset
    AFTER UPDATE OF confirmed_at, secret_ciphertext ON auth_second_factors
    FOR EACH ROW WHEN (OLD.confirmed_at IS DISTINCT FROM NEW.confirmed_at
                       OR OLD.secret_ciphertext IS DISTINCT FROM NEW.secret_ciphertext)
    EXECUTE FUNCTION auth_clear_passkeys_on_reset();
