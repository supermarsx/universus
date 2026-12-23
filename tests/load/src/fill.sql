-- A universe that people have played in for seven months. :players and :history
-- are numbers put in by world.rs. Applied before the ledger starts, so what is
-- made here is the stock that the ledger begins with.
--
-- Every tenth player is a veteran with a high level, every third a beginner, as
-- in a real universe: a few large accounts and many small ones.

SET session_replication_role = replica;

CREATE TEMP TABLE load_new AS
SELECT n, CASE WHEN n % 10 = 0 THEN 22 + n % 7 WHEN n % 3 = 0 THEN 4 + n % 5 ELSE 11 + n % 9 END
       AS level
FROM generate_series(1, :players) AS n;

-- Dark Matter only comes through its ledger, whose triggers have to work.
SET session_replication_role = origin;
INSERT INTO users (username, email, password_hash, universe_id, is_admin, is_banned,
                   email_verified, email_verified_at, created_at)
SELECT 'Load' || n, 'load' || n || '@example.test', ':password_hash', 1, FALSE, FALSE,
       TRUE, now() - INTERVAL '200 days', now() - INTERVAL '210 days'
FROM load_new ORDER BY n;
INSERT INTO account_terms_acceptances (user_id, terms_version, minimum_age, accepted_at)
SELECT id, 'load-v1', 16, now() - INTERVAL '210 days' FROM users WHERE username LIKE 'Load%'
ON CONFLICT DO NOTHING;
ALTER TABLE load_new ADD COLUMN user_id INTEGER;
UPDATE load_new SET user_id = users.id FROM users WHERE users.username = 'Load' || load_new.n;
CREATE UNIQUE INDEX ON load_new (n);
CREATE UNIQUE INDEX ON load_new (user_id);
INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind, reference)
SELECT 1, user_id, 1500, 0, 'registration', 'registration' FROM load_new ORDER BY n;
INSERT INTO dark_matter_ledger (universe_id, user_id, amount, balance_after, kind, reason, staff_id)
SELECT 1, user_id, 20000, 0, 'admin', 'load run', NULL FROM load_new WHERE n % 4 = 0 ORDER BY n;
SET session_replication_role = replica;

-- The points follow from what is owned: world.rs has the game count them.
INSERT INTO player_scores (user_id, total_score, economy_score, research_score, military_score)
SELECT user_id, 0, 0, 0, 0 FROM load_new ON CONFLICT (user_id) DO NOTHING;
INSERT INTO research (user_id, energy_technology, laser_technology, ion_technology,
                      hyperspace_technology, combustion_drive, impulse_drive, hyperspace_drive,
                      espionage_technology, computer_technology, astrophysics,
                      weapons_technology, shielding_technology, armor_technology)
SELECT user_id, 3 + level / 2, 2 + level / 2, level / 3, level / 3, 6 + level / 4, 4 + level / 4,
       level / 3, 4 + level / 3, 8 + level / 3, 3 + level / 3, level / 2, level / 2, level / 2
FROM load_new ON CONFLICT (user_id) DO NOTHING;

-- Three homes in a system, and up to three colonies beside each of them. The
-- triggers of the game give each planet its kind and picture.
SET session_replication_role = origin;
INSERT INTO planets
    (user_id, universe_id, name, galaxy, system, position, metal, crystal, deuterium, energy,
     last_resource_update, metal_mine, crystal_mine, deuterium_synthesizer, solar_plant,
     fusion_reactor, metal_storage, crystal_storage, deuterium_tank, robotics_factory, shipyard,
     research_lab, alliance_depot, missile_silo, space_dock, nanite_factory,
     small_cargo, large_cargo, light_fighter, heavy_fighter, cruiser, battleship, recycler,
     espionage_probe, colony_ship, bomber, solar_satellite, deathstar,
     rocket_launcher, light_laser, heavy_laser, gauss_cannon,
     anti_ballistic_missile, interplanetary_missile, created_at)
