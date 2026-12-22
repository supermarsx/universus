-- Migration 162: rankings (RNK-001 to RNK-010)
--
-- player_scores is the only source. Ranks are never stored as facts: they are
-- calculated when they are read, and once a day for the history.

-- ---------------------------------------------------------------------------
-- Who reached a score first, and what changed since a moment
-- ---------------------------------------------------------------------------

ALTER TABLE player_scores
    ADD COLUMN IF NOT EXISTS total_reached_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ADD COLUMN IF NOT EXISTS economy_reached_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ADD COLUMN IF NOT EXISTS research_reached_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ADD COLUMN IF NOT EXISTS military_reached_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    ADD COLUMN IF NOT EXISTS changed_xact XID8 NOT NULL DEFAULT pg_current_xact_id();
UPDATE player_scores
SET total_reached_at = last_updated, economy_reached_at = last_updated,
    research_reached_at = last_updated, military_reached_at = last_updated;
CREATE INDEX IF NOT EXISTS idx_player_scores_changed ON player_scores (changed_xact);

CREATE OR REPLACE FUNCTION player_score_reached() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.total_score <> OLD.total_score THEN
        NEW.total_reached_at := clock_timestamp();
    END IF;
    IF NEW.economy_score <> OLD.economy_score THEN
        NEW.economy_reached_at := clock_timestamp();
    END IF;
    IF NEW.research_score <> OLD.research_score THEN
        NEW.research_reached_at := clock_timestamp();
    END IF;
    IF NEW.military_score <> OLD.military_score THEN
        NEW.military_reached_at := clock_timestamp();
    END IF;
    NEW.changed_xact := pg_current_xact_id();
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS player_scores_reached ON player_scores;
CREATE TRIGGER player_scores_reached BEFORE UPDATE ON player_scores FOR EACH ROW
    WHEN (OLD.total_score <> NEW.total_score OR OLD.economy_score <> NEW.economy_score
          OR OLD.research_score <> NEW.research_score OR OLD.military_score <> NEW.military_score)
    EXECUTE FUNCTION player_score_reached();

