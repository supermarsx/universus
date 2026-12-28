-- The admin service cannot create or read reset links. Only the email
-- dispatcher turns a pending request into a normal expiring action token.
ALTER TABLE users ADD COLUMN IF NOT EXISTS password_change_required boolean NOT NULL DEFAULT false,
    ADD COLUMN IF NOT EXISTS staff_reset_pending_at timestamptz,
    ADD COLUMN IF NOT EXISTS staff_reset_last_at timestamptz;
CREATE INDEX IF NOT EXISTS users_pending_staff_reset
    ON users (staff_reset_pending_at, id) WHERE staff_reset_pending_at IS NOT NULL;

CREATE OR REPLACE FUNCTION cancel_staff_reset_on_address_change() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.email IS DISTINCT FROM OLD.email THEN
        NEW.staff_reset_pending_at := NULL;
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS users_staff_reset_address ON users;
CREATE TRIGGER users_staff_reset_address BEFORE UPDATE OF email ON users
FOR EACH ROW EXECUTE FUNCTION cancel_staff_reset_on_address_change();
