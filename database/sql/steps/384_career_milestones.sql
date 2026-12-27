-- Four ranks per track. The middle of a track can fall between existing
-- thresholds, but no two achievements pay for the same statistic and target.
-- Reuse the artwork and translated titles of the corresponding base goals.
CREATE TEMPORARY TABLE career_milestones ON COMMIT DROP AS
SELECT 'career_' || icon || '_' || rank AS code,
       title || ' ' || (ARRAY['I','II','III','IV'])[rank] AS name,
       replace(task,'#',targets[rank]::text) || '.' AS description,
       stat, category, targets[rank]::bigint AS threshold, rank,
       base_points + 5 * (rank - 1) AS points,
       (ARRAY[supply,speed,supply])[rank] AS effect,
       (ARRAY[3,3,5])[rank] AS percent,
       (ARRAY[4,6,12])[rank] AS hours
FROM (VALUES
    ('pathfinder','expeditions_completed','Pathfinder','Complete # expeditions',
     ARRAY[2,5,10,20],'exploration',10,'deuterium','research_time'),
    ('eyes_in_the_dark','espionage_successes','Eyes in the Dark','Obtain # espionage reports',
     ARRAY[3,10,20,40],'exploration',10,'crystal','unit_time'),
    ('battle_hardened','battles_won','Battle Hardened','Win # battles',
     ARRAY[125,200,400,800],'combat',45,'metal','unit_time'),
    ('first_war_won','alliance_wars_won','Common Cause','Win # alliance wars',
     ARRAY[2,4,6,8],'social',15,'deuterium','building_time'),
    ('arsenal','units_built','Arsenal','Build # units',
     ARRAY[20000,35000,50000,100000],'economy',45,'crystal','unit_time'),
    ('metal_empire','metal_produced','Metal Empire','Produce # metal',
     ARRAY[150000000,200000000,350000000,500000000],'economy',45,'metal','building_time')
) AS tracks(icon,stat,title,task,targets,category,base_points,supply,speed)
CROSS JOIN generate_series(1,4) AS rank;

-- Separate reward identities keep each timed perk independently auditable.
-- The fourth rank grants a permanent profile badge instead of a modifier.
INSERT INTO rewards (code,name,description,reward_type,value,effect,duration_hours)
SELECT code,name,description,'booster',percent,effect,hours
FROM career_milestones WHERE rank < 4 ORDER BY code
ON CONFLICT (code) DO NOTHING;

INSERT INTO badges (code,name,description)
SELECT code,name,description FROM career_milestones WHERE rank = 4 ORDER BY code
ON CONFLICT (code) DO NOTHING;

INSERT INTO achievements (code,name,description,points,badge_id,reward_id,is_secret,
                          category,tier,stat,threshold,sort_order)
SELECT m.code,m.name,m.description,m.points,b.id,r.id,FALSE,m.category,
       CASE WHEN m.points >= 60 THEN 'platinum' WHEN m.points >= 40 THEN 'gold'
            WHEN m.points >= 20 THEN 'silver' ELSE 'bronze' END,
       m.stat,m.threshold,1200 + row_number() OVER (ORDER BY m.stat,m.rank)
FROM career_milestones AS m
LEFT JOIN rewards AS r ON m.rank < 4 AND r.code = m.code
LEFT JOIN badges AS b ON m.rank = 4 AND b.code = m.code
ORDER BY m.stat,m.rank
ON CONFLICT (code) DO NOTHING;
