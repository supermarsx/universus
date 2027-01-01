//! FLT-027: what happens at one place happens in the order of its times, however
//! many workers there are, and also if they are killed. Random situations are
//! carried out one event after the other, and again by several workers at once.

mod fleet_support;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fleet_support::{Player, World};
use platform_db::{FleetLaunchInput, MissileLaunchInput};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

const COLONIES: [i32; 3] = [6, 7, 8];
const FREE_PLACES: [i32; 2] = [11, 12];
const EXPEDITION: i32 = 16;

/// Three players with two planets each and a moon, in one system.
async fn stage() -> World {
    let world = World::create().await;
    let (attacker, defender, outsider) = (
        world.attacker.user_id,
        world.defender.user_id,
        world.outsider.user_id,
    );
    world.moon_for(&world.defender, 8_000).await;
    for (player, position) in [attacker, defender, outsider].into_iter().zip(COLONIES) {
        world
            .client
            .batch_execute(&format!(
                "INSERT INTO planets (user_id, name, galaxy, system, position, universe_id)
                 VALUES ({player}, 'Colony', 1, 1, {position}, {})",
                world.universe_id
            ))
            .await
            .unwrap();
    }
    world
        .client
        .batch_execute(&format!(
            "UPDATE planets SET metal = 500000, crystal = 500000, deuterium = 90000000,
                    metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                    small_cargo = 200, large_cargo = 100, light_fighter = 300, cruiser = 60,
                    recycler = 50, espionage_probe = 60, colony_ship = 10,
                    rocket_launcher = 80, light_laser = 40,
                    missile_silo = 5, interplanetary_missile = 20,
                    last_resource_update = clock_timestamp();
             UPDATE research SET impulse_drive = 5, astrophysics = 9;
             INSERT INTO player_scores (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE player_scores SET total_score = 1000000, military_score = 1000000,
                    military_remainder = 0;
             INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             SELECT DISTINCT universe_id, galaxy, system, position, 90000, 70000 FROM planets
             ON CONFLICT DO NOTHING;
             INSERT INTO alliances (id, name, tag, founder_id)
                    VALUES (9001, 'North', 'NRTH', {attacker});
             INSERT INTO alliance_members (alliance_id, user_id)
                    VALUES (9001, {attacker}), (9001, {outsider}) ON CONFLICT DO NOTHING;
             UPDATE users SET alliance_id = 9001 WHERE id IN ({attacker}, {outsider});"
        ))
        .await
        .unwrap();
    world
        .setting("fleet.espionage_launches_per_target", "0")
        .await;
    world
}

struct Place {
    owner: usize,
    planet_id: i32,
    position: i32,
}

/// Launches at random and puts everything into the past, so that it is all due
/// and one thing leads to the next. Returns how much is under way.
async fn situation(world: &World, seed: u64) -> usize {
    let mut random = StdRng::seed_from_u64(seed);
    let players = [&world.attacker, &world.defender, &world.outsider];
    let places = world
        .client
        .query("SELECT id, user_id, position FROM planets ORDER BY id", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| Place {
            owner: players
                .iter()
                .position(|player| player.user_id == row.get::<_, i32>("user_id"))
                .unwrap(),
            planet_id: row.get("id"),
            position: row.get("position"),
        })
        .collect::<Vec<_>>();
    let mut launched = 0;
    for number in 0..45 {
        let from = &places[random.gen_range(0..places.len())];
        let to = &places[random.gen_range(0..places.len())];
        let some = |random: &mut StdRng, most: i64| random.gen_range(1..=most);
        let (mission, kind, position, ships) = match random.gen_range(0..15) {
            0..=3 => {
                let fighters = some(&mut random, 40);
                let ships = vec![
                    ("light_fighter", fighters),
                    ("large_cargo", 3),
                    ("cruiser", 5),
                ];
                let kind = if random.gen_bool(0.2) {
                    "moon"
                } else {
                    "planet"
                };
                ("attack", kind, to.position, ships)
            }
            4..=6 => (
                "transport",
                "planet",
                to.position,
                vec![("small_cargo", some(&mut random, 8))],
            ),
            7 | 8 => (
                "deploy",
                "planet",
                to.position,
                vec![("light_fighter", some(&mut random, 30)), ("small_cargo", 2)],
            ),
            9 => (
                "espionage",
                "planet",
                to.position,
                vec![("espionage_probe", 3)],
            ),
            10 | 11 => (
                "harvest",
                "debris",
                to.position,
                vec![("recycler", some(&mut random, 4))],
            ),
            12 => {
                let position = FREE_PLACES[random.gen_range(0..FREE_PLACES.len())];
                (
                    "colonize",
                    "empty_coordinate",
                    position,
                    vec![("colony_ship", 1)],
                )
            }
            13 => (
                "expedition",
                "expedition_slot",
                EXPEDITION,
                vec![("small_cargo", 2), ("light_fighter", 2)],
            ),
            _ => (
                "acs_defend",
                "planet",
                to.position,
                vec![("cruiser", some(&mut random, 4))],
            ),
        };
        let command = format!("order-{number}");
        let mut order = FleetLaunchInput {
            user_id: players[from.owner].id.clone(),
            origin_planet_id: from.planet_id.to_string(),
            target_galaxy: 1,
            target_system: 1,
            target_position: position,
            ..world.mission(&command, mission, kind, &ships)
        };
        if matches!(mission, "transport" | "deploy" | "attack") {
            order.cargo_metal = random.gen_range(0..5_000);
            order.cargo_crystal = random.gen_range(0..5_000);
        }
        if mission == "acs_defend" {
            order.hold_seconds = 3_600;
        }
        // Some orders are against the rules, such as an attack on oneself.
        let Ok(fleet) = world.launch(order).await else {
            continue;
        };
        launched += 1;
        if random.gen_bool(0.1) {
            let owner = &players[from.owner].id;
            let _ = world
                .database
                .recall_fleet(owner, world.universe_id, &fleet.id)
                .await;
        }
    }
    launched += joint_attack(world, &world.attacker, &world.outsider).await;
    for number in 0..4 {
        let missiles = world
            .database
            .launch_missiles(MissileLaunchInput {
                user_id: world.attacker.id.clone(),
                universe_id: world.universe_id,
                command_id: format!("missiles-{number}"),
                origin_planet_id: world.attacker.planet_id.to_string(),
                target_galaxy: 1,
                target_system: 1,
                target_position: world.defender.coordinates.2,
                missiles: random.gen_range(1..4),
                primary_target: None,
            })
            .await;
        launched += usize::from(missiles.is_ok());
    }
    put_into_the_past(world, &mut random).await;
    launched
}

async fn joint_attack(world: &World, leader: &Player, second: &Player) -> usize {
    let ships = [("cruiser", 10), ("large_cargo", 5)];
    let lead = world.mission("joint-lead", "attack", "planet", &ships);
    let lead = world.launch(lead).await.expect("the leader");
    let group = world
        .database
        .open_acs_group(&leader.id, world.universe_id, &lead.id)
        .await
        .expect("a joint attack");
    world
        .database
        .invite_to_acs_group(
            &leader.id,
            world.universe_id,
            &group.to_string(),
            "Bystander",
        )
        .await
        .expect("an invitation");
    let joining = FleetLaunchInput {
        user_id: second.id.clone(),
        origin_planet_id: second.planet_id.to_string(),
        acs_group_id: Some(group),
        ..world.mission("joint-second", "acs_join", "planet", &ships)
    };
    world.launch(joining).await.expect("the second");
    2
}

/// Few different moments, so that some things happen at the same one.
async fn put_into_the_past(world: &World, random: &mut StdRng) {
    let client = &world.client;
    client
        .batch_execute("SET session_replication_role = 'replica'")
        .await
        .unwrap();
    let fleets = client
        .query(
            "SELECT id, status, mission_type, acs_group_id FROM fleets ORDER BY id",
            &[],
        )
        .await
        .unwrap();
    let together = random.gen_range(0..40) * 60;
    for row in fleets {
        let mission = row.get::<_, String>("mission_type");
        let arrives = match row.get::<_, Option<i32>>("acs_group_id") {
            Some(_) => together,
            None => random.gen_range(0..40) * 60,
        };
        let home = random.gen_range(1..40) * 60;
        let returns = match mission.as_str() {
            "deploy" => "arrival".to_string(),
            "acs_defend" => {
                "arrival + make_interval(secs => hold_seconds + duration_seconds)".to_string()
            }
            _ => format!("arrival + INTERVAL '{home} seconds'"),
        };
        client
            .batch_execute(&format!(
                "WITH moment AS (
                    SELECT date_trunc('day', now()) - INTERVAL '3 days'
                           + INTERVAL '{arrives} seconds' AS arrival)
                 UPDATE fleets
                 SET departed_at = arrival - INTERVAL '1 day',
                     recalled_at = CASE WHEN recalled_at IS NOT NULL
                                        THEN arrival - INTERVAL '1 hour' END,
                     arrives_at = arrival, unadjusted_arrives_at = arrival,
                     returns_at = {returns},
                     phase_due_at = CASE status WHEN 'returning' THEN {returns} ELSE arrival END
                 FROM moment WHERE id = {}",
                row.get::<_, i32>("id")
            ))
            .await
            .unwrap();
    }
    let missiles = client
        .query("SELECT id FROM missile_attacks ORDER BY id", &[])
        .await
        .unwrap();
    for row in missiles {
        client
            .batch_execute(&format!(
                "UPDATE missile_attacks
                 SET launched_at = date_trunc('day', now()) - INTERVAL '4 days',
                     arrives_at = date_trunc('day', now()) - INTERVAL '3 days'
                                  + INTERVAL '{} seconds'
                 WHERE id = {}",
                random.gen_range(0..40) * 60,
                row.get::<_, i32>("id")
            ))
            .await
            .unwrap();
    }
    client
        .batch_execute("SET session_replication_role = 'origin'")
        .await
        .unwrap();
}

