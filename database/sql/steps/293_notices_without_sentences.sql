-- A notice says what happened as a kind and values. Its text is written where it
-- is read, in the language of the reader (NOT-008), so no name is copied into it
-- that would outlive the erasure of an account (PRV-010).
--
-- Only what a person has written, such as an announcement, has a text here.

ALTER TABLE notifications ALTER COLUMN title DROP NOT NULL;
ALTER TABLE notifications ALTER COLUMN message DROP NOT NULL;
ALTER TABLE notifications DROP CONSTRAINT IF EXISTS notifications_say_something;
ALTER TABLE notifications ADD CONSTRAINT notifications_say_something CHECK (
    (title IS NOT NULL AND message IS NOT NULL)
    OR COALESCE(metadata ->> 'event', '') <> ''
) NOT VALID;

-- Two kinds of older notices began with the name of a player: of any time, also
-- a former one, so it cannot be found again when that account is erased. The
-- event says all there is to say. Whoever has no event gets one.
UPDATE notifications AS entry
SET title = NULL, message = NULL,
    metadata = COALESCE(entry.metadata, '{}'::JSONB)
        || jsonb_build_object('event', CASE
            WHEN COALESCE(entry.metadata ->> 'event', '') <> '' THEN entry.metadata ->> 'event'
            WHEN entry.message LIKE '% wants to join your alliance.' THEN 'application_received'
            ELSE 'invitation_accepted' END)
FROM notification_types AS types
WHERE types.id = entry.notification_type_id AND types.type_name LIKE 'alliance%'
  AND (entry.metadata ->> 'event' IN ('application_received', 'invitation_accepted')
       OR (COALESCE(entry.metadata ->> 'event', '') = ''
           AND (entry.message LIKE '% wants to join your alliance.'
                OR entry.message LIKE '% joined your alliance.')));

-- Whom a player lives with is kept by name. A new name follows into it, so that
-- the declaration still counts and an erasure still finds it.
CREATE OR REPLACE FUNCTION users_rename_in_households() RETURNS TRIGGER AS $$
BEGIN
    UPDATE household_declarations AS said SET declared_name = lower(btrim(NEW.username))
    WHERE said.declared_name = lower(OLD.username)
      AND said.universe_id IS NOT DISTINCT FROM NEW.universe_id
      AND NOT EXISTS (SELECT 1 FROM household_declarations AS known
                      WHERE known.user_id = said.user_id
                        AND known.declared_name = lower(btrim(NEW.username)));
    DELETE FROM household_declarations
    WHERE declared_name = lower(OLD.username) AND universe_id IS NOT DISTINCT FROM NEW.universe_id;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
DROP TRIGGER IF EXISTS users_rename_in_households ON users;
CREATE TRIGGER users_rename_in_households
    AFTER UPDATE OF username ON users
    FOR EACH ROW
    WHEN (lower(OLD.username) <> lower(NEW.username)
          AND OLD.privacy_erased_at IS NULL AND NEW.privacy_erased_at IS NULL)
    EXECUTE FUNCTION users_rename_in_households();

-- A name that no account has may be a former one of somebody. It has no effect.
DELETE FROM household_declarations AS said
WHERE NOT EXISTS (SELECT 1 FROM users WHERE lower(username) = said.declared_name);
