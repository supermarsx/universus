-- What an account must have done before it may go on: verify its address
-- (IDN-005) and accept the terms (IDN-003).

-- Accounts that exist now get the full seven days from today.
ALTER TABLE users
    ADD COLUMN verification_due_at TIMESTAMPTZ NOT NULL DEFAULT now() + interval '7 days';
COMMENT ON COLUMN users.verification_due_at IS
    'From then on an account without a verified address cannot play.';

-- An address that has to be verified anew gets the same time.
CREATE FUNCTION auth_restart_verification_time()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    NEW.verification_due_at := now() + interval '7 days';
    RETURN NEW;
END;
$$;
-- Runs after the trigger that takes the mark away (triggers fire by name).
CREATE TRIGGER z_auth_restart_verification_time
    BEFORE UPDATE ON users
    FOR EACH ROW
    WHEN (OLD.email_verified AND NOT NEW.email_verified)
    EXECUTE FUNCTION auth_restart_verification_time();

-- Nobody is entered here for accounts that already exist: they have accepted
-- nothing.
CREATE TABLE account_terms_acceptances (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    terms_version TEXT NOT NULL CHECK (char_length(terms_version) BETWEEN 1 AND 50),
    -- The age limit that was shown and confirmed. No date of birth.
    minimum_age INTEGER NOT NULL CHECK (minimum_age BETWEEN 0 AND 99),
    accepted_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, terms_version, minimum_age)
);
COMMENT ON TABLE account_terms_acceptances IS
    'Which terms and which minimum age a person confirmed, and when.';
