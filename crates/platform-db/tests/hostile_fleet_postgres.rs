//! Hostile missions on PostgreSQL: launch, arrival, return, and what happens
//! when a fleet cannot be resolved.

mod fleet_support;

use fleet_support::{Holdings, World};
use platform_db::FleetSourceKind;
use serde_json::json;

fn at(kind: &str, coordinates: (i32, i32, i32)) -> serde_json::Value {
    json!({
        "kind": kind,
        "galaxy": coordinates.0,
        "system": coordinates.1,
        "position": coordinates.2
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn attack_launches_fights_and_returns() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "battleship = 200")
        .await;
    world
        .stock(world.defender.planet_id, "rocket_launcher = 3")
        .await;
    let fleet = world
        .launch(world.mission("attack", "attack", "planet", &[("battleship", 200)]))
        .await
        .expect("attack launches");

    // FLT-021: origin, target and arrival time, and nothing about the ships.
    assert_eq!(
        world.notices(&world.defender).await,
        [(
            "under_attack".to_string(),
            json!({
                "event": "incoming_attack",
                "origin": at("planet", world.attacker.coordinates),
                "target": at("planet", world.defender.coordinates),
                "arrivesAt": fleet.arrives_at_unix
            })
        )]
    );

    world.make_due().await;
    let arrived = world.tick().await;
    assert_eq!((arrived.arrivals, arrived.failed), (1, 0), "{arrived:?}");
    let returning = world.fleet(&fleet.id).await;
    assert_eq!(returning.status, "returning");
    let loot = returning.cargo_metal + returning.cargo_crystal + returning.cargo_deuterium;
    assert!(loot > 0, "a won battle brings loot");
    assert_eq!(world.notices(&world.defender).await[1].0, "combat_report");
    assert_eq!(world.notices(&world.attacker).await[0].0, "combat_report");

    world.make_due().await;
    assert_eq!(world.tick().await.returns, 1);
    let home = world.fleet(&fleet.id).await;
    assert_eq!(home.status, "completed");
    assert_eq!(home.ships["battleship"], 0);
    assert_eq!(world.notices(&world.attacker).await[1].0, "fleet_returned");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moon_destruction_launches_fights_and_returns() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "deathstar = 10000")
        .await;
    let moon_id = world.moon_for(&world.defender, 4_000).await;
    let fleet = world
        .launch(world.mission("destroy", "destroy", "moon", &[("deathstar", 10_000)]))
        .await
        .expect("moon destruction launches");

    world.make_due().await;
    let arrived = world.tick().await;
    assert_eq!((arrived.arrivals, arrived.failed), (1, 0), "{arrived:?}");
    let destroyed = world
        .client
        .query_one(
            "SELECT destroyed_at IS NOT NULL AS gone FROM moons WHERE id = $1",
            &[&moon_id],
        )
        .await
        .unwrap()
        .get::<_, bool>("gone");
    assert!(destroyed, "10,000 deathstars have a certain hit");

    world.make_due().await;
    assert_eq!(world.tick().await.returns, 1);
    assert_eq!(world.fleet(&fleet.id).await.status, "completed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn espionage_launches_spies_and_returns() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "espionage_probe = 40")
        .await;
    let mut fleets = Vec::new();
    for (command, probes) in [("spy-one", 1), ("spy-many", 39)] {
        fleets.push(
            world
                .launch(world.mission(
                    command,
                    "espionage",
                    "planet",
                    &[("espionage_probe", probes)],
                ))
                .await
                .expect("espionage launches"),
        );
    }
    world.make_due().await;
    let arrived = world.tick().await;
    assert_eq!((arrived.arrivals, arrived.failed), (2, 0));
    world.make_due().await;
    assert_eq!(world.tick().await.returns, 2);
    for fleet in fleets {
        assert_eq!(world.fleet(&fleet.id).await.status, "completed");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spies_that_are_caught_are_lost_and_bring_no_report() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "espionage_probe = 40")
        .await;
    // 0.02 * 10 * 39 * 1.5 is far above 1, so the probes are certain to be lost.
    world
        .client
        .execute(
            "UPDATE research SET espionage_technology = 10 WHERE user_id = $1",
            &[&world.defender.user_id],
        )
        .await
        .unwrap();
    let fleet = world
        .launch(world.mission("spy", "espionage", "planet", &[("espionage_probe", 39)]))
        .await
        .unwrap();
    assert!(
        world.notices(&world.defender).await.is_empty(),
        "a spy is reported on arrival, not as an incoming attack"
    );
    world.make_due().await;
    assert_eq!(world.tick().await.arrivals, 1);

    let lost = world.fleet(&fleet.id).await;
    assert_eq!(lost.status, "destroyed");
    assert_eq!(lost.ships["espionage_probe"], 0);
    let spy_notices = world.notices(&world.attacker).await;
    assert_eq!(spy_notices.len(), 1);
    assert_eq!(spy_notices[0].1["event"], "espionage_probes_lost");
    let target_notices = world.notices(&world.defender).await;
    assert_eq!(
        target_notices,
        [(
            "espionage_detected".to_string(),
            json!({
                "event": "espionage_detected",
                "origin": at("planet", world.attacker.coordinates),
                "target": at("planet", world.defender.coordinates),
                "counterEspionageChance": 1.0
            })
        )]
    );
    assert!(world
        .database
        .espionage_reports_for_user(&world.attacker.id, world.universe_id, None, 10)
        .await
        .unwrap()
        .is_empty());
}

/// Every mission a player can launch runs its SQL against the real schema.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_other_mission_type_resolves() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "small_cargo = 300, recycler = 5, colony_ship = 1",
        )
        .await;
    world
        .client
        .execute(
            // Level 3,600 allows sixty expeditions at once (EXP-001).
            "UPDATE research SET astrophysics = 3600 WHERE user_id = $1",
            &[&world.attacker.user_id],
        )
        .await
        .unwrap();
    let moon_id = world.moon_for(&world.attacker, 5_000).await;
    let home = world.attacker.coordinates;
    let empty = world
        .client
        .query_one(
            "SELECT slot FROM generate_series(1, 15) AS slot
             WHERE NOT EXISTS (SELECT 1 FROM planets WHERE galaxy = $1 AND system = $2
                               AND position = slot) LIMIT 1",
            &[&home.0, &home.1],
        )
        .await
        .unwrap()
        .get::<_, i32>("slot");
    world
        .client
        .execute(
            "INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES ($1, $2, $3, $4, 700, 300)",
            &[&world.universe_id, &home.0, &home.1, &home.2],
        )
        .await
        .unwrap();
    let mut launched = Vec::new();
    for (mission, kind, position, ship) in [
        ("colonize", "empty_coordinate", empty, "colony_ship"),
        ("harvest", "debris", home.2, "recycler"),
        ("deploy", "moon", home.2, "small_cargo"),
    ] {
        let mut input = world.mission(mission, mission, kind, &[(ship, 1)]);
        (input.target_galaxy, input.target_system) = (home.0, home.1);
        input.target_position = position;
        launched.push(world.launch(input).await.expect(mission).id);
    }
    // Enough expeditions to meet all four outcomes.
    for number in 0..60 {
        let mut input = world.mission(
            &format!("expedition-{number}"),
            "expedition",
            "expedition_slot",
            &[("small_cargo", 4)],
        );
        (input.target_galaxy, input.target_system) = (home.0, home.1);
        input.target_position = 16;
        world.launch(input).await.expect("expedition");
    }
    let recalled = world
        .launch(world.mission("recall", "transport", "planet", &[("small_cargo", 1)]))
        .await
        .unwrap();
    world
        .database
        .recall_fleet(&world.attacker.id, world.universe_id, &recalled.id)
        .await
        .expect("a fleet can be recalled right after launch");

    world.make_due().await;
    let arrived = world.tick().await;
    assert_eq!(
        (arrived.arrivals, arrived.returns, arrived.failed),
        (63, 1, 0)
    );
    world.make_due().await;
    let returned = world.tick().await;
    // The deployed ship stays, and the only colony ship was used up.
    assert_eq!((returned.returns, returned.failed), (61, 0));
    for fleet_id in &launched {
        assert_eq!(world.fleet(fleet_id).await.status, "completed");
    }
    let moon_cargo = world
        .client
        .query_one("SELECT small_cargo FROM moons WHERE id = $1", &[&moon_id])
        .await
        .unwrap()
        .get::<_, i64>("small_cargo");
    assert_eq!(moon_cargo, 1);
    assert_eq!(
        world.fleet(&launched[1]).await.result["collected"]["metal"],
        700
    );
}

