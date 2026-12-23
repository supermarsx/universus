-- The page of an alliance depot follows the ships that hold at the planet.

-- Another player's fleet began or ended its stay, or stays longer. Only the
-- owner of the planet is told; the owner of the fleet has fleet.changed.
CREATE OR REPLACE FUNCTION live_depot_changed() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (user_id, event_type, payload)
    SELECT planet.user_id, 'depot.changed', jsonb_build_object('planetId', planet.id)
    FROM planets AS planet
    WHERE planet.id = NEW.target_planet_id AND planet.user_id <> NEW.user_id;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE OR REPLACE TRIGGER live_depot_changed AFTER UPDATE OF status, returns_at ON fleets
FOR EACH ROW WHEN (
    NEW.mission_type = 'acs_defend'
    AND ((OLD.status = 'holding') IS DISTINCT FROM (NEW.status = 'holding')
         OR (NEW.status = 'holding' AND OLD.returns_at IS DISTINCT FROM NEW.returns_at))
) EXECUTE FUNCTION live_depot_changed();
