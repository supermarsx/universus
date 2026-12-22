-- The ledger is the only way to change a balance of Dark Matter (PAY-007).
--
-- INSERT INTO dark_matter_ledger works out balance_after and changes
-- users.dark_matter with it. Any other change of that column is refused, and
-- no entry can be changed or removed. So the balance always equals the sum of
-- the entries, whatever a service does.
--
-- A balance can be negative after a refund (PAY-011). Whoever spends checks
-- the funds.

-- Nobody plays meanwhile between the opening entry and the triggers.
LOCK TABLE users, dark_matter_ledger IN SHARE ROW EXCLUSIVE MODE;

ALTER TABLE dark_matter_ledger DROP CONSTRAINT IF EXISTS dark_matter_ledger_balance_after_check;
-- What the entry is about: an order, a purchase, a fleet, an achievement. The
-- same one counts once per player and kind.
ALTER TABLE dark_matter_ledger ADD COLUMN IF NOT EXISTS reference VARCHAR(200);
CREATE UNIQUE INDEX IF NOT EXISTS dark_matter_ledger_once
    ON dark_matter_ledger (user_id, kind, reference) WHERE reference IS NOT NULL;
COMMENT ON COLUMN dark_matter_ledger.kind IS
    'Why. purchase, purchase_refund and purchase_dispute are bought Dark Matter, the rest is not.';

UPDATE users SET dark_matter = 0 WHERE dark_matter IS NULL;
ALTER TABLE users ALTER COLUMN dark_matter SET DEFAULT 0;
ALTER TABLE users ALTER COLUMN dark_matter SET NOT NULL;

-- What players had before the ledger knew everything.
INSERT INTO dark_matter_ledger
    (universe_id, user_id, amount, balance_after, kind, reason, reference)
SELECT player.universe_id, player.id, player.dark_matter - known.total, player.dark_matter,
       'opening', 'Balance before the ledger', 'opening'
FROM users AS player
CROSS JOIN LATERAL (
    SELECT COALESCE(SUM(amount), 0)::INTEGER AS total
    FROM dark_matter_ledger WHERE user_id = player.id
) AS known
WHERE player.dark_matter <> known.total
ON CONFLICT DO NOTHING;

CREATE OR REPLACE FUNCTION dark_matter_ledger_prepare()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    -- The lock puts all entries of a player in one order.
    SELECT universe_id, dark_matter + NEW.amount INTO NEW.universe_id, NEW.balance_after
    FROM users WHERE id = NEW.user_id FOR NO KEY UPDATE;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'no player %', NEW.user_id USING ERRCODE = '23503';
    END IF;
    -- Taken again under the lock, so that ids follow the order of the entries.
    NEW.id := nextval(pg_get_serial_sequence('dark_matter_ledger', 'id'));
    RETURN NEW;
END $$;

-- After the insert, because an entry that exists already must change nothing.
CREATE OR REPLACE FUNCTION dark_matter_ledger_apply()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    UPDATE users SET dark_matter = NEW.balance_after
    WHERE id = NEW.user_id AND dark_matter + NEW.amount = NEW.balance_after;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'one statement may add one entry for a player' USING ERRCODE = '55000';
    END IF;
    RETURN NULL;
END $$;

CREATE OR REPLACE FUNCTION dark_matter_ledger_keep()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    -- Foreign keys act from a trigger: the player is deleted, or the staff
    -- member who made the entry.
    IF pg_trigger_depth() > 1 THEN
        RETURN CASE WHEN TG_OP = 'DELETE' THEN OLD ELSE NEW END;
    END IF;
    RAISE EXCEPTION 'an entry of the ledger cannot be changed' USING ERRCODE = '55000';
END $$;

CREATE OR REPLACE FUNCTION users_dark_matter_only_by_ledger()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF TG_OP = 'INSERT' OR pg_trigger_depth() < 2 THEN
        RAISE EXCEPTION 'Dark Matter changes only with an entry in dark_matter_ledger'
            USING ERRCODE = '55000';
    END IF;
    RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS dark_matter_ledger_prepare ON dark_matter_ledger;
CREATE TRIGGER dark_matter_ledger_prepare BEFORE INSERT ON dark_matter_ledger
    FOR EACH ROW EXECUTE FUNCTION dark_matter_ledger_prepare();
DROP TRIGGER IF EXISTS dark_matter_ledger_apply ON dark_matter_ledger;
CREATE TRIGGER dark_matter_ledger_apply AFTER INSERT ON dark_matter_ledger
    FOR EACH ROW EXECUTE FUNCTION dark_matter_ledger_apply();
DROP TRIGGER IF EXISTS dark_matter_ledger_keep ON dark_matter_ledger;
DROP TRIGGER IF EXISTS dark_matter_ledger_keep_events ON dark_matter_ledger;
CREATE TRIGGER dark_matter_ledger_keep BEFORE UPDATE OR DELETE ON dark_matter_ledger
    FOR EACH ROW EXECUTE FUNCTION dark_matter_ledger_keep();
DROP TRIGGER IF EXISTS users_dark_matter_starts_empty ON users;
CREATE TRIGGER users_dark_matter_starts_empty BEFORE INSERT ON users
    FOR EACH ROW WHEN (NEW.dark_matter <> 0)
    EXECUTE FUNCTION users_dark_matter_only_by_ledger();
DROP TRIGGER IF EXISTS users_dark_matter_only_by_ledger ON users;
CREATE TRIGGER users_dark_matter_only_by_ledger BEFORE UPDATE OF dark_matter ON users
    FOR EACH ROW WHEN (OLD.dark_matter IS DISTINCT FROM NEW.dark_matter)
    EXECUTE FUNCTION users_dark_matter_only_by_ledger();

DO $$
BEGIN
    -- A merge of universes takes entries along. Before step 227 there is no
    -- such function; that step does this itself.
    IF to_regprocedure('universe_merge_exempt_trigger(regclass,name)') IS NOT NULL THEN
        PERFORM universe_merge_exempt_trigger('dark_matter_ledger', 'dark_matter_ledger_keep');
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        REVOKE UPDATE, DELETE ON dark_matter_ledger FROM universus_app;
    END IF;
END $$;