/// Make every battle at the defender's position fail after its effects were
/// written, or hang there while the table `test_battle` says so.
async fn sabotage_battles(world: &World, mode: &str) {
    world
        .client
        .batch_execute(&format!(
            "CREATE TABLE IF NOT EXISTS test_battle (mode TEXT);
             DELETE FROM test_battle;
             INSERT INTO test_battle VALUES ('{mode}');
             CREATE OR REPLACE FUNCTION test_sabotage() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN
                 IF (SELECT mode FROM test_battle) = 'fail' THEN
                     RAISE EXCEPTION 'sabotaged battle';
                 ELSIF (SELECT mode FROM test_battle) = 'hang' THEN
                     PERFORM pg_sleep(60);
                 END IF;
                 RETURN NEW;
             END $$;
             CREATE OR REPLACE TRIGGER test_sabotage BEFORE INSERT ON combat_reports
             FOR EACH ROW EXECUTE FUNCTION test_sabotage();"
        ))
        .await
        .unwrap();
}

async fn skip_pauses(world: &World) {
    world
        .client
        .batch_execute(
            "UPDATE fleets SET retry_at = clock_timestamp() - INTERVAL '1 second'
             WHERE retry_at IS NOT NULL",
        )
        .await
        .unwrap();
}

async fn count(world: &World, sql: &str) -> i64 {
    world.client.query_one(sql, &[]).await.unwrap().get(0)
}

