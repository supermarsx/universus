-- Migration 226: hints for open windows (RTM-001 to RTM-010)
--
-- A row says that something of a player changed. Triggers write it in the
-- transaction of the change, so it exists exactly if the change does, whichever
-- program made it. Every realtime gateway reads the table for itself: none can
-- hold back another, and none marks anything here.
--
-- Rows hold numbers and states, never text. They are not a history; the page
-- reads the facts over HTTP.

CREATE TABLE IF NOT EXISTS live_events (
    id BIGINT PRIMARY KEY GENERATED ALWAYS AS IDENTITY,
    -- Numbers of rows do not follow the order of commits. Readers therefore ask
    -- for the transactions that their previous look could not see.
    transaction_id XID8 NOT NULL DEFAULT pg_current_xact_id(),
    -- For one player, for the readers of a chat channel, or for a universe.
    user_id INTEGER,
    universe_id BIGINT,
    chat_channel_id INTEGER,
    chat_line_id INTEGER,
    event_type VARCHAR(40) NOT NULL,
    payload JSONB NOT NULL DEFAULT '{}',
    created_at TIMESTAMPTZ NOT NULL DEFAULT clock_timestamp(),
    CONSTRAINT live_events_one_audience CHECK (num_nonnulls(user_id, chat_channel_id, universe_id) = 1)
) WITH (autovacuum_vacuum_scale_factor = 0.05, autovacuum_vacuum_insert_scale_factor = 0.5);
CREATE INDEX IF NOT EXISTS idx_live_events_transaction ON live_events (transaction_id);

-- What was visible at some moments. The clean-up deletes the rows that everyone
-- could see at the newest of these moments that is old enough. The age of the
-- row would not do: that of a long transaction is old when it first appears.
CREATE TABLE IF NOT EXISTS live_event_horizons (
    taken_at TIMESTAMPTZ PRIMARY KEY DEFAULT clock_timestamp(),
    visible PG_SNAPSHOT NOT NULL DEFAULT pg_current_snapshot()
);

-- Work on thousands of rows, such as a merge, turns the rows for single players off
-- in its own transactions and then tells the universe once:
--
--   SET LOCAL universus.live_events = 'off';
--   ...
--   SELECT live_universe_changed(<universe>);
CREATE OR REPLACE FUNCTION live_events_are_off() RETURNS TRIGGER AS $$
BEGIN
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER live_events_are_off BEFORE INSERT ON live_events
FOR EACH ROW WHEN (
    NEW.universe_id IS NULL AND current_setting('universus.live_events', TRUE) = 'off'
) EXECUTE FUNCTION live_events_are_off();

-- Every open window of the universe loads anew, and every session in it is
-- checked. For a merge: the source when its sessions have ended, and the target
-- when the merge is complete.
CREATE OR REPLACE FUNCTION live_universe_changed(p_universe BIGINT) RETURNS VOID AS $$
    INSERT INTO live_events (universe_id, event_type) VALUES (p_universe, 'universe.changed');
$$ LANGUAGE SQL;

-- For any table. A later step attaches one like this:
--
--   CREATE TRIGGER live_thing_changed AFTER INSERT OR UPDATE ON things
--   FOR EACH ROW EXECUTE FUNCTION
--       live_row_changed('thing.changed', 'user_id', 'thingId', 'id', 'status', 'status');
--
-- The arguments are the event, the column with the player who may know of it, and
-- pairs of a name in the event and its column. A row without a player adds
-- nothing. Two players: two triggers. Never name a column with text that someone
-- wrote. Use WHEN on updates, so that only a change the page shows counts, and a
-- function of its own for rows with large values, because this one reads them all.
CREATE OR REPLACE FUNCTION live_row_changed() RETURNS TRIGGER AS $$
DECLARE
    changed JSONB;
    payload JSONB := '{}';
BEGIN
    IF TG_OP = 'DELETE' THEN changed := to_jsonb(OLD); ELSE changed := to_jsonb(NEW); END IF;
    IF changed ->> TG_ARGV[1] IS NULL THEN
        RETURN NULL;
    END IF;
    FOR pair IN 1 .. (TG_NARGS - 2) / 2 LOOP
        payload := payload
            || jsonb_build_object(TG_ARGV[2 * pair], changed -> TG_ARGV[2 * pair + 1]);
    END LOOP;
    INSERT INTO live_events (user_id, event_type, payload)
    VALUES ((changed ->> TG_ARGV[1])::INTEGER, TG_ARGV[0], payload);
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

-- Fleets: for their owner only. The target learns of an attack through its
-- notification and of nothing else (FLT-021, ESP-005).
CREATE TRIGGER live_fleet_added AFTER INSERT ON fleets
FOR EACH ROW EXECUTE FUNCTION
    live_row_changed('fleet.changed', 'user_id', 'fleetId', 'id', 'status', 'status');
