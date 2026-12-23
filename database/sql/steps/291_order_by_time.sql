-- Migration 291: "the latest" and "the first" go by time
--
-- Each shard gives numbers out of a range of its own. After a universe was on
-- another shard for a while, what came into being there has higher numbers than
-- what has come since. Lists, their pages and the functions below go by time,
-- and by the number only where times are equal.

-- --- Functions that took the highest or the lowest number --------------------

CREATE OR REPLACE FUNCTION privacy_evidence_retention_months(target_universe_id BIGINT)
RETURNS INTEGER LANGUAGE SQL STABLE AS $$
    SELECT COALESCE((SELECT evidence_retention_months FROM privacy_retention_settings
                     WHERE universe_id = target_universe_id
                     ORDER BY created_at DESC, id DESC LIMIT 1), 6)
$$;

-- plpgsql looks at the column when it runs: step 287 may come after this one.
CREATE OR REPLACE FUNCTION privacy_request_due_months(target_universe_id BIGINT)
RETURNS INTEGER LANGUAGE plpgsql STABLE AS $$
BEGIN
    RETURN COALESCE((SELECT request_due_months FROM privacy_retention_settings
                     WHERE universe_id = target_universe_id
                     ORDER BY created_at DESC, id DESC LIMIT 1), 1);
END $$;

CREATE OR REPLACE FUNCTION place_alliance_treasury()
RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.treasury_galaxy IS NULL OR NEW.treasury_system IS NULL THEN
        SELECT planet.galaxy, planet.system
        INTO NEW.treasury_galaxy, NEW.treasury_system
        FROM planets AS planet
        WHERE planet.user_id = NEW.founder_id
        ORDER BY planet.created_at, planet.id LIMIT 1;
    END IF;
    RETURN NEW;
END $$;

-- --- Times that must follow the order of the balances ------------------------

-- now() is when the transaction began. Of two that wait for the same account
-- the later one can have begun first, and its balance would be listed below.
ALTER TABLE dark_matter_ledger ALTER COLUMN created_at SET DEFAULT clock_timestamp();
ALTER TABLE alliance_treasury_entries ALTER COLUMN created_at SET DEFAULT clock_timestamp();

-- --- Waiting orders ----------------------------------------------------------

-- An order takes its place under the lock of its planet or moon. Those from
-- before this step have no time and come first, by their number as until now.
ALTER TABLE construction_queue ADD COLUMN IF NOT EXISTS ordered_at TIMESTAMPTZ;
ALTER TABLE construction_queue ALTER COLUMN ordered_at SET DEFAULT clock_timestamp();
ALTER TABLE shipyard_queue ADD COLUMN IF NOT EXISTS ordered_at TIMESTAMPTZ;
ALTER TABLE shipyard_queue ALTER COLUMN ordered_at SET DEFAULT clock_timestamp();

-- --- Indexes of the long lists -----------------------------------------------

CREATE INDEX IF NOT EXISTS idx_messages_inbox_time
    ON messages (to_user_id, sent_at DESC, id DESC) WHERE recipient_deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_messages_outbox_time
    ON messages (from_user_id, sent_at DESC, id DESC) WHERE sender_deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_chat_messages_channel_time
    ON chat_messages (channel_id, sent_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_chat_messages_author_time
    ON chat_messages (user_id, channel_id, sent_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_espionage_reports_spy_time
    ON espionage_reports (spy_id, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_fleets_past_time
    ON fleets (user_id, departed_at DESC, id DESC) WHERE status IN ('completed', 'destroyed');
CREATE INDEX IF NOT EXISTS idx_dark_matter_ledger_user_time
    ON dark_matter_ledger (user_id, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_alliance_treasury_entries_alliance_time
    ON alliance_treasury_entries (alliance_id, created_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_communication_outbox_dead_time
    ON communication_outbox (created_at DESC, id DESC) WHERE state = 'dead';