fn after_fuel(before: Holdings, fuel: i64) -> Holdings {
    Holdings {
        deuterium: before.deuterium - fuel,
        ..before
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failing_fleets_return_everything_and_do_not_delay_healthy_ones() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "light_fighter = 100, small_cargo = 100",
        )
        .await;
    sabotage_battles(&world, "fail").await;
    let raider_before = world.holdings(&world.attacker).await;
    let settler_before = world.holdings(&world.defender).await;

    let mut fuel = 0;
    let mut failing = Vec::new();
    for number in 0..100 {
        let mut input = world.mission(
            &format!("attack-{number}"),
            "attack",
            "planet",
            &[("light_fighter", 1)],
        );
        input.cargo_metal = 10;
        let fleet = world.launch(input).await.unwrap();
        fuel += fleet.fuel_consumed;
        failing.push(fleet.id);
    }
    for number in 0..100 {
        let input = world.mission(
            &format!("transport-{number}"),
            "transport",
            "planet",
            &[("small_cargo", 1)],
        );
        fuel += world.launch(input).await.unwrap().fuel_consumed;
    }
    world.make_due().await;

    // The failing fleets were launched first and fill the whole first batch.
    let first = world.tick().await;
    assert_eq!((first.arrivals, first.failed), (0, 100));
    let second = world.tick().await;
    assert_eq!((second.arrivals, second.failed), (100, 0));

    // The first pause is 30 seconds, counted from the failure.
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM fleets AS fleet
             JOIN fleet_mission_events AS event ON event.fleet_id = fleet.id
                  AND event.event_type = 'resolution_failed'
             WHERE fleet.failed_attempts = 1
               AND fleet.retry_at - event.occurred_at >= INTERVAL '30 seconds'
               AND fleet.retry_at - event.occurred_at < INTERVAL '60 seconds'"
        )
        .await,
        100
    );
    // They wait before the next attempt. The two batches may have taken longer
    // than the pause on a slow machine, so it starts again here.
    world
        .client
        .batch_execute(
            "UPDATE fleets SET retry_at = clock_timestamp() + INTERVAL '30 seconds'
             WHERE retry_at IS NOT NULL",
        )
        .await
        .unwrap();
    let idle = world.tick().await;
    assert_eq!((idle.arrivals, idle.failed), (0, 0));

    for attempt in 2..=5 {
        skip_pauses(&world).await;
        let tick = world.tick().await;
        assert_eq!(tick.failed, 100, "attempt {attempt}");
        assert_eq!(tick.gave_up, if attempt == 5 { 100 } else { 0 });
    }
    for fleet_id in &failing {
        let fleet = world.fleet(fleet_id).await;
        assert_eq!(fleet.status, "returning");
        assert_eq!(fleet.ships["light_fighter"], 1);
        assert_eq!(fleet.cargo_metal, 10);
        assert_eq!(fleet.result["outcome"], "returned_unresolved");
        assert!(fleet.phase_due_at_unix >= fleet.arrives_at_unix);
    }
    assert_eq!(
        count(
            &world,
            "SELECT count(*) FROM admin_notifications
             WHERE notification_type = 'fleet_resolution_failed'
               AND data->>'detail' LIKE '%sabotaged battle%'"
        )
        .await,
        100
    );

    world.make_due().await;
    let mut returns = 0;
    for _ in 0..3 {
        let tick = world.tick().await;
        assert_eq!(tick.failed, 0);
        returns += tick.returns;
    }
    assert_eq!(returns, 200);
    assert_eq!(
        count(&world, "SELECT count(*) FROM combat_reports").await,
        0
    );
    assert_eq!(
        world.holdings(&world.attacker).await,
        after_fuel(raider_before, fuel)
    );
    assert_eq!(world.holdings(&world.defender).await, settler_before);
}