-- Everything else that changes an order: who is ranked, and who is in which
-- alliance or universe. One row per statement; the rankings job deletes old ones.
CREATE TABLE IF NOT EXISTS ranking_changes (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    transaction_id XID8 NOT NULL DEFAULT pg_current_xact_id(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX IF NOT EXISTS idx_ranking_changes_transaction ON ranking_changes (transaction_id);

CREATE OR REPLACE FUNCTION note_ranking_change() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO ranking_changes DEFAULT VALUES;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS ranking_account_changed ON users;
CREATE TRIGGER ranking_account_changed
    AFTER UPDATE OF universe_id, is_admin, account_status, deleted_at, privacy_erased_at,
        privacy_erasure_pending, privacy_restriction_active
    ON users FOR EACH STATEMENT EXECUTE FUNCTION note_ranking_change();
DROP TRIGGER IF EXISTS ranking_score_removed ON player_scores;
CREATE TRIGGER ranking_score_removed AFTER DELETE ON player_scores
    FOR EACH STATEMENT EXECUTE FUNCTION note_ranking_change();
DROP TRIGGER IF EXISTS ranking_ban_changed ON account_suspensions;
CREATE TRIGGER ranking_ban_changed AFTER INSERT OR UPDATE OR DELETE ON account_suspensions
    FOR EACH STATEMENT EXECUTE FUNCTION note_ranking_change();
DROP TRIGGER IF EXISTS ranking_staff_changed ON staff_role_grants;
CREATE TRIGGER ranking_staff_changed AFTER INSERT OR UPDATE OR DELETE ON staff_role_grants
    FOR EACH STATEMENT EXECUTE FUNCTION note_ranking_change();
DROP TRIGGER IF EXISTS ranking_bot_changed ON generated_bots;
CREATE TRIGGER ranking_bot_changed AFTER INSERT OR UPDATE OR DELETE ON generated_bots
    FOR EACH STATEMENT EXECUTE FUNCTION note_ranking_change();
DROP TRIGGER IF EXISTS ranking_member_changed ON alliance_members;
CREATE TRIGGER ranking_member_changed AFTER INSERT OR UPDATE OR DELETE ON alliance_members
    FOR EACH STATEMENT EXECUTE FUNCTION note_ranking_change();
DROP TRIGGER IF EXISTS ranking_alliance_changed ON alliances;
CREATE TRIGGER ranking_alliance_changed AFTER UPDATE OF founder_id, disbanded_at ON alliances
    FOR EACH STATEMENT EXECUTE FUNCTION note_ranking_change();

-- Whether an order that was read in this snapshot is still the order now. Only
-- numbers of transactions count, so a change that was open then and is
-- committed now is found, however old its row looks. A number from the future
-- comes from a restored database and says nothing.
CREATE OR REPLACE FUNCTION ranking_order_is_current(p_seen PG_SNAPSHOT) RETURNS BOOLEAN
LANGUAGE sql STABLE AS $$
    SELECT NOT EXISTS (
        SELECT 1 FROM player_scores
        WHERE changed_xact >= pg_snapshot_xmin(p_seen)
          AND changed_xact < pg_snapshot_xmax(pg_current_snapshot())
          AND NOT pg_visible_in_snapshot(changed_xact, p_seen)
    ) AND NOT EXISTS (
        SELECT 1 FROM ranking_changes
        WHERE transaction_id >= pg_snapshot_xmin(p_seen)
          AND transaction_id < pg_snapshot_xmax(pg_current_snapshot())
          AND NOT pg_visible_in_snapshot(transaction_id, p_seen)
    )
$$;

-- ---------------------------------------------------------------------------
-- Who is ranked (RNK-008)
-- ---------------------------------------------------------------------------

-- Not: bots, staff, accounts banned for good, and accounts that are erased, are
-- being erased, are deleted or whose processing is restricted. A ban that ends
-- and a vacation change nothing.
CREATE OR REPLACE VIEW ranked_accounts AS
SELECT account.id AS user_id, account.universe_id
FROM users AS account
WHERE account.privacy_erased_at IS NULL
  AND NOT account.privacy_erasure_pending
  AND NOT account.privacy_restriction_active
  AND account.deleted_at IS NULL
  AND account.account_status IS DISTINCT FROM 'deleted'
  AND NOT account.is_admin
  AND NOT EXISTS (
      SELECT 1 FROM staff_role_grants AS held
      WHERE held.user_id = account.id AND (held.expires_at IS NULL OR held.expires_at > now()))
  AND NOT EXISTS (
      SELECT 1 FROM account_suspensions AS ban
      WHERE ban.user_id = account.id AND ban.is_active AND ban.lifted_at IS NULL
        AND ban.expires_at IS NULL)
  AND NOT EXISTS (SELECT 1 FROM generated_bots AS bot WHERE bot.user_id = account.id);
CREATE INDEX IF NOT EXISTS idx_account_suspensions_for_good
    ON account_suspensions (user_id) WHERE is_active AND lifted_at IS NULL AND expires_at IS NULL;

-- ---------------------------------------------------------------------------
-- History (RNK-007)
-- ---------------------------------------------------------------------------

-- One row a day. No names: they are read from the account, so an erased one
-- leaves nothing here. A rank is NULL while the player is not ranked.
CREATE TABLE IF NOT EXISTS player_ranking_history (
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    taken_on DATE NOT NULL,
    total_score BIGINT NOT NULL,
    economy_score BIGINT NOT NULL,
    research_score BIGINT NOT NULL,
    military_score BIGINT NOT NULL,
    total_rank INTEGER,
    economy_rank INTEGER,
    research_rank INTEGER,
    military_rank INTEGER,
    PRIMARY KEY (user_id, taken_on)
);
CREATE INDEX IF NOT EXISTS idx_player_ranking_history_day ON player_ranking_history (taken_on);

CREATE TABLE IF NOT EXISTS alliance_ranking_history (
    alliance_id INTEGER NOT NULL REFERENCES alliances (id) ON DELETE CASCADE,
    taken_on DATE NOT NULL,
    members INTEGER NOT NULL,
    total_score BIGINT NOT NULL,
    economy_score BIGINT NOT NULL,
    research_score BIGINT NOT NULL,
    military_score BIGINT NOT NULL,
    total_rank INTEGER NOT NULL,
    economy_rank INTEGER NOT NULL,
    research_rank INTEGER NOT NULL,
    military_rank INTEGER NOT NULL,
    PRIMARY KEY (alliance_id, taken_on)
);
CREATE INDEX IF NOT EXISTS idx_alliance_ranking_history_day ON alliance_ranking_history (taken_on);

-- ---------------------------------------------------------------------------
-- The nightly check (RNK-010)
-- ---------------------------------------------------------------------------

CREATE TABLE IF NOT EXISTS score_checks (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    checked_on DATE NOT NULL UNIQUE,
    finished_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    players INTEGER NOT NULL
);
-- In resources, 1,000 to a point.
CREATE TABLE IF NOT EXISTS score_check_differences (
    check_id BIGINT NOT NULL REFERENCES score_checks (id) ON DELETE CASCADE,
    user_id INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    category TEXT NOT NULL CHECK (category IN ('economy', 'research', 'military')),
    stored NUMERIC NOT NULL,
    recounted NUMERIC NOT NULL,
    PRIMARY KEY (check_id, user_id, category)
);
CREATE INDEX IF NOT EXISTS idx_score_check_differences_user ON score_check_differences (user_id);

-- ---------------------------------------------------------------------------
-- Erasure
-- ---------------------------------------------------------------------------

-- What a player did and earned goes with the account, whichever way it is
-- erased. The ledger of Dark Matter and the places of closed seasons stay.
CREATE OR REPLACE FUNCTION forget_progress() RETURNS TRIGGER LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM player_events WHERE user_id = NEW.id;
    DELETE FROM player_statistics WHERE user_id = NEW.id;
    DELETE FROM user_achievements WHERE user_id = NEW.id;
    DELETE FROM user_badges WHERE user_id = NEW.id;
    DELETE FROM user_rewards WHERE user_id = NEW.id;
    DELETE FROM player_ranking_history WHERE user_id = NEW.id;
    DELETE FROM score_check_differences WHERE user_id = NEW.id;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS users_forget_progress ON users;
CREATE TRIGGER users_forget_progress AFTER UPDATE OF privacy_erased_at ON users FOR EACH ROW
    WHEN (NEW.privacy_erased_at IS NOT NULL AND OLD.privacy_erased_at IS NULL)
    EXECUTE FUNCTION forget_progress();
