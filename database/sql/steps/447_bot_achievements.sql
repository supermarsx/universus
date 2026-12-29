-- Achievement events have always accumulated for computer players. Wake
-- the normal award worker once for those with recorded history, rather than
-- replaying events, creating fictional progress, or duplicating ledger logic.
ALTER TABLE bots ADD COLUMN IF NOT EXISTS achievement_recheck BOOLEAN NOT NULL DEFAULT FALSE;

CREATE OR REPLACE FUNCTION default_bot_profile_capabilities() RETURNS TRIGGER
LANGUAGE plpgsql SET search_path = public, pg_temp AS $$
BEGIN
    -- Supplied values win, including independent explicit opt-outs.
    NEW.capabilities := '{"badges":true,"avatar":true}'::jsonb || NEW.capabilities;
    IF NOT (NEW.capabilities @> '{"badges":true}') THEN
        NEW.achievement_recheck := FALSE;
    ELSIF TG_OP = 'UPDATE' AND NOT (OLD.capabilities @> '{"badges":true}') THEN
        NEW.achievement_recheck := TRUE;
    END IF;
    RETURN NEW;
END $$;

DROP TRIGGER IF EXISTS bot_profile_defaults ON bots;
CREATE TRIGGER bot_profile_defaults BEFORE INSERT OR UPDATE OF capabilities ON bots
    FOR EACH ROW EXECUTE FUNCTION default_bot_profile_capabilities();

UPDATE bots b
   SET capabilities = '{"badges":true,"avatar":true}'::jsonb || b.capabilities,
       achievement_recheck = TRUE
 WHERE b.state IN ('active', 'paused')
   AND (NOT (b.capabilities ?& ARRAY['badges','avatar'])
        OR (b.capabilities @> '{"badges":true}' AND EXISTS
            (SELECT 1 FROM player_statistics s WHERE s.user_id = b.user_id)));

CREATE INDEX IF NOT EXISTS bots_achievement_recheck ON bots (user_id)
    WHERE achievement_recheck AND state = 'active';
