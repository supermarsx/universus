-- What an erased account bought and gave is removed (PRV: steps 164 to 168 came
-- without this). Orders and the ledger stay as financial records under the
-- number of the emptied account, without what staff wrote about the person.

-- With the rights of the owner of the schema: services may not change entries
-- of the ledger.
CREATE OR REPLACE FUNCTION premium_forget_person()
RETURNS TRIGGER
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
BEGIN
    -- An open gift goes back to whoever paid for it, at the next round of the
    -- scheduler.
    UPDATE premium_gifts SET expires_at = LEAST(expires_at, now())
    WHERE recipient_id = NEW.id AND state = 'sent';
    DELETE FROM premium_gifts WHERE recipient_id = NEW.id AND state <> 'sent';
    UPDATE premium_purchases SET recipient_id = NULL WHERE recipient_id = NEW.id;
    DELETE FROM premium_effects WHERE user_id = NEW.id;
    -- Takes the gifts of this player along.
    DELETE FROM premium_purchases WHERE user_id = NEW.id;
    UPDATE dark_matter_ledger SET reason = NULL
    WHERE user_id = NEW.id AND reason IS NOT NULL;
    RETURN NULL;
END;
$$;
REVOKE EXECUTE ON FUNCTION premium_forget_person() FROM PUBLIC;
DROP TRIGGER IF EXISTS premium_forget_person ON users;
CREATE TRIGGER premium_forget_person
    AFTER UPDATE OF privacy_erased_at ON users
    FOR EACH ROW
    WHEN (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL)
    EXECUTE FUNCTION premium_forget_person();
