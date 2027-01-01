-- Workers re-read the earliest due flight after commit. Empty notifications
-- coalesce in a transaction and carry no fleet, attacker or target details.
CREATE OR REPLACE FUNCTION notify_flight_changed() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('universus_flight_changed', '');
    RETURN NULL;
END;
$$;

-- next_due_fleets also checks retries and resolution lease expiry. Ignore
-- unrelated writes (including attempt bookkeeping) and historical records.
DROP TRIGGER IF EXISTS flight_added ON fleets;
CREATE TRIGGER flight_added AFTER INSERT ON fleets
FOR EACH ROW WHEN (NEW.status IN ('outbound', 'holding', 'returning'))
EXECUTE FUNCTION notify_flight_changed();

DROP TRIGGER IF EXISTS flight_removed ON fleets;
CREATE TRIGGER flight_removed AFTER DELETE ON fleets
FOR EACH ROW WHEN (OLD.status IN ('outbound', 'holding', 'returning'))
EXECUTE FUNCTION notify_flight_changed();

DROP TRIGGER IF EXISTS flight_rescheduled ON fleets;
CREATE TRIGGER flight_rescheduled AFTER UPDATE ON fleets
FOR EACH ROW WHEN (
    (OLD.status IN ('outbound', 'holding', 'returning')
        OR NEW.status IN ('outbound', 'holding', 'returning'))
    AND (OLD.status IS DISTINCT FROM NEW.status
        OR OLD.phase_due_at IS DISTINCT FROM NEW.phase_due_at
        OR OLD.retry_at IS DISTINCT FROM NEW.retry_at
        OR OLD.resolution_expires_at IS DISTINCT FROM NEW.resolution_expires_at)
)
EXECUTE FUNCTION notify_flight_changed();

-- A missile row becomes a report on impact. Later report maintenance must
-- not wake the flight workers.
DROP TRIGGER IF EXISTS flight_added ON missile_attacks;
CREATE TRIGGER flight_added AFTER INSERT ON missile_attacks
FOR EACH ROW WHEN (NEW.status = 'in_flight')
EXECUTE FUNCTION notify_flight_changed();

DROP TRIGGER IF EXISTS flight_removed ON missile_attacks;
CREATE TRIGGER flight_removed AFTER DELETE ON missile_attacks
FOR EACH ROW WHEN (OLD.status = 'in_flight')
EXECUTE FUNCTION notify_flight_changed();

DROP TRIGGER IF EXISTS flight_rescheduled ON missile_attacks;
CREATE TRIGGER flight_rescheduled AFTER UPDATE ON missile_attacks
FOR EACH ROW WHEN (
    (OLD.status = 'in_flight' OR NEW.status = 'in_flight')
    AND (OLD.status IS DISTINCT FROM NEW.status
        OR OLD.arrives_at IS DISTINCT FROM NEW.arrives_at
        OR OLD.retry_at IS DISTINCT FROM NEW.retry_at)
)
EXECUTE FUNCTION notify_flight_changed();
