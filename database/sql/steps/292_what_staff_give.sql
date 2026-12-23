-- What staff give away, and the prices they set (ACT-020 to ACT-023).
--
--   * Nobody gives anything to their own player account or their household.
--   * Dark Matter above a limit per person and day needs a second person.
--   * Whoever sets a price, a code or a reward gains nothing from it.
--   * Prices in real money have a permission of their own.

-- ---------------------------------------------------------------------------
-- Prices in real money
-- ---------------------------------------------------------------------------

INSERT INTO permissions (name, description) VALUES
    ('payments:prices', 'Set what costs real money: packs, their sales, codes and limits')
ON CONFLICT (name) DO NOTHING;
INSERT INTO role_permissions (role_id, permission_id)
SELECT roles.id, permissions.id FROM roles, permissions
WHERE roles.name = 'finance'
  -- The second shows them which sales and codes run.
  AND permissions.name IN ('payments:prices', 'shop:analytics')
ON CONFLICT DO NOTHING;

-- ---------------------------------------------------------------------------
-- Households
-- ---------------------------------------------------------------------------

-- "ada+game@example.test" and "ada@example.test" are one mailbox.
CREATE OR REPLACE FUNCTION mailbox_of(p_email TEXT)
RETURNS TEXT LANGUAGE SQL IMMUTABLE AS $$
    SELECT regexp_replace(lower(btrim(p_email)), '\+[^@]*@', '@')
$$;

-- Whether two accounts are one person or live together, as far as the game knows:
-- the same number or mailbox, one says so of the other, or they were found to
-- play over the same access and staff did not judge that to be nothing. When in
-- doubt somebody else has to act, so one of the signs is enough. p_email is the
-- address of the first one if that account is on another shard.
CREATE OR REPLACE FUNCTION same_household(p_one INTEGER, p_other INTEGER, p_email TEXT DEFAULT NULL)
RETURNS BOOLEAN LANGUAGE SQL STABLE AS $$
    SELECT p_one = p_other
        OR EXISTS (
            SELECT 1 FROM users AS other
            LEFT JOIN users AS one ON one.id = p_one
            WHERE other.id = p_other
              AND mailbox_of(other.email) = mailbox_of(COALESCE(p_email, one.email)))
        OR EXISTS (
            SELECT 1 FROM household_declarations AS said
            JOIN users AS named ON lower(named.username) = said.declared_name
            WHERE (said.user_id = p_one AND named.id = p_other)
               OR (said.user_id = p_other AND named.id = p_one))
        OR EXISTS (
            SELECT 1 FROM antiabuse_findings AS found
            LEFT JOIN moderation_cases AS judged ON judged.id = found.case_id
            WHERE found.rule_key = 'shared_access'
              AND ((found.user_id = p_one AND found.other_id = p_other)
                   OR (found.user_id = p_other AND found.other_id = p_one))
              AND judged.decision IS DISTINCT FROM 'no_action')
$$;

-- ---------------------------------------------------------------------------
-- Dark Matter that staff give
-- ---------------------------------------------------------------------------

ALTER TABLE staff_security_settings
    -- Dark Matter that one person gives within 24 hours without a second one.
    ADD COLUMN IF NOT EXISTS daily_grant_limit INTEGER NOT NULL DEFAULT 10000
        CHECK (daily_grant_limit BETWEEN 0 AND 1000000);