CREATE TRIGGER live_fleet_changed AFTER UPDATE ON fleets
FOR EACH ROW WHEN (
    OLD.status IS DISTINCT FROM NEW.status
    OR OLD.arrives_at IS DISTINCT FROM NEW.arrives_at
    OR OLD.returns_at IS DISTINCT FROM NEW.returns_at
) EXECUTE FUNCTION
    live_row_changed('fleet.changed', 'user_id', 'fleetId', 'id', 'status', 'status');

CREATE TRIGGER live_research_added AFTER INSERT ON research_queue
FOR EACH ROW EXECUTE FUNCTION live_row_changed('research.changed', 'user_id',
    'orderId', 'id', 'planetId', 'planet_id', 'status', 'status');
CREATE TRIGGER live_research_changed AFTER UPDATE ON research_queue
FOR EACH ROW WHEN (
    OLD.status IS DISTINCT FROM NEW.status OR OLD.end_time IS DISTINCT FROM NEW.end_time
) EXECUTE FUNCTION live_row_changed('research.changed', 'user_id',
    'orderId', 'id', 'planetId', 'planet_id', 'status', 'status');

-- Orders of a planet or moon do not name their owner. The argument is the event.
CREATE OR REPLACE FUNCTION live_order_changed() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (user_id, event_type, payload)
    SELECT site.user_id, TG_ARGV[0], jsonb_build_object(
        'orderId', NEW.id, 'planetId', NEW.planet_id, 'moonId', NEW.moon_id,
        'status', NEW.status)
    FROM (SELECT user_id FROM planets WHERE id = NEW.planet_id AND NEW.moon_id IS NULL
          UNION ALL
          SELECT user_id FROM moons WHERE id = NEW.moon_id) AS site
    WHERE site.user_id IS NOT NULL;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER live_building_added AFTER INSERT ON construction_queue
FOR EACH ROW EXECUTE FUNCTION live_order_changed('building.changed');
CREATE TRIGGER live_building_changed AFTER UPDATE ON construction_queue
FOR EACH ROW WHEN (
    OLD.status IS DISTINCT FROM NEW.status OR OLD.end_time IS DISTINCT FROM NEW.end_time
) EXECUTE FUNCTION live_order_changed('building.changed');
CREATE TRIGGER live_shipyard_added AFTER INSERT ON shipyard_queue
FOR EACH ROW EXECUTE FUNCTION live_order_changed('shipyard.changed');
CREATE TRIGGER live_shipyard_changed AFTER UPDATE ON shipyard_queue
FOR EACH ROW WHEN (
    OLD.status IS DISTINCT FROM NEW.status OR OLD.end_time IS DISTINCT FROM NEW.end_time
    OR OLD.delivered_quantity IS DISTINCT FROM NEW.delivered_quantity
) EXECUTE FUNCTION live_order_changed('shipyard.changed');

-- Messages, circulars and reports, which are in the inbox as well (step 146).
CREATE TRIGGER live_message_received AFTER INSERT ON messages
FOR EACH ROW EXECUTE FUNCTION
    live_row_changed('message.received', 'to_user_id', 'messageId', 'id');

-- A battle also changes planets and rankings of both sides. Its row is large.
CREATE OR REPLACE FUNCTION live_battle_fought() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (user_id, event_type, payload)
    SELECT DISTINCT side.id, 'battle.fought', jsonb_build_object('reportId', NEW.id)
    FROM (VALUES (NEW.attacker_id), (NEW.defender_id)) AS side (id)
    WHERE side.id IS NOT NULL;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER live_battle_fought AFTER INSERT ON combat_reports
FOR EACH ROW EXECUTE FUNCTION live_battle_fought();

-- A row that starts as archived is not for the inbox: it only records that an
-- email or SMS was asked for.
CREATE TRIGGER live_notification_added AFTER INSERT ON notifications
FOR EACH ROW WHEN (NEW.is_archived IS NOT TRUE) EXECUTE FUNCTION
    live_row_changed('notification.created', 'user_id', 'notificationId', 'id');
-- One event for a player who marks a thousand as read.
CREATE OR REPLACE FUNCTION live_notifications_read() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (user_id, event_type)
    SELECT DISTINCT fresh.user_id, 'notification.read'
    FROM fresh JOIN stale ON stale.id = fresh.id
    WHERE fresh.is_read AND stale.is_read IS DISTINCT FROM TRUE;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER live_notifications_read AFTER UPDATE ON notifications
REFERENCING OLD TABLE AS stale NEW TABLE AS fresh
FOR EACH STATEMENT EXECUTE FUNCTION live_notifications_read();

-- The target of missiles learns of them as of a fleet, and of the impact through
-- its inbox, if it may.
CREATE TRIGGER live_missiles_added AFTER INSERT ON missile_attacks
FOR EACH ROW EXECUTE FUNCTION
    live_row_changed('missiles.changed', 'attacker_id', 'attackId', 'id', 'status', 'status');
CREATE TRIGGER live_missiles_changed AFTER UPDATE ON missile_attacks
FOR EACH ROW WHEN (OLD.status IS DISTINCT FROM NEW.status) EXECUTE FUNCTION
    live_row_changed('missiles.changed', 'attacker_id', 'attackId', 'id', 'status', 'status');