SELECT user_id, 1, CASE WHEN colony = 0 THEN 'Home ' ELSE 'Colony ' END || n || '-' || colony,
       1 + (n - 1) / 1497, 1 + (n - 1) / 3 % 499,
       CASE WHEN colony < 3 THEN 4 + 3 * ((n - 1) % 3) + colony ELSE 13 + (n - 1) % 3 END,
       200000 * grown, 150000 * grown, 100000 * grown, 0, now() - INTERVAL '3 hours',
       level, GREATEST(level - 2, 1), GREATEST(level - 4, 1), level + 2,
       level / 4, 6 + level / 4, 6 + level / 4, 6 + level / 4, LEAST(level, 10), 8 + level / 5,
       LEAST(level, 10) + 1, 2, 4, 3, level / 12,
       60 * grown, 20 * grown, 80 * grown, 20 * grown, 12 * grown, 4 * grown, 10 * grown,
       20 * grown, 1, grown - 1, 5 * grown, CASE WHEN n % 5 = 3 THEN 3 ELSE 0 END,
       60 * grown, 40 * grown, 8 * grown, 2 * grown, 5, 5,
       now() - INTERVAL '200 days'
FROM (SELECT load_new.*, colony, 1 + level / 6 AS grown
      FROM load_new CROSS JOIN LATERAL generate_series(0, n % 4) AS colony) AS sites
ORDER BY n, colony;

INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields, lunar_base,
                   sensor_phalanx, jump_gate, metal, crystal, deuterium, small_cargo,
                   large_cargo, light_fighter, last_resource_update)
SELECT planets.id, planets.user_id, 1, 'Moon', 8000, 12, 4, 4, 2, 100000, 100000, 300000,
       30, 10, 40, now()
FROM planets JOIN load_new USING (user_id)
WHERE load_new.n % 5 = 3 AND planets.position < 12;

-- Alliances of twenty members.
INSERT INTO alliances (name, tag, description, founder_id, is_recruiting, created_at,
                       metal_treasury, crystal_treasury, deuterium_treasury,
                       treasury_galaxy, treasury_system)
SELECT 'Load Alliance ' || n / 20, 'L' || n / 20, 'We play a lot.', user_id, TRUE,
       now() - INTERVAL '190 days', 5000000, 5000000, 5000000,
       1 + (n - 1) / 1497, 1 + (n - 1) / 3 % 499
FROM load_new WHERE n % 20 = 1;
INSERT INTO alliance_members (alliance_id, user_id, rank, role, joined_at)
SELECT alliances.id, load_new.user_id,
       (CASE WHEN n % 20 = 1 THEN 'founder' WHEN n % 20 < 6 THEN 'officer' ELSE 'member' END)
           ::alliance_rank,
       CASE WHEN n % 20 = 1 THEN 'leader' ELSE 'member' END, now() - INTERVAL '180 days'
FROM load_new JOIN alliances ON alliances.name = 'Load Alliance ' || (n - (n - 1) % 20) / 20
WHERE n % 20 BETWEEN 1 AND 16;
UPDATE users SET alliance_id = member.alliance_id
FROM alliance_members AS member WHERE member.user_id = users.id;

SET session_replication_role = replica;

-- Every level was ordered once. Costs grow by half with each.
INSERT INTO construction_queue (planet_id, building_type, level, start_time, end_time,
                                metal_cost, crystal_cost, deuterium_cost, location_type, status,
                                completed_at)
SELECT planets.id, building.name, step, moment.at, moment.at + INTERVAL '1 hour',
       (60 * 1.5 ^ step)::BIGINT, (15 * 1.5 ^ step)::BIGINT, 0, 'planet', 'completed',
       moment.at + INTERVAL '1 hour'
FROM planets JOIN load_new USING (user_id)
CROSS JOIN LATERAL (VALUES ('metal_mine', metal_mine), ('crystal_mine', crystal_mine),
    ('deuterium_synthesizer', deuterium_synthesizer), ('solar_plant', solar_plant),
    ('metal_storage', metal_storage), ('crystal_storage', crystal_storage),
    ('robotics_factory', robotics_factory), ('shipyard', shipyard),
    ('research_lab', research_lab)) AS building (name, level)
