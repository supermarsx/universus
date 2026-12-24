-- The picture of a planet shows the debris at its position (IMG-020).

-- The owner of the planet there is told when a field appears, grows, shrinks or
-- is gone, whoever fought or harvested. The galaxy shows the same field to
-- everybody (DEB-005), and the event has no amounts and does not say who it was.
CREATE OR REPLACE FUNCTION live_debris_changed() RETURNS TRIGGER AS $$
BEGIN
    INSERT INTO live_events (user_id, event_type, payload)
    SELECT planet.user_id, 'debris.changed', jsonb_build_object('planetId', planet.id)
    FROM planets AS planet
    WHERE planet.universe_id = NEW.universe_id AND planet.galaxy = NEW.galaxy
      AND planet.system = NEW.system AND planet.position = NEW.position
      AND planet.user_id IS NOT NULL;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;
CREATE OR REPLACE TRIGGER live_debris_added AFTER INSERT ON debris_fields
FOR EACH ROW EXECUTE FUNCTION live_debris_changed();
CREATE OR REPLACE TRIGGER live_debris_changed AFTER UPDATE OF metal, crystal, deuterium ON debris_fields
FOR EACH ROW WHEN (
    (OLD.metal, OLD.crystal, OLD.deuterium) IS DISTINCT FROM (NEW.metal, NEW.crystal, NEW.deuterium)
) EXECUTE FUNCTION live_debris_changed();
