-- How long somebody still waits at a limit such as "three in a day".

-- Seconds until `seconds` after `start` are over. Zero or less if they are, and
-- NULL without a start. Never more than `seconds`: a start can lie ahead of the
-- clock by a moment, because launch times are rounded to the second and because
-- the clock can be set back.
CREATE OR REPLACE FUNCTION seconds_left(start TIMESTAMPTZ, seconds BIGINT)
RETURNS BIGINT
LANGUAGE sql
VOLATILE
STRICT
AS $$
    SELECT LEAST(
        seconds,
        CEIL(EXTRACT(EPOCH FROM start + seconds * INTERVAL '1 second' - clock_timestamp()))::BIGINT
    )
$$;