CREATE TABLE IF NOT EXISTS staff_grants (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    -- Account numbers only, as in the audit log: readers look the names up.
    requested_by INTEGER NOT NULL,
    universe_id BIGINT,
    player_id INTEGER,
    action TEXT NOT NULL CHECK (char_length(action) BETWEEN 1 AND 100),
    permission TEXT NOT NULL,
    -- What is done once somebody approves. Empty if it was done at once.
    change JSONB,
    -- For a code or a season: what all uses or ranks can get together.
    dark_matter BIGINT NOT NULL CHECK (dark_matter > 0),
    -- Without an end: for everybody who reaches it, or a code without a limit.
    is_open_ended BOOLEAN NOT NULL DEFAULT FALSE,
    reason TEXT NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    status TEXT NOT NULL CHECK (status IN ('done', 'waiting', 'approved', 'refused')),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    decided_by INTEGER,
    decided_at TIMESTAMPTZ,
    decision_reason TEXT CHECK (char_length(decision_reason) BETWEEN 1 AND 500),
    CONSTRAINT staff_grants_change CHECK ((status = 'done') = (change IS NULL)),
    CONSTRAINT staff_grants_decision CHECK (
        (status IN ('approved', 'refused'))
        = (decided_by IS NOT NULL AND decided_at IS NOT NULL AND decision_reason IS NOT NULL)),
    CONSTRAINT staff_grants_two_people CHECK (decided_by <> requested_by)
);
CREATE INDEX IF NOT EXISTS idx_staff_grants_person ON staff_grants (requested_by, created_at);
CREATE INDEX IF NOT EXISTS idx_staff_grants_waiting ON staff_grants (id) WHERE status = 'waiting';
CREATE INDEX IF NOT EXISTS idx_staff_grants_time ON staff_grants (created_at);
COMMENT ON TABLE staff_grants IS
    'Dark Matter that staff gave or want to give, and who approved it. Evidence.';

-- A request is decided once, and nothing else about it changes. Only the erasure
-- of the player takes the texts out; who gave how much and who agreed stays.
CREATE OR REPLACE FUNCTION staff_grants_stay()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    free CONSTANT TEXT[] := ARRAY['status', 'decided_by', 'decided_at', 'decision_reason'];
    texts CONSTANT TEXT[] := ARRAY['reason', 'decision_reason', 'change'];
    erased CONSTANT TEXT := '(erased account)';
BEGIN
    IF to_jsonb(NEW) - texts = to_jsonb(OLD) - texts
       AND NEW.reason = erased
       AND NEW.decision_reason IS NOT DISTINCT FROM
           (CASE WHEN OLD.decision_reason IS NOT NULL THEN erased END)
       AND (NEW.change IS NOT DISTINCT FROM OLD.change
            OR OLD.change IS NOT NULL AND NEW.change = '{}'::JSONB)
       -- Set by the erasure, for its own transaction and this one account.
       AND current_setting('app.privacy_erasing', TRUE) = NEW.player_id::TEXT THEN
        RETURN NEW;
    END IF;
    IF OLD.status = 'waiting' AND NEW.status IN ('approved', 'refused')
       AND to_jsonb(NEW) - free = to_jsonb(OLD) - free THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a grant of staff is only decided, once' USING ERRCODE = '42501';
END;
$$;
DROP TRIGGER IF EXISTS staff_grants_stay ON staff_grants;
CREATE TRIGGER staff_grants_stay BEFORE UPDATE ON staff_grants
    FOR EACH ROW EXECUTE FUNCTION staff_grants_stay();
-- A merge changes the number of the universe and nothing else.
SELECT universe_merge_exempt_trigger('staff_grants', 'staff_grants_stay');

-- ---------------------------------------------------------------------------
-- Who set a price
-- ---------------------------------------------------------------------------

-- Whoever made something cheaper or gave it away, for as long as they have an
-- account: neither they nor their household buy it, use the code or get the
-- reward. The key names the thing as the shop does.
CREATE TABLE IF NOT EXISTS staff_prices (
    kind TEXT NOT NULL CHECK (kind IN ('item', 'cosmetic', 'pack', 'sale', 'code', 'matrix',
                                       'achievement')),
    thing TEXT NOT NULL CHECK (char_length(thing) <= 100),
    staff_id INTEGER NOT NULL,
    set_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (kind, thing, staff_id)
);
CREATE INDEX IF NOT EXISTS idx_staff_prices_staff ON staff_prices (staff_id);
COMMENT ON TABLE staff_prices IS
    'Which member of staff set a price or a reward, so that they gain nothing from it.';

