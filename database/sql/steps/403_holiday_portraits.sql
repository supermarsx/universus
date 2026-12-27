-- Restrict new purchases only. Owned portraits remain wearable year-round.
CREATE OR REPLACE FUNCTION portrait_available(item TEXT, at_time TIMESTAMPTZ DEFAULT now())
RETURNS BOOLEAN LANGUAGE SQL STABLE AS $$
 SELECT CASE item
   WHEN 'santa-avatar' THEN m = 12 AND d BETWEEN 24 AND 26
   WHEN 'newyear-avatar' THEN (m = 12 AND d = 31) OR (m = 1 AND d <= 2)
   WHEN 'mother-avatar' THEN m = 5
   WHEN 'father-avatar' THEN m = 6
   ELSE TRUE END
 FROM (SELECT extract(month FROM utc) AS m, extract(day FROM utc) AS d
       FROM (SELECT at_time AT TIME ZONE 'UTC' AS utc) dates) clock
$$;
