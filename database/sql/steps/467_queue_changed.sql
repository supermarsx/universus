-- Wake queue workers after commit. PostgreSQL combines all notifications with
-- the same channel and payload in one transaction, even for bulk reschedules.
CREATE OR REPLACE FUNCTION notify_gameplay_queue_changed() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('universus_queue_changed', '');
    RETURN NULL;
END;
$$;

-- Row triggers skip empty statements. AFTER UPDATE sees deadlines adjusted by
-- play-clock triggers, even if the statement did not explicitly set them.
DO $$
DECLARE
    queue_name text;
    unit_deadline text;
BEGIN
    FOREACH queue_name IN ARRAY ARRAY['construction_queue', 'research_queue', 'shipyard_queue'] LOOP
        EXECUTE format('DROP TRIGGER IF EXISTS queue_membership_changed ON %I', queue_name);
        EXECUTE format('DROP TRIGGER IF EXISTS queue_schedule_changed ON %I', queue_name);
        EXECUTE format(
            'CREATE TRIGGER queue_membership_changed AFTER INSERT OR DELETE ON %I
             FOR EACH ROW EXECUTE FUNCTION notify_gameplay_queue_changed()', queue_name);

        unit_deadline := CASE WHEN queue_name = 'shipyard_queue'
            THEN 'OR OLD.next_unit_at IS DISTINCT FROM NEW.next_unit_at'
            ELSE '' END;
        EXECUTE format(
            'CREATE TRIGGER queue_schedule_changed AFTER UPDATE ON %I
             FOR EACH ROW WHEN (
                OLD.status IS DISTINCT FROM NEW.status
                OR OLD.start_time IS DISTINCT FROM NEW.start_time
                OR OLD.end_time IS DISTINCT FROM NEW.end_time
                OR OLD.paused_at IS DISTINCT FROM NEW.paused_at
                OR OLD.next_attempt_at IS DISTINCT FROM NEW.next_attempt_at
                OR OLD.refund_state IS DISTINCT FROM NEW.refund_state
                %s
             ) EXECUTE FUNCTION notify_gameplay_queue_changed()', queue_name, unit_deadline);
    END LOOP;
END;
$$;

-- The gateway continues to authorize and read through the live event cursor.
-- No player data or routing information belongs in a wakeup.
CREATE OR REPLACE FUNCTION notify_live_journal_changed() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('universus_live_changed', '');
    RETURN NULL;
END;
$$;
DROP TRIGGER IF EXISTS live_journal_changed ON live_events;
CREATE TRIGGER live_journal_changed AFTER INSERT ON live_events
FOR EACH ROW EXECUTE FUNCTION notify_live_journal_changed();
