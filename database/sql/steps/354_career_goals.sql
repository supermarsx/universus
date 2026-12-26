-- Eight milestones per career. Independent ids preserve the once-only
-- award ledger, including when a single event crosses multiple thresholds.
CREATE TEMPORARY TABLE career_goals ON COMMIT DROP AS
SELECT 'career_' || icon || '_' || level AS code,
       title || ' ' || (ARRAY['I','II','III','IV','V','VI','VII','VIII'])[level] AS name,
       replace(task,'#',targets[level]::text) || '.' AS description,
       stat, category, targets[level]::bigint AS threshold, effect, level
FROM (VALUES
    ('fleet_commander','fleets_sent','Flight controller','Send # fleets',ARRAY[5,15,35,75,150,300,600,1500],'exploration','unit_time'),
    ('deep_space_veteran','expeditions_completed','Beyond the rim','Complete # expeditions',ARRAY[3,7,15,30,75,125,250,500],'exploration','research_time'),
    ('spymaster','espionage_successes','Signal intelligence','Obtain # espionage reports',ARRAY[5,15,30,60,125,250,500,1000],'exploration','research_time'),
    ('first_colony','colonies_founded','Frontier settlements','Found # colonies',ARRAY[2,3,4,5,6,7,9,10],'exploration','building_time'),
    ('million_metal','metal_produced','Steelworks','Produce # metal',ARRAY[25000,100000,500000,2500000,10000000,25000000,50000000,250000000],'economy','building_time'),
    ('crystal_cutter','crystal_produced','Prism foundry','Produce # crystal',ARRAY[15000,60000,250000,750000,5000000,15000000,50000000,125000000],'economy','research_time'),
    ('deuterium_refiner','deuterium_produced','Isotope separation','Produce # deuterium',ARRAY[5000,20000,100000,250000,1000000,5000000,15000000,50000000],'economy','unit_time'),
    ('architect','highest_building_level','Civil engineering','Raise a building to level #',ARRAY[3,7,10,12,18,21,24,27],'economy','building_time'),
    ('scholar','highest_research_level','Scientific method','Reach level # in a technology',ARRAY[2,4,6,8,11,13,15,18],'economy','research_time'),
    ('shipwright','units_built','Assembly line','Build # units',ARRAY[10,50,250,500,1000,2500,5000,15000],'economy','unit_time'),
    ('merchant','trades_completed','Free port','Complete # trades',ARRAY[3,6,12,25,40,75,125,200],'economy','building_time'),
    ('first_victory','battles_won','Fleet tactics','Win # battles',ARRAY[3,7,15,30,60,150,300,600],'combat','unit_time'),
    ('iron_wall','defences_won','Last line','Win # defensive battles',ARRAY[1,3,5,8,15,30,60,100],'combat','research_time')
) AS tracks(icon,stat,title,task,targets,category,effect)
CROSS JOIN generate_series(1,8) AS level;

-- Ranks alternate collectible profile badges with short, non-currency perks.
INSERT INTO badges (code,name,description)
SELECT code,name,description FROM career_goals WHERE level % 2 = 1 ORDER BY code
ON CONFLICT (code) DO NOTHING;
INSERT INTO rewards (code,name,description,reward_type,value,effect,duration_hours)
SELECT code,name,description,'booster',1+level/2,effect,level
FROM career_goals WHERE level % 2 = 0 ORDER BY code
ON CONFLICT (code) DO NOTHING;

INSERT INTO achievements (code,name,description,points,badge_id,reward_id,is_secret,
                          category,tier,stat,threshold,sort_order)
SELECT g.code,g.name,g.description,g.level*5,b.id,r.id,FALSE,g.category,
       (ARRAY['bronze','silver','gold','platinum'])[(g.level+1)/2],
       g.stat,g.threshold,1000+row_number() OVER (ORDER BY g.stat,g.level)
FROM career_goals AS g
LEFT JOIN rewards AS r ON r.code=g.code
LEFT JOIN badges AS b ON b.code=g.code
ORDER BY g.stat,g.level
ON CONFLICT (code) DO NOTHING;