const OPEN: &str = "SELECT (SELECT COUNT(*) FROM fleets
                            WHERE status IN ('outbound', 'holding', 'returning'))
                         + (SELECT COUNT(*) FROM missile_attacks WHERE status = 'in_flight')";

/// The reference: always the one event that was due first, wherever it is.
async fn one_by_one(world: &World) {
    let start = Instant::now();
    while world.number(OPEN).await > 0 {
        assert!(start.elapsed() < Duration::from_secs(120), "no end");
        let missiles_first = "SELECT (COALESCE(
                (SELECT MIN(arrives_at) FROM missile_attacks WHERE status = 'in_flight')
                <= (SELECT MIN(phase_due_at) FROM fleets
                    WHERE status IN ('outbound', 'holding', 'returning')),
                NOT EXISTS (SELECT 1 FROM fleets
                            WHERE status IN ('outbound', 'holding', 'returning'))))::INT::BIGINT";
        if world.number(missiles_first).await == 1 {
            let result = world.database.process_due_missile_attacks(1).await.unwrap();
            assert_eq!((result.resolved, result.failed), (1, 0), "{result:?}");
        } else {
            let result = world
                .database
                .process_due_fleets_together("alone", 1, 60, 1)
                .await
                .unwrap();
            assert_eq!(result.arrivals + result.returns, 1, "{result:?}");
        }
    }
}

