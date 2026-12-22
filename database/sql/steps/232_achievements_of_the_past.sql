-- Migration 232: what players did before step 161 counts as well (ACH-014)
--
-- For databases that were in use. The sources are named as the triggers name
-- them, so nothing counts twice. Production was not recorded and starts at zero.
INSERT INTO player_events (user_id, stat, source, amount, created_at)
SELECT user_id, 'fleets_sent', 'fleet:' || id, 1, departed_at FROM fleets
WHERE status <> 'legacy_unclassified' AND mission_type NOT IN ('trade', 'treasury')
UNION ALL
SELECT user_id, 'expeditions_completed', 'fleet:' || id, 1, departed_at FROM fleets
WHERE status = 'completed' AND mission_type = 'expedition' AND recalled_at IS NULL
UNION ALL
SELECT user_id, 'long_expeditions', 'fleet:' || id, 1, departed_at FROM fleets
WHERE status = 'completed' AND mission_type = 'expedition' AND recalled_at IS NULL
  AND hold_seconds >= 172800
UNION ALL
SELECT CASE winner WHEN 'attacker' THEN attacker_id ELSE defender_id END,
       'battles_won', 'battle:' || id, 1, fought_at
FROM combat_reports
WHERE winner IN ('attacker', 'defender') AND attacker_id IS DISTINCT FROM defender_id
  AND CASE winner WHEN 'attacker' THEN attacker_id ELSE defender_id END IS NOT NULL
UNION ALL
SELECT defender_id, 'defences_won', 'battle:' || id, 1, fought_at FROM combat_reports
WHERE winner = 'defender' AND attacker_id IS DISTINCT FROM defender_id AND defender_id IS NOT NULL
UNION ALL
SELECT spy_id, 'espionage_successes', 'espionage:' || id, 1, created_at FROM espionage_reports
UNION ALL
SELECT planet.user_id, 'colonies_founded', 'planet:' || planet.id, 1, planet.created_at
FROM planets AS planet
WHERE EXISTS (SELECT 1 FROM planets AS home
              WHERE home.user_id = planet.user_id AND home.id < planet.id)
UNION ALL
SELECT user_id, 'moons_gained', 'moon:' || id, 1, created_at FROM moons
UNION ALL
SELECT COALESCE(moon.user_id, planet.user_id), 'highest_building_level', 'building:' || queue.id,
       queue.level, COALESCE(queue.completed_at, queue.end_time)
FROM construction_queue AS queue
LEFT JOIN moons AS moon ON moon.id = queue.moon_id
LEFT JOIN planets AS planet ON planet.id = queue.planet_id
-- What staff set took no time.
WHERE queue.status = 'completed' AND queue.level > 0 AND queue.end_time > queue.start_time
  AND COALESCE(moon.user_id, planet.user_id) IS NOT NULL
UNION ALL
SELECT user_id, 'highest_research_level', 'research:' || id, level,
       COALESCE(completed_at, end_time)
FROM research_queue WHERE status = 'completed' AND level > 0
UNION ALL
SELECT COALESCE(moon.user_id, planet.user_id), 'units_built',
       'units:' || queue.id || ':' || queue.delivered_quantity, queue.delivered_quantity,
       COALESCE(queue.completed_at, queue.start_time)
FROM shipyard_queue AS queue
LEFT JOIN moons AS moon ON moon.id = queue.moon_id
LEFT JOIN planets AS planet ON planet.id = queue.planet_id
WHERE queue.delivered_quantity > 0 AND COALESCE(moon.user_id, planet.user_id) IS NOT NULL
  AND NOT EXISTS (SELECT 1 FROM player_events AS known
                  WHERE known.stat = 'units_built'
                    AND split_part(known.source, ':', 2) = queue.id::TEXT)
UNION ALL
SELECT trader.id, 'trades_completed', 'trade:' || listing.id, 1, listing.ended_at
FROM market_listings AS listing
CROSS JOIN LATERAL (VALUES (listing.seller_id), (listing.buyer_id)) AS trader (id)
WHERE listing.status = 'completed' AND trader.id IS NOT NULL
UNION ALL
SELECT user_id, 'alliances_joined', 'alliance:' || alliance_id, 1, joined_at FROM alliance_members
UNION ALL
SELECT part.user_id, 'alliance_wars_won', 'war:' || part.war_id, 1, war.ended_at
FROM war_participants AS part
JOIN alliance_wars AS war ON war.id = part.war_id
WHERE war.status = 'ended' AND war.winner_alliance_id = part.alliance_id
ON CONFLICT (user_id, stat, source) DO NOTHING;

-- Colonies that were given up, for the recount of scores: their colony ships
-- keep their points.
INSERT INTO player_events (user_id, stat, source, amount)
SELECT user_id, 'colonies_founded', 'abandoned:' || id, 1 FROM planet_abandonments
WHERE NOT EXISTS (SELECT 1 FROM player_events AS known
                  WHERE known.user_id = planet_abandonments.user_id
                    AND known.stat = 'colonies_founded'
                    AND known.source = 'planet:' || planet_abandonments.planet_id)
ON CONFLICT (user_id, stat, source) DO NOTHING;