-- What is known of the time before.
INSERT INTO staff_prices (kind, thing, staff_id, set_at)
SELECT 'sale', id::TEXT, created_by, now() FROM shop_sales WHERE created_by IS NOT NULL
UNION ALL
SELECT 'code', code, created_by, now() FROM promotion_codes WHERE created_by IS NOT NULL
ON CONFLICT DO NOTHING;

-- A season is in one universe, so its author is kept with it.
ALTER TABLE ladders ADD COLUMN IF NOT EXISTS created_by INTEGER;
ALTER TABLE ladders ADD COLUMN IF NOT EXISTS approved_by INTEGER;

CREATE OR REPLACE FUNCTION gains_from_own_price(p_user_id INTEGER, p_kind TEXT, p_thing TEXT)
RETURNS BOOLEAN LANGUAGE SQL STABLE AS $$
    SELECT EXISTS (SELECT 1 FROM staff_prices
                   WHERE kind = p_kind AND thing = p_thing
                     AND same_household(staff_id, p_user_id))
$$;

-- ---------------------------------------------------------------------------
-- Moves, retention and rights
-- ---------------------------------------------------------------------------

-- A grant stays where it was asked for, like the entry in the audit log.
INSERT INTO universe_move_exceptions (table_name, kind)
VALUES ('staff_grants', 'shard'), ('staff_prices', 'platform')
ON CONFLICT (table_name) DO NOTHING;

-- As in step 284, with the grants. One that waits is over after a week, long
-- before its period ends.
CREATE OR REPLACE FUNCTION retention_forget_evidence(p_table TEXT, p_limit INTEGER)
RETURNS BIGINT
LANGUAGE plpgsql
SECURITY DEFINER
SET search_path = public, pg_temp
AS $$
DECLARE
    removed BIGINT;
BEGIN
    CASE p_table
    WHEN 'mcp_approvals' THEN
        DELETE FROM mcp_approvals WHERE id = ANY (ARRAY(
            SELECT id FROM mcp_approvals
            WHERE created_at < retention_cutoff('staff_audit') AND status <> 'running'
            ORDER BY created_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    WHEN 'mcp_change_receipts' THEN
        DELETE FROM mcp_change_receipts WHERE change_id = ANY (ARRAY(
            SELECT change_id FROM mcp_change_receipts
            WHERE created_at < retention_cutoff('staff_audit')
            ORDER BY created_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    WHEN 'staff_grants' THEN
        DELETE FROM staff_grants WHERE id = ANY (ARRAY(
            SELECT id FROM staff_grants AS entry
            WHERE created_at < retention_cutoff('staff_audit')
              AND NOT EXISTS (SELECT 1 FROM privacy_held_accounts AS held
                              WHERE held.user_id = entry.player_id)
            ORDER BY created_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    WHEN 'privacy_legal_holds' THEN
        -- One that was not released has no such date and stays.
        DELETE FROM privacy_legal_holds WHERE id = ANY (ARRAY(
            SELECT id FROM privacy_legal_holds AS entry
            WHERE released_at < now() - make_interval(
                      months => privacy_evidence_retention_months(entry.universe_id))
              AND NOT EXISTS (SELECT 1 FROM privacy_held_accounts AS held
                              WHERE held.user_id = entry.user_id)
            ORDER BY released_at LIMIT p_limit FOR UPDATE SKIP LOCKED));
    ELSE
        RAISE EXCEPTION 'no old evidence is deleted from this table' USING ERRCODE = '22023';
    END CASE;
    GET DIAGNOSTICS removed = ROW_COUNT;
    RETURN removed;
END;
$$;

DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'universus_app') THEN
        GRANT SELECT, INSERT, UPDATE ON staff_grants TO universus_app;
        REVOKE DELETE ON staff_grants FROM universus_app;
        GRANT SELECT, INSERT, UPDATE, DELETE ON staff_prices TO universus_app;
    END IF;
END $$;
