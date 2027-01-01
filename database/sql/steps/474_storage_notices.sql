INSERT INTO notification_types
    (type_name,category,description,default_priority,icon,is_mandatory,outbound_category,email_allowed,sms_allowed)
VALUES
    ('storage_near_full','resource','Storage reached 90% capacity',2,'building',FALSE,NULL,FALSE,FALSE),
    ('storage_full','resource','Storage reached capacity',3,'building',FALSE,NULL,FALSE,FALSE)
ON CONFLICT(type_name) DO NOTHING;

-- Three two-bit bands, in metal, crystal, deuterium order. The scheduler
-- reads only due planets and uses the same production projection as the UI.
ALTER TABLE planets ADD COLUMN IF NOT EXISTS storage_bands smallint NOT NULL DEFAULT 0;
ALTER TABLE planets ADD COLUMN IF NOT EXISTS storage_due timestamptz NOT NULL DEFAULT now();
CREATE INDEX IF NOT EXISTS idx_planet_storage_due ON planets(storage_due,id) WHERE user_id IS NOT NULL;

CREATE OR REPLACE FUNCTION reschedule_storage_check() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF OLD.user_id IS DISTINCT FROM NEW.user_id THEN
        NEW.storage_bands := 0;
    END IF;
    NEW.storage_due := LEAST(NEW.storage_due,statement_timestamp());
    RETURN NEW;
END;
$$;
DROP TRIGGER IF EXISTS stock_changed ON planets;
CREATE TRIGGER stock_changed BEFORE UPDATE ON planets FOR EACH ROW
WHEN (NEW.user_id IS DISTINCT FROM OLD.user_id
    OR (NEW.last_resource_update IS NOT DISTINCT FROM OLD.last_resource_update
        AND (NEW.metal,NEW.crystal,NEW.deuterium) IS DISTINCT FROM (OLD.metal,OLD.crystal,OLD.deuterium))
    OR (NEW.metal_storage,NEW.crystal_storage,NEW.deuterium_tank,NEW.metal_mine,NEW.crystal_mine,
        NEW.deuterium_synthesizer,NEW.solar_plant,NEW.fusion_reactor,NEW.solar_satellite,NEW.excavator)
        IS DISTINCT FROM
       (OLD.metal_storage,OLD.crystal_storage,OLD.deuterium_tank,OLD.metal_mine,OLD.crystal_mine,
        OLD.deuterium_synthesizer,OLD.solar_plant,OLD.fusion_reactor,OLD.solar_satellite,OLD.excavator))
EXECUTE FUNCTION reschedule_storage_check();
