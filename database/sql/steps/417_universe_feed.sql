-- Only opaque, universe-specific IDs of current notices are retained.
-- No copies of targeted message content or recipients.
ALTER TABLE users ADD COLUMN IF NOT EXISTS universe_feed_seen TEXT[] NOT NULL DEFAULT '{}';

-- Keep only public versions, never staff identity, unpublished drafts or
-- audit payloads. Removing the announcement retracts the entire bulletin.
ALTER TABLE universes ADD COLUMN IF NOT EXISTS announcement_history JSONB NOT NULL DEFAULT '[]';
CREATE OR REPLACE FUNCTION remember_universe_announcement() RETURNS trigger
LANGUAGE plpgsql SET search_path = public, pg_temp AS $$
BEGIN
    IF NEW.announcement IS NULL OR NEW.announcement = '{}'::jsonb THEN
        NEW.announcement_history := '[]'::jsonb;
    ELSIF TG_OP = 'INSERT' OR OLD.announcement IS DISTINCT FROM NEW.announcement THEN
        NEW.announcement_history := jsonb_build_array(jsonb_build_object(
            'message', NEW.announcement, 'startsAt', unix_seconds(clock_timestamp()),
            'version', clock_timestamp())) || (NEW.announcement_history - 99);
    END IF;
    RETURN NEW;
END $$;
DROP TRIGGER IF EXISTS publish_universe_announcement ON universes;
CREATE TRIGGER publish_universe_announcement BEFORE INSERT OR UPDATE OF announcement ON universes
FOR EACH ROW EXECUTE FUNCTION remember_universe_announcement();

-- Already published when this step runs. Avoid inventing a publication date.
UPDATE universes SET announcement_history = jsonb_build_array(jsonb_build_object(
    'message', announcement, 'startsAt', NULL))
WHERE announcement IS NOT NULL AND announcement <> '{}'::jsonb AND announcement_history = '[]';