CROSS JOIN LATERAL generate_series(1, building.level) AS step
CROSS JOIN LATERAL (SELECT (now() - (190 - step * 6) * INTERVAL '1 day')
                           AT TIME ZONE 'UTC' AS at) AS moment;

-- Months of history. One in eight records is older than the six months for which
-- records are kept, so the daily deletion has work.
CREATE TEMP TABLE load_flights AS
SELECT nextval(pg_get_serial_sequence('fleets', 'id'))::INTEGER AS id, home.user_id,
       home.id AS origin_id, home.galaxy AS og, home.system AS os, home.position AS op,
       goal.id AS target_id, goal.user_id AS owner_id,
       goal.galaxy AS tg, goal.system AS ts, goal.position AS tp,
       CASE number % 8 WHEN 0 THEN 'attack' WHEN 1 THEN 'espionage' ELSE 'transport' END AS mission,
       date_trunc('second', now() - CASE WHEN number % 8 = 5 THEN INTERVAL '185 days'
                ELSE INTERVAL '1 day' END - random() * INTERVAL '25 days'
                * CASE WHEN number % 8 = 5 THEN 1 ELSE 6 END) AS at
FROM load_new
CROSS JOIN generate_series(1, :history) AS number
JOIN LATERAL (SELECT * FROM planets WHERE user_id = load_new.user_id ORDER BY id LIMIT 1)
     AS home ON TRUE
JOIN load_new AS other ON other.n = 1 + (load_new.n + number * 7) % :players
JOIN LATERAL (SELECT * FROM planets WHERE user_id = other.user_id ORDER BY id LIMIT 1)
     AS goal ON goal.user_id <> home.user_id;
INSERT INTO fleets
    (id, user_id, universe_id, command_id, request_fingerprint, resolution_seed, mission_type,
     origin_kind, origin_planet_id, origin_galaxy, origin_system, origin_position,
     target_kind, target_planet_id, target_owner_id, target_galaxy, target_system, target_position,
     departure_time, arrival_time, return_time, departed_at, unadjusted_arrives_at, arrives_at,
     returns_at, phase_due_at, distance, fleet_speed, duration_seconds, hold_seconds,
     movement_fuel_consumed, holding_fuel_consumed, fuel_consumed, cargo_capacity, ships,
     cargo_metal, cargo_crystal, cargo_deuterium, launched_cargo_metal, launched_cargo_crystal,
     launched_cargo_deuterium, applied_universe_speed, applied_speed_percent,
     applied_fuel_multiplier_milli, applied_cargo_multiplier_milli, applied_max_galaxies,
     applied_max_systems, applied_max_positions, acs_schedule_generation, status, result,
     arrival_resolved_at, return_resolved_at, terminal_at, phase_generation, created_at)
SELECT id, user_id, 1, 'old-' || id, decode(repeat('00', 32), 'hex'), decode(repeat('00', 32), 'hex'),
       mission, 'planet', origin_id, og, os, op, 'planet', target_id, owner_id, tg, ts, tp,
       at AT TIME ZONE 'UTC', (at + INTERVAL '1 hour') AT TIME ZONE 'UTC',
       (at + INTERVAL '2 hours') AT TIME ZONE 'UTC', at, at + INTERVAL '1 hour',
       at + INTERVAL '1 hour', at + INTERVAL '2 hours', at + INTERVAL '2 hours',
       2700, 5000, 3600, 0, 100, 0, 100, 50000, '{"small_cargo": 10}', 0, 0, 0, 1000, 1000, 0,
       1, 100, 1000, 1000, 9, 499, 15, 0, 'completed', '{}',
       at + INTERVAL '1 hour', at + INTERVAL '2 hours', at + INTERVAL '2 hours', 2, at
FROM load_flights;
INSERT INTO fleet_mission_ships (fleet_id, ship_type, initial_count, current_count)
SELECT id, 'small_cargo', 10, 0 FROM load_flights;
INSERT INTO fleet_mission_events (universe_id, fleet_id, sequence, event_key, event_type,
                                  phase_generation, actor_user_id, payload, occurred_at)