fn worker(world: &World, name: String) -> tokio::task::JoinHandle<()> {
    let database = world.db.database();
    tokio::spawn(async move {
        loop {
            let missiles = database.process_due_missile_attacks(100).await.unwrap();
            assert_eq!(missiles.failed, 0, "{missiles:?}");
            let fleets = database
                .process_due_fleets_together(&name, 100, 60, 8)
                .await
                .unwrap();
            let unexpected = fleets
                .errors
                .iter()
                .filter(|error| !error.contains("lease ran out"))
                .collect::<Vec<_>>();
            assert!(unexpected.is_empty(), "{unexpected:?}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
}

/// Two schedulers with eight fleets at once each. With `kill_after`, both die
/// then, in the middle of their work, and two others go on.
async fn side_by_side(world: &World, kill_after: Option<Duration>) {
    let start = Instant::now();
    let mut workers = ["first", "second"].map(|name| worker(world, name.to_string()));
    if let Some(moment) = kill_after {
        tokio::time::sleep(moment).await;
        for worker in &workers {
            worker.abort();
        }
        for worker in &mut workers {
            assert!(worker.await.is_err_and(|error| error.is_cancelled()));
        }
        world
            .client
            .batch_execute(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
                 WHERE datname = current_database() AND pid <> pg_backend_pid();
                 UPDATE fleets SET resolution_expires_at = clock_timestamp() - INTERVAL '1 second'
                 WHERE resolution_expires_at IS NOT NULL",
            )
            .await
            .unwrap();
        workers = ["third", "fourth"].map(|name| worker(world, name.to_string()));
    }
    while world.number(OPEN).await > 0 {
        for worker in &workers {
            assert!(!worker.is_finished(), "a worker found something wrong");
        }
        assert!(start.elapsed() < Duration::from_secs(120), "no end");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    for worker in &workers {
        worker.abort();
    }
}

/// Everything that a player can own, lose or be told, without the numbers and
/// times that depend on when a row was written or random colony attributes.
async fn outcome(world: &World) -> Vec<String> {
    let mut lines = Vec::new();
    for (name, sql) in [
        (
            "planet",
            "SELECT to_jsonb(p) - ARRAY['id', 'last_resource_update', 'created_at', 'updated_at',
                                        'visual_seed', 'metal_remainder', 'crystal_remainder',
                                        'deuterium_remainder', 'last_activity',
                                        -- What a new colony is like is a matter of chance.
                                        'fields_base', 'diameter', 'temperature',
                                        'temperature_min', 'planet_type', 'visual_archetype']
             FROM planets AS p ORDER BY galaxy, system, position",
        ),
        (
            "moon",
            "SELECT to_jsonb(m) - ARRAY['id', 'last_resource_update', 'created_at', 'updated_at',
                                        'destroyed_at', 'visual_seed']
                    || jsonb_build_object('gone', destroyed_at IS NOT NULL)
             FROM moons AS m ORDER BY planet_id, id",
        ),
        (
            "debris",
            "SELECT jsonb_build_array(galaxy, system, position, metal, crystal, deuterium)
             FROM debris_fields WHERE metal + crystal + deuterium > 0
             ORDER BY galaxy, system, position",
        ),
        (
            "fleet",
            "SELECT jsonb_build_array(f.id, status, cargo_metal, cargo_crystal, cargo_deuterium,
                        (SELECT jsonb_object_agg(ship_type, current_count)
                         FROM fleet_mission_ships WHERE fleet_id = f.id))
             FROM fleets AS f ORDER BY f.id",
        ),
        (
            "missiles",
            "SELECT jsonb_build_array(id, outcome, intercepted, destroyed)
             FROM missile_attacks ORDER BY id",
        ),
        (
            "score",
            "SELECT jsonb_build_array(user_id, total_score, military_score)
             FROM player_scores ORDER BY user_id",
        ),
        (
            "notice",
            "SELECT jsonb_build_array(n.user_id, k.type_name, COUNT(*))
             FROM notifications AS n
             JOIN notification_types AS k ON k.id = n.notification_type_id
             GROUP BY n.user_id, k.type_name ORDER BY n.user_id, k.type_name",
        ),
        (
            "reports",
            "SELECT jsonb_build_array(COUNT(*)) FROM combat_reports",
        ),
    ] {
        let rows = world.client.query(sql, &[]).await.unwrap();
        let mut planet_names = BTreeSet::new();
        for row in rows {
            let mut value: serde_json::Value = row.get(0);
            if name == "planet" {
                let owner = value["user_id"].as_i64().unwrap();
                let label = value["name"].as_str().unwrap().trim();
                assert!((3..=30).contains(&label.chars().count()), "{label:?}");
                assert!(
                    planet_names.insert((owner, label.to_ascii_lowercase())),
                    "player {owner} has duplicate planet name {label:?}"
                );
                // Only these initially vacant slots can be colonized. Each
                // replay draws fresh names on arrival, after the world copy.
                // Keep comparing the names of all pre-existing planets.
                if FREE_PLACES.iter().any(|&slot| value["position"] == slot) {
                    value["name"] = "New colony".into();
                }
            }
            lines.push(format!("{name} {value}"));
        }
    }
    lines
}

fn assert_same(seed: u64, how: &str, expected: &[String], found: &[String]) {
    let differences = expected
        .iter()
        .zip(found)
        .filter(|(expected, found)| expected != found)
        .map(|(expected, found)| {
            // Planets are long, so only the values that differ.
            let values = |line: &str| line.split(',').map(str::to_string).collect::<BTreeSet<_>>();
            let (one, other) = (values(expected), values(found));
            format!(
                "one by one: {:.60} {:?}\n{how}: {:?}",
                expected,
                one.difference(&other).collect::<Vec<_>>(),
                other.difference(&one).collect::<Vec<_>>()
            )
        })
        .collect::<Vec<_>>();
    assert!(
        differences.is_empty() && expected.len() == found.len(),
        "situation {seed}, {how}:\n{}",
        differences.join("\n")
    );
}

async fn compare(stage: &World, seed: u64) {
    let start = stage.copy().await;
    let launched = situation(&start, seed).await;
    assert!(launched >= 20, "only {launched} are under way");
    let (reference, together, killed) =
        (start.copy().await, start.copy().await, start.copy().await);
    let clock = Instant::now();
    one_by_one(&reference).await;
    let alone = clock.elapsed();
    let expected = outcome(&reference).await;

    let clock = Instant::now();
    side_by_side(&together, None).await;
    let at_once = clock.elapsed();
    assert_same(seed, "side by side", &expected, &outcome(&together).await);

    let moment = at_once.mul_f64(StdRng::seed_from_u64(seed).gen_range(0.1..0.8));
    side_by_side(&killed, Some(moment)).await;
    assert_same(seed, "with a kill", &expected, &outcome(&killed).await);
    let lost = killed
        .number("SELECT COUNT(*) FROM fleet_mission_events WHERE event_type = 'resolution_failed'")
        .await;
    println!(
        "situation {seed}: {launched} launched, one by one {alone:.1?}, side by side \
         {at_once:.1?}, killed after {moment:.1?} with {lost} fleets in hand"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn any_number_of_workers_gives_the_result_of_one() {
    let stage = Arc::new(stage().await);
    let situations = std::env::var("FLEET_ORDER_SITUATIONS")
        .ok()
        .and_then(|number| number.parse::<u64>().ok())
        .unwrap_or(10);
    for seed in 0..situations {
        compare(&stage, seed).await;
    }
}

/// After a stop thousands are due. Whoever takes a few must not ask for each of
/// them whether it has to wait, whatever the planner thinks of the table.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_few_of_many_due_fleets_are_found_without_a_look_at_all() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 1")
        .await;
    let gift = world.mission("gift", "transport", "planet", &[("small_cargo", 1)]);
    world.launch(gift).await.unwrap();
    world.make_due().await;
    world
        .client
        .batch_execute(
            "SET session_replication_role = 'replica';
             INSERT INTO fleets
             SELECT copy.* FROM generate_series(1, 600) AS n,
                 LATERAL (SELECT to_jsonb(fleets) AS row FROM fleets LIMIT 1) AS fleet,
                 LATERAL jsonb_populate_record(NULL::fleets, fleet.row || jsonb_build_object(
                     'id', 100000 + n, 'command_id', 'copy-' || n,
                     'target_system', 1 + n % 400, 'target_position', 1 + n / 400,
                     'target_galaxy', 9)) AS copy;
             SET session_replication_role = 'origin';
             DO $$ BEGIN
                 EXECUTE format('ALTER DATABASE %I SET track_functions = ''pl''',
                                current_database());
                 EXECUTE format('ALTER DATABASE %I SET enable_indexscan = off',
                                current_database());
             END $$",
        )
        .await
        .unwrap();
    // The settings count for new connections.
    let database = world.db.database();
    let taken = database
        .claim_due_fleet_missions("worker", 4, 30)
        .await
        .unwrap();
    assert_eq!(taken.len(), 4);
    let mut looks = 0;
    for _ in 0..100 {
        looks = world
            .client
            .query_one(
                "SELECT COALESCE(SUM(calls), 0)::BIGINT FROM pg_stat_user_functions
                 WHERE funcname = 'fleet_has_to_wait'",
                &[],
            )
            .await
            .unwrap()
            .get::<_, i64>(0);
        if looks > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!((4..=20).contains(&looks), "{looks} looks for 4 fleets");
}

/// The plan of a look is kept. Made while nothing flies yet, it must still be the
/// one that reads one place and not every open fleet.
#[tokio::test]
async fn a_look_at_a_place_reads_that_place_alone() {
    let database = platform_testkit::TestDatabase::create().await;
    let client = database.client().await;
    client
        .batch_execute(
            "ANALYZE fleets; ANALYZE missile_attacks;
             SELECT pg_stat_reset();",
        )
        .await
        .unwrap();
    let busy: bool = client
        .query_one(
            "SELECT place_is_busy_before(1, 1, 1, 1, now(), 1, now(), 1)",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(!busy);
    client
        .batch_execute("SELECT pg_stat_force_next_flush(); SELECT 1;")
        .await
        .unwrap();
    let read: Vec<String> = client
        .query(
            "SELECT indexrelname::TEXT FROM pg_stat_user_indexes
             WHERE relname IN ('fleets', 'missile_attacks') AND idx_scan > 0
             UNION ALL SELECT 'all of ' || relname FROM pg_stat_user_tables
             WHERE relname IN ('fleets', 'missile_attacks') AND seq_scan > 0
             ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert_eq!(
        read,
        [
            "idx_fleets_open_from_place",
            "idx_fleets_open_to_place",
            "idx_missile_attacks_open_to_place"
        ]
    );
}

/// An attack that is due before a transport takes nothing of what that brings,
/// even if somebody stops the attack for a while.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transport_waits_for_an_attack_that_lands_before_it() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "large_cargo = 100, small_cargo = 100",
        )
        .await;
    world
        .stock(
            world.defender.planet_id,
            "metal = 0, crystal = 0, deuterium = 0",
        )
        .await;
    let raid = world.mission("raid", "attack", "planet", &[("large_cargo", 10)]);
    let raid = world.launch(raid).await.unwrap();
    let mut gift = world.mission("gift", "transport", "planet", &[("small_cargo", 10)]);
    gift.cargo_metal = 10_000;
    let gift = world.launch(gift).await.unwrap();
    // Elsewhere nothing has to wait.
    let mut other = world.mission("other", "transport", "planet", &[("small_cargo", 1)]);
    (_, _, other.target_position) = world.outsider.coordinates;
    let other = world.launch(other).await.unwrap();
    world
        .client
        .batch_execute(&format!(
            "SET session_replication_role = 'replica';
             UPDATE fleets SET departed_at = now() - INTERVAL '2 hours',
                 arrives_at = now() - INTERVAL '1 hour' + id * INTERVAL '1 second',
                 unadjusted_arrives_at = now() - INTERVAL '1 hour' + id * INTERVAL '1 second',
                 phase_due_at = now() - INTERVAL '1 hour' + id * INTERVAL '1 second',
                 returns_at = now() + INTERVAL '1 hour';
             SET session_replication_role = 'origin';
             UPDATE fleets SET resolution_owner = 'elsewhere', claim_attempt = 1,
                 resolution_expires_at = now() + INTERVAL '1 hour' WHERE id = {}",
            raid.id
        ))
        .await
        .unwrap();
    let result = world.tick().await;
    assert_eq!(result.fleet_ids, [other.id], "{result:?}");
    world
        .client
        .batch_execute("UPDATE fleets SET resolution_owner = NULL, resolution_expires_at = NULL")
        .await
        .unwrap();
    let result = world.tick().await;
    assert_eq!(result.fleet_ids, [raid.id.clone(), gift.id], "{result:?}");
    assert_eq!(world.fleet(&raid.id).await.cargo_metal, 0);
    assert_eq!(world.holdings(&world.defender).await.metal, 10_000);
}
