INSERT INTO cosmetics (code,kind,rarity,name,description,style,price,position,matrix_level)
SELECT code,'avatar',rarity,title,title,code,price,sort_order,needed
FROM (VALUES
    ('blackhole-avatar', 'epic', 'Event Horizon', 800, 85, NULL),
    ('fighter-avatar', 'common', 'Interceptor', 300, 86, NULL),
    ('ocean-avatar', 'rare', 'Ocean World', 500, 87, NULL),
    ('commander-avatar', 'legendary', 'Fleet Commander', 1200, 88, 4),
    ('uwu-avatar', 'rare', 'UwU', 500, 89, 2),
    ('lonely-avatar', 'epic', 'Forever Alone', 800, 90, 3),
    ('boss-avatar', 'rare', 'Office Outlaw', 500, 91, NULL),
    ('fans-avatar', 'common', 'Only Fans', 300, 92, NULL),
    ('santa-avatar', 'rare', 'Santa in Orbit', 500, 93, NULL),
    ('mother-avatar', 'rare', 'Mother and Child', 500, 94, NULL),
    ('father-avatar', 'rare', 'Father and Son', 500, 95, NULL),
    ('newyear-avatar', 'rare', 'New Year', 500, 96, NULL)
) AS portraits(code,rarity,title,price,sort_order,needed)
ON CONFLICT (code) DO NOTHING;

-- Annual UTC sale windows only limit new purchases. Ownership never expires.
CREATE OR REPLACE FUNCTION portrait_available(item TEXT, at_time TIMESTAMPTZ DEFAULT now())
RETURNS BOOLEAN LANGUAGE SQL STABLE AS $$
 SELECT CASE item
   WHEN 'santa-avatar' THEN m=12
   WHEN 'mother-avatar' THEN m=5
   WHEN 'father-avatar' THEN m=6
   WHEN 'newyear-avatar' THEN m=12 OR m=1
   ELSE TRUE END
 FROM (SELECT extract(month FROM at_time AT TIME ZONE 'UTC') AS m) clock
$$;
