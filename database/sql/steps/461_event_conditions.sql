-- Sample human players only. Retain the result for fast reads and to keep
-- discovery, reward claims and the production timeline on the same clock.
ALTER TABLE timed_player_events
  ADD COLUMN activation_condition jsonb,
  ADD COLUMN condition_met boolean NOT NULL DEFAULT true;
CREATE INDEX timed_conditions_due ON timed_player_events(universe_id,starts_at,ends_at)
  WHERE activation_condition IS NOT NULL AND enabled AND cancelled_at IS NULL;

CREATE FUNCTION event_matches(world bigint, spec jsonb) RETURNS boolean
LANGUAGE plpgsql STABLE STRICT AS $$
DECLARE
  metric text := spec->>'metric';
  lo bigint := coalesce((spec->>'min')::bigint,0);
  hi bigint := coalesce((spec->>'max')::bigint,9223372036854775807);
  needed bigint := coalesce((spec->>'players')::bigint,1);
  n bigint;
BEGIN
  IF metric='utcHour' THEN
    RETURN extract(hour FROM statement_timestamp() AT TIME ZONE 'UTC') BETWEEN lo AND hi;
  END IF;
  IF metric='population' THEN
    SELECT count(*) INTO n FROM users p WHERE p.universe_id=world
      AND NOT p.is_bot AND p.deleted_at IS NULL AND p.account_status IS DISTINCT FROM 'deleted'
      AND NOT EXISTS (SELECT FROM generated_bots b WHERE b.user_id=p.id);
    RETURN n BETWEEN lo AND hi;
  END IF;
  -- Stop scanning once the required number of matching players is found.
  SELECT count(*) INTO n FROM (
    SELECT 1 FROM users p LEFT JOIN player_scores s ON s.user_id=p.id
    WHERE p.universe_id=world AND NOT p.is_bot AND p.deleted_at IS NULL
      AND p.account_status IS DISTINCT FROM 'deleted'
      AND NOT EXISTS (SELECT FROM generated_bots b WHERE b.user_id=p.id)
      AND CASE metric WHEN 'total' THEN coalesce(s.total_score,0)
                      WHEN 'economy' THEN coalesce(s.economy_score,0)
                      WHEN 'research' THEN coalesce(s.research_score,0)
                      WHEN 'military' THEN coalesce(s.military_score,0)
          END BETWEEN lo AND hi
    LIMIT needed
  ) matches;
  RETURN n>=needed;
END $$;

CREATE FUNCTION initial_event_condition() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF NEW.activation_condition IS NULL THEN RETURN NEW; END IF;
  IF TG_OP='UPDATE' AND OLD.condition_met AND NEW.activation_condition->>'latch'='true' THEN
    RETURN NEW;
  END IF;
  NEW.condition_met := NEW.enabled AND NEW.starts_at<=statement_timestamp()
     AND NEW.ends_at>statement_timestamp() AND event_matches(NEW.universe_id,NEW.activation_condition);
  RETURN NEW;
END $$;
CREATE TRIGGER initial_event_condition BEFORE INSERT OR UPDATE OF enabled
  ON timed_player_events FOR EACH ROW EXECUTE FUNCTION initial_event_condition();

CREATE FUNCTION refresh_event_conditions() RETURNS bigint LANGUAGE plpgsql AS $$
DECLARE n bigint;
BEGIN
  IF NOT pg_try_advisory_xact_lock(hashtextextended('universus:event_conditions',0)) THEN RETURN 0; END IF;
  WITH due AS MATERIALIZED (
    SELECT id,universe_id,activation_condition FROM timed_player_events
    WHERE activation_condition IS NOT NULL AND enabled AND cancelled_at IS NULL
      AND starts_at<=statement_timestamp() AND ends_at>statement_timestamp()
      AND NOT (condition_met AND coalesce(activation_condition->>'latch','false')='true')
    ORDER BY id FOR NO KEY UPDATE SKIP LOCKED
  ), decisions AS MATERIALIZED (
    SELECT universe_id,activation_condition,event_matches(universe_id,activation_condition) AS met
    FROM (SELECT DISTINCT universe_id,activation_condition FROM due) specs
  )
  UPDATE timed_player_events e SET condition_met=d.met FROM due a JOIN decisions d
    USING (universe_id,activation_condition)
  WHERE e.id=a.id AND e.condition_met<>d.met;
  GET DIAGNOSTICS n=ROW_COUNT;
  RETURN n;
END $$;

CREATE OR REPLACE FUNCTION track_event_rules() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE boundary timestamptz := statement_timestamp();
BEGIN
  IF TG_OP='UPDATE' AND NEW.enabled=OLD.enabled AND NEW.condition_met=OLD.condition_met
      AND NEW.cancelled_at IS NOT DISTINCT FROM OLD.cancelled_at THEN RETURN NEW; END IF;
  IF NEW.rule_overrides<>'{}' THEN
    IF NEW.enabled AND NEW.cancelled_at IS NULL AND NEW.condition_met THEN
      IF NEW.ends_at<=boundary THEN RAISE EXCEPTION 'event has expired'; END IF;
      INSERT INTO event_rule_periods(universe_id,event_id,rule_overrides,starts_at,ends_at)
      VALUES (NEW.universe_id,NEW.id,NEW.rule_overrides,greatest(NEW.starts_at,boundary),NEW.ends_at);
    ELSE
      DELETE FROM event_rule_periods WHERE event_id=NEW.id AND starts_at>=boundary;
      UPDATE event_rule_periods SET ends_at=boundary WHERE event_id=NEW.id AND ends_at>boundary;
    END IF;
  END IF;
  PERFORM live_universe_changed(NEW.universe_id);
  RETURN NEW;
END $$;
DROP TRIGGER timed_rule_activation ON timed_player_events;
CREATE TRIGGER timed_rule_activation AFTER INSERT OR UPDATE OF enabled,cancelled_at,condition_met
  ON timed_player_events FOR EACH ROW EXECUTE FUNCTION track_event_rules();
