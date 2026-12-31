-- Keep step 461's population and player eligibility rules in one place.
-- Its insert trigger and refresh worker both call event_matches, and latch
-- only the aggregate result stored on the event.
ALTER FUNCTION event_matches(bigint, jsonb) RENAME TO event_leaf_matches;

CREATE FUNCTION event_matches(world bigint, spec jsonb) RETURNS boolean
LANGUAGE plpgsql STABLE STRICT AS $$
DECLARE
  combine_all boolean;
  leaf jsonb;
BEGIN
  IF NOT (spec ? 'conditions' OR spec ? 'mode') THEN
    RETURN event_leaf_matches(world, spec);
  END IF;
  IF coalesce(spec->>'mode', '') NOT IN ('all', 'any')
     OR jsonb_typeof(spec->'conditions') IS DISTINCT FROM 'array'
     OR spec ? 'metric' THEN RETURN false; END IF;
  IF jsonb_array_length(spec->'conditions') NOT BETWEEN 2 AND 8
     OR EXISTS (
       SELECT FROM jsonb_array_elements(spec->'conditions') AS child(item)
       WHERE item ? 'conditions' OR item ? 'mode'
         OR coalesce(item->>'latch', 'false') <> 'false'
         OR coalesce(item->>'metric', '') NOT IN ('population','utcHour','total','economy','military','research')
     ) THEN RETURN false; END IF;

  -- Each score threshold counts its own eligible players. Stop once a
  -- single result settles the group to avoid additional population scans.
  combine_all := spec->>'mode' = 'all';
  FOR leaf IN SELECT value FROM jsonb_array_elements(spec->'conditions') LOOP
    IF event_leaf_matches(world, leaf) <> combine_all THEN
      RETURN NOT combine_all;
    END IF;
  END LOOP;
  RETURN combine_all;
END $$;
