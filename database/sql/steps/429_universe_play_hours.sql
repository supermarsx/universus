-- Player entry is a weekly civil-time policy, independent of universe state,
-- registration, and the worker clocks. Existing universes remain unrestricted.
ALTER TABLE universes ADD COLUMN IF NOT EXISTS play_hours JSONB
    CHECK (play_hours IS NULL OR (jsonb_typeof(play_hours) = 'object'
        AND play_hours ?& ARRAY['timeZone','windows']
        AND jsonb_typeof(play_hours->'windows') = 'array'
        AND jsonb_array_length(play_hours->'windows') BETWEEN 1 AND 32));

ALTER TABLE universe_changes DROP CONSTRAINT IF EXISTS universe_changes_action_check;
ALTER TABLE universe_changes ADD CONSTRAINT universe_changes_action_check CHECK (action IN (
    'created', 'seed', 'speed', 'registration', 'announcement', 'state', 'merged',
    'merge_announced', 'merge_started', 'merge_cancelled',
    'access', 'invitation_issued', 'invitation_revoked', 'renamed', 'season', 'description',
    'publish', 'withdraw', 'play_hours'
));

-- NULL means open. Intervals include their starting minute but exclude the end.
-- The extra week covers slots which disappear entirely during a DST jump.
CREATE OR REPLACE FUNCTION universe_next_open_at(schedule JSONB, instant TIMESTAMPTZ)
RETURNS BIGINT LANGUAGE plpgsql STRICT STABLE AS $$
DECLARE
    zone_name TEXT := schedule->>'timeZone';
    wall_now TIMESTAMP := instant AT TIME ZONE zone_name;
    slot RECORD;
    first_utc TIMESTAMPTZ;
    last_utc TIMESTAMPTZ;
    candidate TIMESTAMPTZ;
    earliest TIMESTAMPTZ;
BEGIN
    -- The common path for every authenticated request needs only today's
    -- starts and the after-midnight portion of yesterday's windows.
    IF EXISTS (
        SELECT 1 FROM jsonb_array_elements(schedule->'windows') AS win
        CROSS JOIN LATERAL (SELECT (win->>'start')::time AS begins, (win->>'end')::time AS ends) w
        WHERE (win->'days' @> to_jsonb(extract(isodow FROM wall_now)::int)
               AND wall_now::time >= begins AND (ends < begins OR wall_now::time < ends))
           OR (ends < begins AND wall_now::time < ends
               AND win->'days' @> to_jsonb(extract(isodow FROM wall_now::date - 1)::int))
    ) THEN RETURN NULL; END IF;

    FOR slot IN
        WITH windows AS (
            SELECT win->'days' AS days, (win->>'start')::time AS begins, (win->>'end')::time AS ends
            FROM jsonb_array_elements(schedule->'windows') AS win
        )
        SELECT day + begins AS opens,
               day + ends + CASE WHEN ends < begins THEN interval '1 day' ELSE interval '0' END AS closes
        FROM windows CROSS JOIN (
            SELECT wall_now::date + n AS day FROM generate_series(-1,14) AS n
        ) dates
        WHERE days @> to_jsonb(extract(isodow FROM day)::int)
        ORDER BY opens
    LOOP
        IF slot.closes::date < wall_now::date THEN CONTINUE; END IF;
        -- Obtain both possible UTC offsets around a transition. A wall clock
        -- can skip a whole slot, skip its first part, or repeat its last part.
        first_utc := ((slot.opens - interval '1 day') AT TIME ZONE zone_name) + interval '24 hours';
        last_utc := ((slot.closes + interval '1 day') AT TIME ZONE zone_name) - interval '24 hours';
        IF earliest IS NOT NULL AND first_utc > earliest + interval '24 hours' THEN EXIT; END IF;
        IF last_utc - first_utc = slot.closes - slot.opens THEN
            candidate := first_utc;
        ELSE
            -- Only transition dates need a scan of real minutes. Include both
            -- folds and use the first real minute in an interrupted window.
            SELECT tick INTO candidate
            FROM generate_series(greatest(least(first_utc, last_utc - (slot.closes - slot.opens)),
                                          date_trunc('minute', instant)),
                                 greatest(last_utc, first_utc + (slot.closes - slot.opens)),
                                 interval '1 minute') AS tick
            WHERE tick > instant AND (tick AT TIME ZONE zone_name) >= slot.opens
              AND (tick AT TIME ZONE zone_name) < slot.closes
            LIMIT 1;
        END IF;
        IF candidate > instant AND (earliest IS NULL OR candidate < earliest) THEN
            earliest := candidate;
        END IF;
    END LOOP;
    IF earliest IS NULL THEN RAISE EXCEPTION 'Invalid universe play hours'; END IF;
    RETURN extract(epoch FROM earliest)::bigint;
END;
$$;
