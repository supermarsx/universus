-- Advance sleeping workers after commit. Normal turn completion moves the
-- deadline later and must not wake every worker on the shard.
CREATE OR REPLACE FUNCTION notify_bot_changed() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('universus_bot_changed', '');
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS bot_added ON bots;
CREATE TRIGGER bot_added AFTER INSERT ON bots
FOR EACH ROW WHEN (NEW.state IN ('active', 'removing'))
EXECUTE FUNCTION notify_bot_changed();

DROP TRIGGER IF EXISTS bot_rescheduled ON bots;
CREATE TRIGGER bot_rescheduled AFTER UPDATE ON bots
FOR EACH ROW WHEN (NEW.state IN ('active', 'removing') AND (
    OLD.state IS DISTINCT FROM NEW.state OR NEW.next_turn_at < OLD.next_turn_at
    OR OLD.capabilities->'defend' IS DISTINCT FROM NEW.capabilities->'defend'
    OR OLD.active_from_hour IS DISTINCT FROM NEW.active_from_hour
    OR OLD.active_hours IS DISTINCT FROM NEW.active_hours))
EXECUTE FUNCTION notify_bot_changed();

DROP TRIGGER IF EXISTS bot_hours_changed ON universes;
CREATE TRIGGER bot_hours_changed AFTER UPDATE ON universes
FOR EACH ROW WHEN (OLD.state IS DISTINCT FROM NEW.state
    OR OLD.bots_paused IS DISTINCT FROM NEW.bots_paused
    OR OLD.launch_at IS DISTINCT FROM NEW.launch_at
    OR OLD.play_hours IS DISTINCT FROM NEW.play_hours
    OR OLD.game_settings->>'bots.enabled' IS DISTINCT FROM NEW.game_settings->>'bots.enabled')
EXECUTE FUNCTION notify_bot_changed();

DROP TRIGGER IF EXISTS bot_settings_changed ON config_parameters;
CREATE TRIGGER bot_settings_changed AFTER UPDATE ON config_parameters
FOR EACH ROW WHEN (NEW.parameter_key = 'bots.enabled' AND OLD.current_value IS DISTINCT FROM NEW.current_value)
EXECUTE FUNCTION notify_bot_changed();

CREATE OR REPLACE FUNCTION notify_bot_threat() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF EXISTS (SELECT FROM bots WHERE user_id = NEW.target_owner_id AND state = 'active'
               AND COALESCE(capabilities->'defend', 'true'::jsonb) = 'true'::jsonb) THEN
        PERFORM pg_notify('universus_bot_changed', '');
    END IF;
    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS bot_threat_added ON fleets;
CREATE TRIGGER bot_threat_added AFTER INSERT ON fleets
FOR EACH ROW WHEN (NEW.status = 'outbound' AND NEW.target_kind = 'planet'
    AND NEW.mission_type IN ('attack', 'acs_attack', 'acs_join') AND NEW.target_owner_id IS NOT NULL)
EXECUTE FUNCTION notify_bot_threat();

DROP TRIGGER IF EXISTS bot_threat_changed ON fleets;
CREATE TRIGGER bot_threat_changed AFTER UPDATE ON fleets
FOR EACH ROW WHEN (NEW.status = 'outbound' AND NEW.target_kind = 'planet'
    AND NEW.mission_type IN ('attack', 'acs_attack', 'acs_join') AND NEW.target_owner_id IS NOT NULL
    AND (OLD.status IS DISTINCT FROM NEW.status OR OLD.arrives_at IS DISTINCT FROM NEW.arrives_at
        OR OLD.target_owner_id IS DISTINCT FROM NEW.target_owner_id))
EXECUTE FUNCTION notify_bot_threat();

-- A ranking snapshot sees all changes from a transaction together.
CREATE OR REPLACE FUNCTION note_ranking_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT FROM ranking_changes WHERE transaction_id = pg_current_xact_id()) THEN
        INSERT INTO ranking_changes DEFAULT VALUES;
    END IF;
    RETURN NULL;
END;
$$;
