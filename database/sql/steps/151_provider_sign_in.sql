-- Sign-in through other sites (IDN-023 to IDN-030) and challenges (IDN-031, IDN-032).

-- Who may sign in to an account from where. The key is what the provider calls
-- the person, never an address: addresses change hands.
CREATE TABLE auth_external_identities (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    issuer TEXT NOT NULL CHECK (char_length(issuer) BETWEEN 1 AND 500),
    subject TEXT NOT NULL CHECK (char_length(subject) BETWEEN 1 AND 255),
    -- Name of the provider in the settings.
    provider TEXT NOT NULL CHECK (provider ~ '^[a-z]{1,20}$'),
    linked_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_used_at TIMESTAMPTZ,
    CONSTRAINT auth_external_identities_person UNIQUE (issuer, subject),
    CONSTRAINT auth_external_identities_one_each UNIQUE (user_id, provider)
);
COMMENT ON TABLE auth_external_identities IS
    'Personal data: the number a person has at another site. Removed on unlinking and erasure.';

-- Sign-ins under way, in the directory: whoever comes back from a provider has
-- no account yet as far as we know. Rows end after ten minutes.
CREATE TABLE auth_oauth_flows (
    state_digest BYTEA PRIMARY KEY CHECK (octet_length(state_digest) = 32),
    -- Digest of a secret in a cookie of the browser that started.
    browser_digest BYTEA NOT NULL UNIQUE CHECK (octet_length(browser_digest) = 32),
    provider TEXT NOT NULL,
    intent TEXT NOT NULL CHECK (intent IN ('sign_in', 'link', 'confirm')),
    return_path TEXT NOT NULL CHECK (char_length(return_path) BETWEEN 1 AND 500),
    -- For 'link' and 'confirm': the signed-in account and its session.
    home_universe BIGINT,
    account_number INTEGER,
    session_id TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    expires_at TIMESTAMPTZ NOT NULL DEFAULT now() + interval '10 minutes',
    -- The return address was used. It works once.
    returned_at TIMESTAMPTZ,
    -- What the provider said, while a code or a registration is missing.
    issuer TEXT,
    subject TEXT,
    email TEXT,
    email_verified BOOLEAN NOT NULL DEFAULT FALSE,
    suggested_name TEXT,
    provider_groups TEXT[] NOT NULL DEFAULT ARRAY[]::TEXT[],
    CONSTRAINT auth_oauth_flows_account CHECK (
        (intent = 'sign_in') = (account_number IS NULL)
        AND (account_number IS NULL) = (session_id IS NULL)
        AND (account_number IS NULL) = (home_universe IS NULL)
    ),
    CONSTRAINT auth_oauth_flows_person CHECK ((issuer IS NULL) = (subject IS NULL))
);
CREATE INDEX idx_auth_oauth_flows_expiry ON auth_oauth_flows (expires_at);

-- Held in the directory while an identity is tied to an account, so that two
-- shards cannot do it at the same time.
CREATE TABLE auth_identity_claims (
    identity_digest BYTEA PRIMARY KEY CHECK (octet_length(identity_digest) = 32),
    token TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL
);

-- Solved challenges, in the directory. Each works once.
CREATE TABLE auth_used_challenges (
    challenge_digest BYTEA PRIMARY KEY CHECK (octet_length(challenge_digest) = 32),
    expires_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX idx_auth_used_challenges_expiry ON auth_used_challenges (expires_at);

ALTER TABLE auth_login_throttles DROP CONSTRAINT auth_login_throttles_scope_check;
ALTER TABLE auth_login_throttles ADD CONSTRAINT auth_login_throttles_scope_check CHECK (scope IN (
    'account', 'ip', 'registration_ip',
    'recovery_ip', 'recovery_account', 'verification_account',
    'second_factor', 'password_confirmation', 'oauth_ip'
));

-- Erasure keeps a pseudonymous users row, so the foreign key does not help.
CREATE FUNCTION auth_erase_external_identities()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM auth_external_identities WHERE user_id = NEW.id;
    RETURN NULL;
END;
$$;
CREATE TRIGGER auth_users_erase_external_identities
    AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW
    WHEN (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL)
    EXECUTE FUNCTION auth_erase_external_identities();

INSERT INTO communication_templates (channel, template_key, category, provider_template_key) VALUES
    ('email', 'sign_in_linked', 'security', 'universus.email.sign_in_linked.v1'),
    ('email', 'sign_in_unlinked', 'security', 'universus.email.sign_in_unlinked.v1')
ON CONFLICT (channel, template_key) DO NOTHING;