/// Start a worker, kill its connection in the middle of the battle and let it
/// vanish without a word. Its lease then runs out.
async fn lose_a_worker_in_battle(world: &World) {
    let database = world.db.database();
    let worker = tokio::spawn(async move {
        database
            .process_due_fleet_missions("doomed-worker", 100, 30)
            .await
    });
    let backend = loop {
        let sleeping = world
            .client
            .query_opt(
                "SELECT pid FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event = 'PgSleep'",
                &[],
            )
            .await
            .unwrap();
        if let Some(row) = sleeping {
            break row.get::<_, i32>("pid");
        }
        if worker.is_finished() {
            panic!("the battle did not hang: {:?}", worker.await);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    // Another worker cannot take the fleet while the battle runs.
    let other = world.tick().await;
    assert_eq!((other.arrivals, other.failed), (0, 0));
    worker.abort();
    world
        .client
        .execute("SELECT pg_terminate_backend($1)", &[&backend])
        .await
        .unwrap();
    // Waits for the row lock of the dying transaction.
    world
        .client
        .batch_execute(
            "UPDATE fleets SET resolution_expires_at = clock_timestamp() - INTERVAL '1 second'
             WHERE resolution_expires_at IS NOT NULL",
        )
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_crash_in_battle_is_repeated_once_and_then_counted() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "large_cargo = 20")
        .await;
    let raider_before = world.holdings(&world.attacker).await;
    let settler_before = world.holdings(&world.defender).await;
    let mut input = world.mission("raid", "attack", "planet", &[("large_cargo", 10)]);
    input.cargo_metal = 1_234;
    let fleet = world.launch(input).await.unwrap();
    world.make_due().await;

    // One crash: nothing of the half-fought battle remains, and the next
    // attempt fights it once.
    sabotage_battles(&world, "hang").await;
    lose_a_worker_in_battle(&world).await;
    assert_eq!(
        world.holdings(&world.defender).await,
        settler_before,
        "no loot before the battle is committed"
    );
    sabotage_battles(&world, "none").await;
    assert_eq!(world.tick().await.failed, 1, "the lost attempt is counted");
    skip_pauses(&world).await;
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!(one.arrivals + two.arrivals, 1);
    world.make_due().await;
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!(one.returns + two.returns, 1);
    assert_eq!(
        count(&world, "SELECT count(*) FROM combat_reports").await,
        1
    );
    let raider = world.holdings(&world.attacker).await;
    let settler = world.holdings(&world.defender).await;
    assert_eq!(raider.ships, raider_before.ships);
    assert!(raider.metal > raider_before.metal);
    assert_eq!(
        raider.metal + settler.metal,
        raider_before.metal + settler_before.metal
    );
    assert_eq!(
        raider.crystal + settler.crystal,
        raider_before.crystal + settler_before.crystal
    );
    assert_eq!(
        raider.deuterium + settler.deuterium + fleet.fuel_consumed,
        raider_before.deuterium + settler_before.deuterium
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_battle_that_always_kills_its_worker_sends_the_fleet_home_once() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "large_cargo = 20")
        .await;
    let raider_before = world.holdings(&world.attacker).await;
    let settler_before = world.holdings(&world.defender).await;
    let mut input = world.mission("raid", "attack", "planet", &[("large_cargo", 10)]);
    input.cargo_crystal = 77;
    let fleet = world.launch(input).await.unwrap();
    world.make_due().await;
    sabotage_battles(&world, "hang").await;
    for attempt in 1..=5 {
        lose_a_worker_in_battle(&world).await;
        // The first lost attempt gives no pause (FLT-018), so a second worker would
        // take the fleet at once and hang as well.
        let second = async {
            match attempt {
                1 => Default::default(),
                _ => world.tick().await,
            }
        };
        let (one, two) = tokio::join!(world.tick(), second);
        assert_eq!(one.failed + two.failed, 1, "attempt {attempt}");
        assert_eq!(one.gave_up + two.gave_up, usize::from(attempt == 5));
        // So it cannot take one worker after the other.
        let pause: Option<i64> = world
            .client
            .query_one(
                "SELECT EXTRACT(EPOCH FROM fleet.retry_at - event.occurred_at)::BIGINT
                 FROM fleets AS fleet JOIN fleet_mission_events AS event
                   ON event.fleet_id = fleet.id AND event.event_type = 'resolution_failed'
                 ORDER BY event.id DESC LIMIT 1",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(
            pause,
            [None, Some(60), Some(120), Some(240), None][attempt - 1]
        );
        skip_pauses(&world).await;
    }
    let turned = world.fleet(&fleet.id).await;
    assert_eq!(turned.status, "returning");
    assert_eq!(
        (turned.ships["large_cargo"], turned.cargo_crystal),
        (10, 77)
    );

    world.make_due().await;
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!(one.returns + two.returns, 1);
    assert_eq!(world.tick().await.returns, 0);
    assert_eq!(
        world.holdings(&world.attacker).await,
        after_fuel(raider_before, fleet.fuel_consumed)
    );
    assert_eq!(world.holdings(&world.defender).await, settler_before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_deployment_flies_home_and_a_failed_landing_is_kept() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 3")
        .await;
    let moon_id = world.moon_for(&world.attacker, 5_000).await;
    let before = world.holdings(&world.attacker).await;
    let mut input = world.mission("deploy", "deploy", "moon", &[("small_cargo", 3)]);
    let home = world.attacker.coordinates;
    (
        input.target_galaxy,
        input.target_system,
        input.target_position,
    ) = home;
    input.cargo_metal = 500;
    let fleet = world.launch(input).await.unwrap();
    assert_eq!(fleet.returns_at_unix, fleet.arrives_at_unix, "one way");
    world.make_due().await;
    world
        .client
        .batch_execute(
            "CREATE FUNCTION test_no_landing() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN RAISE EXCEPTION 'landing refused'; END $$;
             CREATE TRIGGER test_no_landing BEFORE UPDATE ON moons
             FOR EACH ROW EXECUTE FUNCTION test_no_landing();
             CREATE TRIGGER test_no_landing BEFORE UPDATE OF small_cargo ON planets
             FOR EACH ROW EXECUTE FUNCTION test_no_landing();",
        )
        .await
        .unwrap();
    for _ in 0..5 {
        assert_eq!(world.tick().await.failed, 1);
        skip_pauses(&world).await;
    }
    let turned = world.fleet(&fleet.id).await;
    assert_eq!(turned.status, "returning");
    assert_eq!(
        turned.returns_at_unix,
        turned.arrival_resolved_at_unix.unwrap() + turned.duration_seconds,
        "it flies the same way back"
    );

    // The way home is blocked as well: the fleet waits and is never dropped.
    world.make_due().await;
    for attempt in 1..=7 {
        let tick = world.tick().await;
        assert_eq!((tick.returns, tick.failed), (0, 1));
        assert_eq!(tick.gave_up, usize::from(attempt == 5), "staff hear once");
        skip_pauses(&world).await;
    }
    let held = world.fleet(&fleet.id).await;
    assert_eq!(
        (held.status.as_str(), held.ships["small_cargo"]),
        ("returning", 3)
    );

    world
        .client
        .batch_execute(
            "DROP TRIGGER test_no_landing ON planets; DROP TRIGGER test_no_landing ON moons",
        )
        .await
        .unwrap();
    assert_eq!(world.tick().await.returns, 1);
    assert_eq!(
        world.holdings(&world.attacker).await,
        after_fuel(before, fleet.fuel_consumed)
    );
    assert_eq!(
        count(
            &world,
            &format!("SELECT small_cargo FROM moons WHERE id = {moon_id}")
        )
        .await,
        0
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_destroyed_moon_neither_swallows_nor_strands_fleets() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 5, deathstar = 1")
        .await;
    let own_moon = world.moon_for(&world.attacker, 5_000).await;
    let target_moon = world.moon_for(&world.defender, 5_000).await;
    world
        .client
        .batch_execute(&format!(
            "UPDATE moons SET small_cargo = 4, deuterium = 100000 WHERE id = {own_moon}"
        ))
        .await
        .unwrap();

    let mut from_moon = world.mission("from-moon", "transport", "planet", &[("small_cargo", 4)]);
    from_moon.source_kind = FleetSourceKind::Moon;
    from_moon.origin_moon_id = Some(own_moon.to_string());
    let from_moon = world.launch(from_moon).await.unwrap();
    let mut to_moon = world.mission("to-moon", "transport", "moon", &[("small_cargo", 5)]);
    to_moon.cargo_metal = 900;
    world.launch(to_moon).await.unwrap();
    let destroyer = world
        .launch(world.mission("too-late", "destroy", "moon", &[("deathstar", 1)]))
        .await
        .unwrap();
    let settler_before = world.holdings(&world.defender).await;

    world
        .client
        .batch_execute(&format!(
            "UPDATE moons SET destroyed_at = now(), metal = 0, crystal = 0, deuterium = 0
             WHERE id IN ({own_moon}, {target_moon})"
        ))
        .await
        .unwrap();
    world.make_due().await;
    let arrived = world.tick().await;
    assert_eq!((arrived.arrivals, arrived.failed), (3, 0));
    assert_eq!(
        world.holdings(&world.defender).await.metal,
        settler_before.metal + 900,
        "the cargo went to the planet"
    );
    assert_eq!(
        world.fleet(&destroyer.id).await.result["outcome"],
        "moon_already_gone"
    );
    world.make_due().await;
    let returned = world.tick().await;
    assert_eq!((returned.returns, returned.failed), (3, 0));
    assert_eq!(world.fleet(&from_moon.id).await.status, "completed");
    assert_eq!(
        count(
            &world,
            &format!(
                "SELECT small_cargo + deathstar FROM planets WHERE id = {}",
                world.attacker.planet_id
            )
        )
        .await,
        10
    );
}
