-- Erasure keeps a pseudonymous users row, so foreign keys do not remove the
-- recovery tokens (which hold an address) or the second factor. Remove them in
-- the same transaction that marks the account as erased.

CREATE OR REPLACE FUNCTION auth_erase_credentials()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    DELETE FROM auth_action_tokens WHERE user_id = NEW.id;
    DELETE FROM auth_second_factors WHERE user_id = NEW.id;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS auth_users_erase_credentials ON users;
CREATE TRIGGER auth_users_erase_credentials
    AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW
    WHEN (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL)
    EXECUTE FUNCTION auth_erase_credentials();