CREATE TRIGGER live_trade_added AFTER INSERT ON market_listings
FOR EACH ROW EXECUTE FUNCTION
    live_row_changed('trade.changed', 'seller_id', 'listingId', 'id', 'status', 'status');
CREATE TRIGGER live_trade_changed_seller AFTER UPDATE ON market_listings
FOR EACH ROW WHEN (
    OLD.status IS DISTINCT FROM NEW.status
    OR OLD.goods_delivered IS DISTINCT FROM NEW.goods_delivered
    OR OLD.payment_delivered IS DISTINCT FROM NEW.payment_delivered
) EXECUTE FUNCTION
    live_row_changed('trade.changed', 'seller_id', 'listingId', 'id', 'status', 'status');
CREATE TRIGGER live_trade_changed_buyer AFTER UPDATE ON market_listings
FOR EACH ROW WHEN (
    OLD.status IS DISTINCT FROM NEW.status
    OR OLD.goods_delivered IS DISTINCT FROM NEW.goods_delivered
    OR OLD.payment_delivered IS DISTINCT FROM NEW.payment_delivered
) EXECUTE FUNCTION
    live_row_changed('trade.changed', 'buyer_id', 'listingId', 'id', 'status', 'status');

CREATE TRIGGER live_moon_added AFTER INSERT ON moons
FOR EACH ROW EXECUTE FUNCTION live_row_changed('moon.changed', 'user_id',
    'moonId', 'id', 'planetId', 'planet_id', 'destroyedAt', 'destroyed_at');
CREATE TRIGGER live_moon_changed AFTER UPDATE ON moons
FOR EACH ROW WHEN (OLD.destroyed_at IS DISTINCT FROM NEW.destroyed_at)
EXECUTE FUNCTION live_row_changed('moon.changed', 'user_id',
    'moonId', 'id', 'planetId', 'planet_id', 'destroyedAt', 'destroyed_at');

-- Chat. Who may see a line is decided when it is delivered.
CREATE OR REPLACE FUNCTION live_chat_line() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (chat_channel_id, chat_line_id, event_type, payload)
    VALUES (NEW.channel_id, NEW.id,
            CASE WHEN NEW.is_deleted THEN 'chat.deleted' ELSE 'chat.line' END,
            jsonb_build_object('channelId', NEW.channel_id, 'lineId', NEW.id));
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE TRIGGER live_chat_line_added AFTER INSERT ON chat_messages
FOR EACH ROW EXECUTE FUNCTION live_chat_line();
CREATE TRIGGER live_chat_line_deleted AFTER UPDATE ON chat_messages
FOR EACH ROW WHEN (NEW.is_deleted AND NOT OLD.is_deleted)
EXECUTE FUNCTION live_chat_line();

-- What a player may do in chat, and in which channels.
CREATE TRIGGER live_chat_mute_changed AFTER INSERT OR UPDATE OR DELETE ON chat_restrictions
FOR EACH ROW EXECUTE FUNCTION live_row_changed('chat.mute_changed', 'user_id');
CREATE TRIGGER live_alliance_membership AFTER INSERT OR DELETE ON alliance_members
FOR EACH ROW EXECUTE FUNCTION live_row_changed('alliance.membership_changed', 'user_id');

-- For the gateways themselves: look at the open connections of this player again
-- (RTM-003). Never sent to a window. The check decides, not this row; a cause
-- missing here is found at the next regular check.
CREATE TRIGGER live_session_ended AFTER UPDATE ON auth_sessions
FOR EACH ROW WHEN (
    (OLD.revoked_at IS NULL AND NEW.revoked_at IS NOT NULL) OR NEW.expires_at < OLD.expires_at
) EXECUTE FUNCTION live_row_changed('session.check', 'user_id');
CREATE TRIGGER live_session_removed AFTER DELETE ON auth_sessions
FOR EACH ROW WHEN (OLD.revoked_at IS NULL)
EXECUTE FUNCTION live_row_changed('session.check', 'user_id');
CREATE TRIGGER live_staff_session_ended AFTER DELETE ON staff_sessions
FOR EACH ROW EXECUTE FUNCTION live_row_changed('session.check', 'user_id');
-- A merge raises auth_epoch and then moves the account, but its open connections
-- belong to the universe before that: hence the universe of this moment.
CREATE TRIGGER live_account_changed AFTER UPDATE ON users
FOR EACH ROW WHEN (
    OLD.is_banned IS DISTINCT FROM NEW.is_banned
    OR OLD.auth_epoch IS DISTINCT FROM NEW.auth_epoch
    OR OLD.is_admin IS DISTINCT FROM NEW.is_admin
    OR OLD.privacy_erasure_pending IS DISTINCT FROM NEW.privacy_erasure_pending
    OR OLD.privacy_restriction_active IS DISTINCT FROM NEW.privacy_restriction_active
) EXECUTE FUNCTION live_row_changed('session.check', 'id', 'universeId', 'universe_id');