SELECT 1, id, step, 'old:' || step, (ARRAY['dispatched', 'arrived', 'returned'])[step], step - 1,
       user_id, '{}', at + (step - 1) * INTERVAL '1 hour'
FROM load_flights CROSS JOIN generate_series(1, 3) AS step;

INSERT INTO combat_reports
    (attacker_id, defender_id, planet_galaxy, planet_system, planet_position, rounds, winner,
     attacker_losses, defender_losses, loot_metal, loot_crystal, loot_deuterium, debris_metal,
     debris_crystal, universe_id, fleet_id, target_kind, target_planet_id, attacker_forces,
     defender_forces, defense_rebuilt, battle_time, fought_at)
SELECT user_id, owner_id, tg, ts, tp, '[]', 'attacker', '{"small_cargo": 1}',
       '{"rocket_launcher": 5}', 1000, 1000, 100, 600, 600, 1, id, 'planet', target_id,
       '{"small_cargo": 10}', '{"rocket_launcher": 10}', '{"rocket_launcher": 3}',
       (at + INTERVAL '1 hour') AT TIME ZONE 'UTC', at + INTERVAL '1 hour'
FROM load_flights WHERE mission = 'attack';
INSERT INTO espionage_reports (universe_id, fleet_id, spy_id, target_owner_id, target_kind,
                               target_galaxy, target_system, target_position, detail_level,
                               probes_sent, counter_espionage_chance, resources, created_at)
SELECT 1, id, user_id, owner_id, 'planet', tg, ts, tp, 'resources', 3, 0.1,
       '{"metal": 1000, "crystal": 1000, "deuterium": 10}', at + INTERVAL '1 hour'
FROM load_flights WHERE mission = 'espionage';

CREATE TEMP TABLE load_moments AS
SELECT load_new.user_id, other.user_id AS other_id, number,
       now() - CASE WHEN number % 8 = 5 THEN INTERVAL '185 days' ELSE INTERVAL '1 hour' END
             - random() * INTERVAL '150 days' AS at
FROM load_new CROSS JOIN generate_series(1, 2 * :history) AS number
JOIN load_new AS other ON other.n = 1 + (load_new.n + number * 11) % :players;
INSERT INTO messages (from_user_id, to_user_id, subject, content, message_type, is_read, sent_at,
                      created_at)
SELECT other_id, user_id, 'Trade?', repeat('I would give you metal for crystal. ', 3), 'player_message',
       number > 4, at, at AT TIME ZONE 'UTC'
FROM load_moments WHERE other_id <> user_id;
INSERT INTO notifications (user_id, notification_type_id, title, message, is_read, created_at)
SELECT user_id, (SELECT min(id) FROM notification_types), 'Fleet arrived',
       'Your fleet has unloaded at its target.', number > 6, at AT TIME ZONE 'UTC'
FROM load_moments CROSS JOIN generate_series(1, 2);
INSERT INTO player_events (user_id, stat, source, amount, created_at, processed_at)
SELECT user_id, 'logins', 'old-' || number, 1, at, at FROM load_moments;
INSERT INTO player_activity_log (user_id, activity_type, activity_data, created_at)
SELECT user_id, 'fleet_dispatch', '{}', at AT TIME ZONE 'UTC' FROM load_moments;
INSERT INTO market_listings
    (universe_id, seller_id, planet_id, command_id, offered_resource, offered_amount,
     wanted_resource, wanted_amount, fee_amount, fuel_reserved, small_cargo, large_cargo, status,
     created_at, expires_at, ended_at, price_milli, buyer_id, accepted_at, goods_delivered,
     payment_delivered, buyer_command_id)
SELECT 1, user_id, NULL, 'old-' || number, 'metal', 10000, 'crystal', 5000, 100, 10, 2, 0,
       'completed', at, at + INTERVAL '1 day', at + INTERVAL '3 hours', 500, other_id,
       at + INTERVAL '1 hour', TRUE, TRUE, 'old-' || number
FROM load_moments WHERE number % 6 = 1 AND other_id <> user_id;

SET session_replication_role = origin;
DROP TABLE load_moments, load_flights, load_new;
ANALYZE;
