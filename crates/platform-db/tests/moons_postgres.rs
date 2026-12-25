//! Moons against PostgreSQL: creation, orders, phalanx, jump gate and end.

mod fleet_support;

use std::collections::BTreeMap;

use fleet_support::{Player, World};
use game_economy::{Building, Location, Unit};
use game_moon::mechanics::{
    deathstar_loss_percent, destroy_chance_percent, resolve_destruction, roll_moon, MoonRules,
};
use platform_db::{
    moon_buildings, AllianceFoundInput, CargoShips, FleetSourceKind, GameplayCompletionKind,
    GameplayQueueInput, GameplayWriteError, MarketAcceptInput, MarketListingInput, MoonActionError,
    MoonRow, PhalanxMovement, PhalanxScan, TreasuryMove, TreasuryMoveInput,
};
use platform_testkit::TestDatabase;
use sha2::{Digest, Sha256};

/// Same derivation as `fleet::types::derive_phase_seed`, cut as for a moon roll.
fn phase_seed(resolution_seed: &[u8; 32], fleet_id: i32, generation: i32, domain: &[u8]) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(b"universus-fleet-resolution-v1\0");
    for field in [
        &resolution_seed[..],
        &fleet_id.to_be_bytes(),
        &generation.to_be_bytes(),
        domain,
    ] {
        hasher.update((field.len() as u64).to_be_bytes());
        hasher.update(field);
    }
    u64::from_le_bytes(hasher.finalize()[..8].try_into().unwrap())
}

/// The first resolution seed for which `wanted` holds.
fn seed_where(
    fleet_id: i32,
    generation: i32,
    domain: &[u8],
    wanted: impl Fn(u64) -> bool,
) -> [u8; 32] {
    (0_u32..100_000)
        .map(|number| {
            let mut seed = [0_u8; 32];
            seed[..4].copy_from_slice(&number.to_be_bytes());
            seed
        })
        .find(|seed| wanted(phase_seed(seed, fleet_id, generation, domain)))
        .expect("a seed with this result")
}

/// Fix the outcome of a fleet that is under way.
async fn fix_seed(world: &World, fleet_id: &str, domain: &[u8], wanted: impl Fn(u64) -> bool) {
    let id = fleet_id.parse::<i32>().unwrap();
    let generation = world
        .client
        .query_one("SELECT phase_generation FROM fleets WHERE id = $1", &[&id])
        .await
        .unwrap()
        .get("phase_generation");
    let seed = seed_where(id, generation, domain, wanted);
    world
        .client
        .batch_execute("ALTER TABLE fleets DISABLE TRIGGER fleets_launch_facts_immutable")
        .await
        .unwrap();
    world
        .client
        .execute(
            "UPDATE fleets SET resolution_seed = $2 WHERE id = $1",
            &[&id, &&seed[..]],
        )
        .await
        .unwrap();
    world
        .client
        .batch_execute("ALTER TABLE fleets ENABLE TRIGGER fleets_launch_facts_immutable")
        .await
        .unwrap();
}

async fn set_moon(world: &World, moon_id: i32, values: &str) {
    world
        .client
        .batch_execute(&format!("UPDATE moons SET {values} WHERE id = {moon_id}"))
        .await
        .unwrap();
}

async fn own_moon(world: &World, player: &Player, moon_id: i32) -> MoonRow {
    world
        .database
        .moon_for_user(&player.id, moon_id)
        .await
        .unwrap()
        .expect("own moon")
}

async fn economy_score(world: &World, player: &Player) -> i64 {
    world
        .database
        .gameplay_score_for_user(&player.id)
        .await
        .unwrap()
        .map_or(0, |score| score.economy_score)
}

fn building(player: &Player, building: Building, level: i32) -> GameplayQueueInput {
    let cost = building.cost(level).unwrap();
    GameplayQueueInput {
        user_id: player.id.clone(),
        planet_id: player.planet_id.to_string(),
        item_type: building.key().to_string(),
        target_level: Some(level),
        quantity: None,
        metal_cost: cost.metal,
        crystal_cost: cost.crystal,
        deuterium_cost: cost.deuterium,
        energy_required: 0,
        duration_seconds: 0,
    }
}

fn units(player: &Player, unit: Unit, quantity: i64) -> GameplayQueueInput {
    let cost = unit.spec().cost.times(quantity).unwrap();
    GameplayQueueInput {
        item_type: unit.key().to_string(),
        target_level: None,
        quantity: Some(quantity),
        metal_cost: cost.metal,
        crystal_cost: cost.crystal,
        deuterium_cost: cost.deuterium,
        ..building(player, Building::LunarBase, 1)
    }
}

async fn finish_orders(world: &World) {
    let result = world
        .database
        .process_due_gameplay_queues(100)
        .await
        .unwrap();
    assert_eq!(result.failed, 0, "{result:?}");
}

fn ships(entries: &[(&str, i64)]) -> BTreeMap<String, i64> {
    entries
        .iter()
        .map(|(ship, count)| (ship.to_string(), *count))
        .collect()
}

/// GAM-4, MOO-001 to MOO-005.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_million_debris_and_a_winning_seed_create_one_moon() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "deathstar = 200")
        .await;
    let rules = MoonRules::default();
    // The first battle loses its roll, the second wins it.
    for (round, wins) in [(0, false), (1, true)] {
        world
            .stock(world.defender.planet_id, "light_fighter = 2000")
            .await;
        let fleet = world
            .launch(world.mission(
                &format!("battle-{round}"),
                "attack",
                "planet",
                &[("deathstar", 100)],
            ))
            .await
            .unwrap();
        fix_seed(&world, &fleet.id, b"moon-creation", |seed| {
            roll_moon(2_000_000, 0, seed, &rules).is_some() == wins
        })
        .await;
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
        let debris = world
            .number(
                "SELECT debris_metal + debris_crystal FROM combat_reports ORDER BY id DESC LIMIT 1",
            )
            .await;
        assert!(debris >= 2_000_000, "{debris}");
        let moons = world
            .database
            .moons_for_user(&world.defender.id)
            .await
            .unwrap();
        assert_eq!(moons.len(), usize::from(wins));
    }
    let moons = world
        .database
        .moons_for_user(&world.defender.id)
        .await
        .unwrap();
    // 20 percent: 2,000 + 250 * 20 km, up to 200 km off.
    assert!(
        (6_800..=7_200).contains(&moons[0].diameter),
        "{:?}",
        moons[0]
    );
    assert_eq!((moons[0].fields.total, moons[0].fields.used), (1, 0));
    assert_eq!(moons[0].planet_id, world.defender.planet_id);
    assert!(moons[0].buildings.values().all(|level| *level == 0));
    // The attacker gets nothing, and there is no moon that nobody made.
    for other in [&world.attacker, &world.outsider] {
        assert!(world
            .database
            .moons_for_user(&other.id)
            .await
            .unwrap()
            .is_empty());
    }
}

/// MOO-018: every function answers for another player's moon as if there were
/// none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_players_moon_is_not_found() {
    let world = World::create().await;
    let moon_id = world.moon_for(&world.defender, 5_000).await;
    set_moon(
        &world,
        moon_id,
        "lunar_base = 3, sensor_phalanx = 3, jump_gate = 1, moon_shipyard = 1,
         metal = 9000000, crystal = 9000000, deuterium = 9000000, cruiser = 5",
    )
    .await;
    let own = world.moon_for(&world.attacker, 5_000).await;
    set_moon(&world, own, "jump_gate = 1, cruiser = 5").await;
    let order = world
        .database
        .moon_enqueue_building(
            &moon_id.to_string(),
            &building(&world.defender, Building::LunarBase, 4),
        )
        .await
        .unwrap();

    let database = &world.database;
    let intruder = &world.attacker;
    let moon = moon_id.to_string();
    assert_eq!(
        database.moon_for_user(&intruder.id, moon_id).await.unwrap(),
        None
    );
    assert_eq!(
        database
            .moon_of_planet_for_user(&intruder.id, world.defender.planet_id)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        database.moon_order_context(&intruder.id, &moon).await,
        Ok(None)
    );
    assert_eq!(
        database.moon_construction_queue(&intruder.id, &moon).await,
        Ok(Vec::new())
    );
    assert_eq!(
        database.phalanx_scans(&intruder.id, moon_id).await,
        Ok(None)
    );
    assert_eq!(
        database
            .moon_enqueue_building(&moon, &building(intruder, Building::LunarBase, 4))
            .await,
        Err(GameplayWriteError::NotFound)
    );
    assert_eq!(
        database
            .moon_enqueue_units(&moon, &units(intruder, Unit::Cruiser, 1))
            .await,
        Err(GameplayWriteError::NotFound)
    );
    for (user, moon) in [(intruder, moon.clone()), (&world.defender, own.to_string())] {
        assert_eq!(
            database
                .moon_cancel_order(GameplayCompletionKind::Building, &user.id, &moon, &order.id)
                .await,
            Err(GameplayWriteError::NotFound)
        );
    }
    // Nor through the route for planets.
    assert_eq!(
        database
            .gameplay_cancel_order(
                GameplayCompletionKind::Building,
                &world.defender.id,
                None,
                &order.id
            )
            .await,
        Err(GameplayWriteError::NotFound)
    );
    assert_eq!(
        database
            .phalanx_scan(&intruder.id, moon_id, intruder.coordinates)
            .await,
        Err(MoonActionError::NotFound)
    );
    for (from, to) in [(own, moon_id), (moon_id, own)] {
        assert_eq!(
            database
                .jump_ships(&intruder.id, from, to, &ships(&[("cruiser", 1)]))
                .await,
            Err(MoonActionError::NotFound)
        );
    }
    // What the map shows is open to all of the universe.
    let public = database
        .public_moon(&intruder.id, moon_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((public.owner.as_str(), public.diameter), ("Settler", 5_000));
}

/// MOO-009 to MOO-014, MOO-017.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moon_buildings_are_paid_by_the_moon_and_use_its_fields() {
    let world = World::create().await;
    let player = &world.defender;
    let moon_id = world.moon_for(player, 5_000).await;
    let moon = moon_id.to_string();
    set_moon(
        &world,
        moon_id,
        "metal = 100000, crystal = 100000, deuterium = 1000",
    )
    .await;
    let planet_before = world
        .number(&format!(
            "SELECT metal FROM planets WHERE id = {}",
            player.planet_id
        ))
        .await;
    let database = &world.database;

    let robotics = building(player, Building::RoboticsFactory, 1);
    assert!(matches!(
        database.moon_enqueue_building(&moon, &robotics).await,
        Err(GameplayWriteError::Conflict(_))
    ));
    for forbidden in ["metal_mine", "missile_silo", "solar_plant"] {
        let input = GameplayQueueInput {
            item_type: forbidden.to_string(),
            ..robotics.clone()
        };
        assert!(matches!(
            database.moon_enqueue_building(&moon, &input).await,
            Err(GameplayWriteError::Invalid(_))
        ));
    }

    let base = building(player, Building::LunarBase, 1);
    let slow = GameplayQueueInput {
        duration_seconds: 3_600,
        ..base.clone()
    };
    let order = database.moon_enqueue_building(&moon, &slow).await.unwrap();
    assert_eq!(order.status, "queued");
    // Its one field is taken, and the base does not stand yet.
    assert!(matches!(
        database
            .moon_enqueue_building(&moon, &building(player, Building::LunarBase, 2))
            .await,
        Err(GameplayWriteError::Conflict(_))
    ));
    let paid = own_moon(&world, player, moon_id).await;
    assert_eq!((paid.metal, paid.crystal), (80_000, 60_000));

    // A cancelled order returns to the moon. Then it is built.
    let refund = database
        .moon_cancel_order(
            GameplayCompletionKind::Building,
            &player.id,
            &moon,
            &order.id,
        )
        .await
        .unwrap();
    assert_eq!(
        (refund.metal, refund.moon_id.as_deref()),
        (20_000, Some(moon.as_str()))
    );
    assert_eq!(own_moon(&world, player, moon_id).await.metal, 100_000);
    database.moon_enqueue_building(&moon, &base).await.unwrap();
    finish_orders(&world).await;
    let built = own_moon(&world, player, moon_id).await;
    assert_eq!((built.fields.total, built.fields.used), (4, 1));
    assert_eq!(economy_score(&world, player).await, 60);

    // Three fields are left: two orders wait behind the first, a fourth does not
    // fit. Each is paid when it starts.
    for level in 1..=3 {
        let input = GameplayQueueInput {
            duration_seconds: 3_600,
            ..building(player, Building::RoboticsFactory, level)
        };
        let order = database.moon_enqueue_building(&moon, &input).await.unwrap();
        assert_eq!(order.status, if level == 1 { "queued" } else { "waiting" });
    }
    assert!(matches!(
        database
            .moon_enqueue_building(&moon, &building(player, Building::RoboticsFactory, 4))
            .await,
        Err(GameplayWriteError::Conflict(_))
    ));
    let queue = database
        .moon_construction_queue(&player.id, &moon)
        .await
        .unwrap();
    assert_eq!(queue.len(), 3);
    assert!(queue[2].finishes_in_seconds > queue[0].finishes_in_seconds);
    // They are orders of the moon, not of the planet.
    assert!(database
        .gameplay_construction_queue_for_user(&player.id)
        .await
        .unwrap()
        .is_empty());
    let planet_order = GameplayQueueInput {
        metal_cost: 1,
        ..building(player, Building::RoboticsFactory, 1)
    };
    assert_eq!(
        database
            .gameplay_enqueue_building(&planet_order)
            .await
            .unwrap()
            .status,
        "queued"
    );
    world
        .client
        .batch_execute(
            "UPDATE construction_queue SET end_time = start_time WHERE status = 'queued'",
        )
        .await
        .unwrap();
    finish_orders(&world).await;
    let moon_row = own_moon(&world, player, moon_id).await;
    assert_eq!(moon_row.buildings["robotics_factory"], 1);
    assert_eq!(
        moon_row.metal,
        80_000 - 400 - 800,
        "the second level is paid at its start"
    );
    let planet_now = world
        .number(&format!(
            "SELECT metal FROM planets WHERE id = {}",
            player.planet_id
        ))
        .await;
    assert!(
        planet_now >= planet_before - 1,
        "the moon does not pay with the planet's stock"
    );
}

/// MOO-015, MOO-016.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_moon_shipyard_builds_ships_and_defences_on_the_moon() {
    let world = World::create().await;
    let player = &world.defender;
    let moon_id = world.moon_for(player, 5_000).await;
    let moon = moon_id.to_string();
    set_moon(
        &world,
        moon_id,
        "lunar_base = 1, moon_shipyard = 2, metal = 200000, crystal = 200000, deuterium = 200000",
    )
    .await;
    let database = &world.database;
    for unit in [
        Unit::SolarSatellite,
        Unit::Excavator,
        Unit::InterplanetaryMissile,
        Unit::AntiBallisticMissile,
    ] {
        assert!(matches!(
            database
                .moon_enqueue_units(&moon, &units(player, unit, 1))
                .await,
            Err(GameplayWriteError::Invalid(_))
        ));
    }
    for (unit, count) in [
        (Unit::Cruiser, 2),
        (Unit::RocketLauncher, 10),
        (Unit::SmallShieldDome, 1),
    ] {
        database
            .moon_enqueue_units(&moon, &units(player, unit, count))
            .await
            .unwrap();
    }
    assert!(matches!(
        database
            .moon_enqueue_units(&moon, &units(player, Unit::SmallShieldDome, 1))
            .await,
        Err(GameplayWriteError::Invalid(_))
    ));
    // A shipyard in use is not rebuilt, and the planet's shipyard is free.
    assert!(matches!(
        database
            .moon_enqueue_building(&moon, &building(player, Building::Shipyard, 3))
            .await,
        Err(GameplayWriteError::Conflict(_))
    ));
    assert_eq!(
        database
            .moon_shipyard_queue(&player.id, &moon)
            .await
            .unwrap()
            .len(),
        3
    );
    finish_orders(&world).await;
    let built = own_moon(&world, player, moon_id).await;
    assert_eq!(built.ships["cruiser"], 2);
    assert!(!built.ships.contains_key("excavator"));
    for unit in [Unit::Surveyor, Unit::Salvager] {
        database
            .moon_enqueue_units(&moon, &units(player, unit, 1))
            .await
            .unwrap();
    }
    finish_orders(&world).await;
    let specialists = own_moon(&world, player, moon_id).await;
    assert_eq!(specialists.ships["surveyor"], 1);
    assert_eq!(specialists.ships["salvager"], 1);
    assert_eq!(built.defences["rocket_launcher"], 10);
    assert_eq!(built.defences["small_shield_dome"], 1);
    assert_eq!(
        world
            .number(&format!(
                "SELECT cruiser FROM planets WHERE id = {}",
                player.planet_id
            ))
            .await,
        0
    );
}

/// VAC-004: moon orders pause, and nothing on the moon can be ordered or used.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn vacation_stops_everything_on_a_moon() {
    let world = World::create().await;
    let player = &world.defender;
    let moon_id = world.moon_for(player, 5_000).await;
    let other = {
        let outpost = world
            .client
            .query_one(
                "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
                 VALUES ($1, $2, 'Outpost', 9, 499, 15) RETURNING id",
                &[&player.user_id, &world.universe_id],
            )
            .await
            .unwrap()
            .get("id");
        let outpost = Player {
            id: player.id.clone(),
            user_id: player.user_id,
            planet_id: outpost,
            coordinates: (9, 499, 15),
        };
        world.moon_for(&outpost, 5_000).await
    };
    for id in [moon_id, other] {
        set_moon(
            &world,
            id,
            "lunar_base = 2, sensor_phalanx = 1, jump_gate = 1, metal = 900000,
             crystal = 900000, deuterium = 900000, cruiser = 5",
        )
        .await;
    }
    let moon = moon_id.to_string();
    let database = &world.database;
    let order = GameplayQueueInput {
        duration_seconds: 1,
        ..building(player, Building::LunarBase, 3)
    };
    database.moon_enqueue_building(&moon, &order).await.unwrap();
    database.gameplay_start_vacation(&player.id).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
    finish_orders(&world).await;
    let queue = database
        .moon_construction_queue(&player.id, &moon)
        .await
        .unwrap();
    assert_eq!(queue[0].status, "paused");

    assert!(matches!(
        database
            .moon_enqueue_building(&moon, &building(player, Building::JumpGate, 2))
            .await,
        Err(GameplayWriteError::Conflict(_))
    ));
    assert!(matches!(
        database
            .phalanx_scan(&player.id, moon_id, player.coordinates)
            .await,
        Err(MoonActionError::Conflict(_))
    ));
    assert!(matches!(
        database
            .jump_ships(&player.id, moon_id, other, &ships(&[("cruiser", 1)]))
            .await,
        Err(MoonActionError::Conflict(_))
    ));
    let context = database
        .moon_order_context(&player.id, &moon)
        .await
        .unwrap()
        .unwrap();
    assert!(context.building_refusal(Building::LunarBase).is_some());
}

async fn scan(world: &World, moon_id: i32, target: (i32, i32, i32)) -> PhalanxScan {
    set_moon(world, moon_id, "last_scan_time = NULL").await;
    world
        .database
        .phalanx_scan(&world.outsider.id, moon_id, target)
        .await
        .unwrap()
}

fn missions(scan: &PhalanxScan) -> Vec<(&str, bool)> {
    let mut missions = scan
        .movements
        .iter()
        .map(|movement: &PhalanxMovement| (movement.mission_type.as_str(), movement.returning))
        .collect::<Vec<_>>();
    missions.sort_unstable();
    missions
}

/// MOO-019 to MOO-028.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phalanx_of_level_three_reaches_eight_systems_and_hides_moon_legs() {
    let mut world = World::create().await;
    world.move_next_to_attacker(2).await;
    let (galaxy, system, position) = (4, 100, 5);
    world
        .client
        .batch_execute(&format!(
            "UPDATE planets SET galaxy = {galaxy}, system = {system} WHERE id IN ({}, {});
             UPDATE planets SET galaxy = {galaxy}, system = {system} + 8, position = 9
             WHERE id = {};",
            world.attacker.planet_id, world.defender.planet_id, world.outsider.planet_id
        ))
        .await
        .unwrap();
    world.attacker.coordinates = (galaxy, system, position);
    world.defender.coordinates = (galaxy, system, position + 2);
    let watcher = world.moon_for(&world.outsider, 5_000).await;
    set_moon(
        &world,
        watcher,
        "lunar_base = 1, sensor_phalanx = 3, deuterium = 100000",
    )
    .await;
    world
        .stock(
            world.attacker.planet_id,
            "small_cargo = 40, cruiser = 40, recycler = 5",
        )
        .await;
    let own_moon_id = world.moon_for(&world.attacker, 5_000).await;
    set_moon(&world, own_moon_id, "small_cargo = 5, deuterium = 50000").await;
    world.moon_for(&world.defender, 5_000).await;
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES ({}, {galaxy}, {system}, {position} + 2, 5000, 5000)",
            world.universe_id
        ))
        .await
        .unwrap();

    let transport = world
        .launch(world.mission("t", "transport", "planet", &[("small_cargo", 5)]))
        .await
        .unwrap();
    let attack = world
        .launch(world.mission("a", "attack", "planet", &[("cruiser", 5)]))
        .await
        .unwrap();
    for (command, mission, target, ship) in [
        ("tm", "transport", "moon", "small_cargo"),
        ("h", "harvest", "debris", "recycler"),
    ] {
        world
            .launch(world.mission(command, mission, target, &[(ship, 1)]))
            .await
            .unwrap();
    }
    let mut from_moon = world.mission("fm", "transport", "planet", &[("small_cargo", 1)]);
    from_moon.source_kind = FleetSourceKind::Moon;
    from_moon.origin_moon_id = Some(own_moon_id.to_string());
    world.launch(from_moon).await.unwrap();

    let target = world.defender.coordinates;
    let first = scan(&world, watcher, target).await;
    assert_eq!(missions(&first), [("attack", false), ("transport", false)]);
    assert_eq!(
        (first.deuterium_cost, first.deuterium_left),
        (5_000, 95_000)
    );
    // The planet a fleet started from shows it as well.
    let origin = scan(&world, watcher, world.attacker.coordinates).await;
    assert_eq!(missions(&origin), [("attack", false), ("transport", false)]);
    let seen = first
        .movements
        .iter()
        .find(|movement| movement.mission_type == "attack")
        .unwrap();
    assert!((seen.arrives_at.unwrap() - attack.arrives_at_unix).abs() <= 1);
    assert_eq!(seen.origin, world.attacker.coordinates);
    assert_eq!(seen.destination, target);

    // MOO-025: after a recall the next scan shows the return.
    world
        .database
        .recall_fleet(&world.attacker.id, world.universe_id, &transport.id)
        .await
        .unwrap();
    let recalled = scan(&world, watcher, target).await;
    assert_eq!(
        missions(&recalled),
        [("attack", false), ("transport", true)]
    );
    let back = recalled
        .movements
        .iter()
        .find(|movement| movement.returning)
        .unwrap();
    assert!(back.arrives_at.is_none() && back.returns_at.is_some());

    // A refused scan costs nothing (MOO-027).
    let left = own_moon(&world, &world.outsider, watcher).await.deuterium;
    assert_eq!(left, 85_000);
    let refuse = |target| {
        world
            .database
            .phalanx_scan(&world.outsider.id, watcher, target)
    };
    assert!(matches!(
        refuse(target).await,
        Err(MoonActionError::Waiting { seconds: 1..=3, .. })
    ));
    set_moon(&world, watcher, "last_scan_time = NULL").await;
    assert!(matches!(
        refuse((galaxy, system + 1, 12)).await,
        Err(MoonActionError::Invalid(_))
    ));
    set_moon(&world, watcher, "sensor_phalanx = 2").await;
    assert!(matches!(
        refuse(target).await,
        Err(MoonActionError::Invalid(_))
    ));
    set_moon(&world, watcher, "sensor_phalanx = 3, deuterium = 4999").await;
    assert!(matches!(
        refuse(target).await,
        Err(MoonActionError::Invalid(_))
    ));
    set_moon(&world, watcher, "deuterium = 85000").await;
    world
        .client
        .batch_execute(&format!(
            "UPDATE users SET vacation_mode = TRUE WHERE id = {}",
            world.defender.user_id
        ))
        .await
        .unwrap();
    assert!(matches!(
        refuse(target).await,
        Err(MoonActionError::Conflict(_))
    ));
    world
        .client
        .batch_execute("UPDATE users SET vacation_mode = FALSE")
        .await
        .unwrap();
    world.setting("moon.daily_scan_limit", "3").await;
    assert!(matches!(
        refuse(target).await,
        Err(MoonActionError::Waiting { seconds, .. }) if (1..=86_400).contains(&seconds)
    ));
    assert_eq!(
        own_moon(&world, &world.outsider, watcher).await.deuterium,
        85_000
    );
    let log = world
        .database
        .phalanx_scans(&world.outsider.id, watcher)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(log.len(), 3);
    assert_eq!((log[2].target, log[2].movements), (target, 2));
    // MOO-028: nobody was told.
    assert!(world
        .notices(&world.defender)
        .await
        .iter()
        .all(|(kind, _)| !kind.contains("phalanx") && !kind.contains("scan")));

    // Two scans at once share one cooldown.
    world.setting("moon.daily_scan_limit", "0").await;
    let (one, two) = tokio::join!(refuse(target), refuse(target));
    assert!(one.is_ok() != two.is_ok(), "{one:?} {two:?}");
}

/// Two moons of the attacker with a gate each, and ships and stock on the first.
async fn gates(world: &World) -> (i32, i32) {
    let from = world.moon_for(&world.attacker, 5_000).await;
    let outpost = world
        .client
        .query_one(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             VALUES ($1, $2, 'Outpost', 9, 498, 14) RETURNING id",
            &[&world.attacker.user_id, &world.universe_id],
        )
        .await
        .unwrap()
        .get("id");
    let outpost = Player {
        id: world.attacker.id.clone(),
        user_id: world.attacker.user_id,
        planet_id: outpost,
        coordinates: (9, 498, 14),
    };
    let to = world.moon_for(&outpost, 5_000).await;
    set_moon(
        world,
        from,
        "jump_gate = 1, cruiser = 10, solar_satellite = 3, rocket_launcher = 4,
         metal = 7000, crystal = 6000, deuterium = 5000",
    )
    .await;
    set_moon(world, to, "jump_gate = 1").await;
    (from, to)
}

/// MOO-029 to MOO-034.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_jump_moves_ships_only_and_starts_both_cooldowns() {
    let world = World::create().await;
    let player = &world.attacker;
    let (from, to) = gates(&world).await;
    let jump = |from: i32, to: i32, chosen: &[(&str, i64)]| {
        let chosen = ships(chosen);
        let world = &world;
        async move {
            world
                .database
                .jump_ships(&world.attacker.id, from, to, &chosen)
                .await
        }
    };
    let before = own_moon(&world, player, from).await;
    for refused in [
        &[][..],
        &[("cruiser", 11)],
        &[("cruiser", 0)],
        &[("cruiser", -1)],
        &[("solar_satellite", 1)],
        &[("rocket_launcher", 1)],
        &[("no_such_ship", 1)],
        &[("cruiser", 1), ("battleship", 1)],
    ] {
        assert!(
            matches!(
                jump(from, to, refused).await,
                Err(MoonActionError::Invalid(_))
            ),
            "{refused:?}"
        );
    }
    assert!(matches!(
        jump(from, from, &[("cruiser", 1)]).await,
        Err(MoonActionError::Invalid(_))
    ));
    set_moon(&world, to, "jump_gate = 0").await;
    assert!(matches!(
        jump(from, to, &[("cruiser", 1)]).await,
        Err(MoonActionError::Conflict(_))
    ));
    set_moon(&world, to, "jump_gate = 1").await;
    assert_eq!(own_moon(&world, player, from).await, before);

    let done = jump(from, to, &[("cruiser", 4)]).await.unwrap();
    assert_eq!(done.cooldown_seconds, 3_600);
    let (left, arrived) = (
        own_moon(&world, player, from).await,
        own_moon(&world, player, to).await,
    );
    assert_eq!((left.ships["cruiser"], arrived.ships["cruiser"]), (6, 4));
    assert_eq!(
        (left.metal, left.crystal, left.deuterium),
        (7_000, 6_000, 5_000)
    );
    assert_eq!(
        (arrived.metal, arrived.crystal, arrived.deuterium),
        (0, 0, 0)
    );
    for moon in [&left, &arrived] {
        assert!((3_590..=3_600).contains(&moon.jump_ready_in_seconds.unwrap()));
    }
    for (from, to) in [(from, to), (to, from)] {
        assert!(matches!(
            jump(from, to, &[("cruiser", 1)]).await,
            Err(MoonActionError::Waiting {
                seconds: 3_590..=3_600,
                ..
            })
        ));
    }

    // Eight jumps at once, in both directions, are one jump.
    set_moon(&world, from, "last_jump_time = NULL").await;
    set_moon(&world, to, "last_jump_time = NULL").await;
    let mut jumps = tokio::task::JoinSet::new();
    for number in 0..8 {
        let (database, user) = (world.database.clone(), player.id.clone());
        let (start, end) = if number % 2 == 0 {
            (from, to)
        } else {
            (to, from)
        };
        jumps.spawn(async move {
            database
                .jump_ships(&user, start, end, &ships(&[("cruiser", 3)]))
                .await
        });
    }
    let mut succeeded = 0;
    while let Some(result) = jumps.join_next().await {
        match result.unwrap() {
            Ok(_) => succeeded += 1,
            Err(MoonActionError::Waiting { .. }) => {}
            Err(error) => panic!("{error:?}"),
        }
    }
    assert_eq!(succeeded, 1);
    let total = own_moon(&world, player, from).await.ships["cruiser"]
        + own_moon(&world, player, to).await.ships["cruiser"];
    assert_eq!(total, 10);
}

/// MOO-038.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_destroy_mission_per_moon_and_hour() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "deathstar = 20")
        .await;
    world.moon_for(&world.defender, 5_000).await;
    let destroy = |command: &str| world.mission(command, "destroy", "moon", &[("deathstar", 1)]);

    // A refused launch does not count.
    assert!(world
        .launch(world.mission("many", "destroy", "moon", &[("deathstar", 21)]))
        .await
        .is_err());
    let (one, two) = tokio::join!(world.launch(destroy("one")), world.launch(destroy("two")));
    assert!(one.is_ok() != two.is_ok(), "{one:?} {two:?}");
    let sent = one.or(two).unwrap();
    // The same command again is the same launch, not another one.
    assert_eq!(
        world.launch(destroy(&sent.command_id)).await.unwrap().id,
        sent.id
    );
    // The launch counts, whether or not it is recalled.
    world
        .database
        .recall_fleet(&world.attacker.id, world.universe_id, &sent.id)
        .await
        .unwrap();
    let refused = world.launch(destroy("three")).await.unwrap_err();
    let seconds = refused
        .strip_prefix("RateLimited { retry_after_seconds: ")
        .and_then(|rest| rest.trim_end_matches(" }").parse::<i64>().ok())
        .unwrap_or_else(|| panic!("{refused}"));
    assert!((3_500..=3_600).contains(&seconds), "{refused}");
    assert_eq!(
        world
            .number("SELECT count(*) FROM fleets WHERE mission_type = 'destroy'")
            .await,
        1
    );
    // Other missions and other moons are not concerned.
    world
        .launch(world.mission("raid", "attack", "moon", &[("deathstar", 1)]))
        .await
        .unwrap();

    // The default is 60 minutes.
    let departed = |minutes: i32| {
        format!(
            "ALTER TABLE fleets DISABLE TRIGGER fleets_launch_facts_immutable;
             UPDATE fleets SET departed_at = clock_timestamp() - INTERVAL '{minutes} minutes'
             WHERE mission_type = 'destroy';
             ALTER TABLE fleets ENABLE TRIGGER fleets_launch_facts_immutable;"
        )
    };
    world.client.batch_execute(&departed(59)).await.unwrap();
    assert!(world.launch(destroy("early")).await.is_err());
    world.client.batch_execute(&departed(60)).await.unwrap();
    world.launch(destroy("later")).await.unwrap();
    assert!(world.launch(destroy("again")).await.is_err());

    // 0 is a value staff can save, and turns the limit off.
    let key = "moon.destroy_launch_pause_seconds";
    let admin = world.attacker.user_id;
    assert!(world
        .database
        .set_setting(key, "-1", admin, None)
        .await
        .is_err());
    world
        .database
        .set_setting(key, "0", admin, None)
        .await
        .unwrap();
    for command in ["off-one", "off-two"] {
        world.launch(destroy(command)).await.unwrap();
    }
}

/// MOO-044 and MOO-048, RNK-002.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_destroyed_moon_takes_everything_on_it_and_its_points() {
    let world = World::create().await;
    let player = &world.defender;
    world
        .stock(world.attacker.planet_id, "deathstar = 100")
        .await;
    let moon_id = world.moon_for(player, 4_000).await;
    let moon = moon_id.to_string();
    set_moon(
        &world,
        moon_id,
        "metal = 900000, crystal = 900000, deuterium = 900000",
    )
    .await;
    let database = &world.database;
    let points_before = economy_score(&world, player).await;
    for level in 1..=2 {
        database
            .moon_enqueue_building(&moon, &building(player, Building::LunarBase, level))
            .await
            .unwrap();
        finish_orders(&world).await;
    }
    assert_eq!(economy_score(&world, player).await, points_before + 180);
    set_moon(&world, moon_id, "moon_shipyard = 2, cruiser = 1").await;
    let slow = |input: GameplayQueueInput| GameplayQueueInput {
        duration_seconds: 86_400,
        ..input
    };
    for level in 3..=4 {
        database
            .moon_enqueue_building(&moon, &slow(building(player, Building::LunarBase, level)))
            .await
            .unwrap();
    }
    database
        .moon_enqueue_units(&moon, &slow(units(player, Unit::LightFighter, 5)))
        .await
        .unwrap();
    let planet_sql = format!(
        "SELECT metal::BIGINT FROM planets WHERE id = {}",
        player.planet_id
    );
    let planet_metal = world.number(&planet_sql).await;

    let fleet = world
        .launch(world.mission("destroy", "destroy", "moon", &[("deathstar", 100)]))
        .await
        .unwrap();
    // 100 deathstars at 4,000 km: certain.
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    let attempt = &world.fleet(&fleet.id).await.result["moonDestruction"];
    assert_eq!(attempt["moonDestroyed"], true);

    assert_eq!(database.moon_for_user(&player.id, moon_id).await, Ok(None));
    assert_eq!(economy_score(&world, player).await, points_before);
    let columns = moon_buildings()
        .filter_map(|building| building.column(Location::Moon))
        .chain(["metal", "crystal", "deuterium", "cruiser"])
        .collect::<Vec<_>>()
        .join(" + ");
    assert_eq!(
        world
            .number(&format!(
                "SELECT ({columns})::BIGINT FROM moons
                 WHERE id = {moon_id} AND destroyed_at IS NOT NULL"
            ))
            .await,
        0
    );
    for queue in ["construction_queue", "shipyard_queue"] {
        assert_eq!(
            world
                .number(&format!(
                    "SELECT count(*) FROM {queue} WHERE moon_id = {moon_id}
                       AND (status NOT IN ('completed', 'cancelled') OR refund_state = 'owed')"
                ))
                .await,
            0,
            "{queue}"
        );
    }
    finish_orders(&world).await;
    assert!(
        world.number(&planet_sql).await - planet_metal < 1_000,
        "no refund"
    );
    assert_eq!(
        database
            .moon_enqueue_building(&moon, &building(player, Building::LunarBase, 1))
            .await,
        Err(GameplayWriteError::NotFound)
    );
    // The planet can get another moon.
    let next = world.moon_for(player, 3_000).await;
    assert_eq!(
        database.moons_for_user(&player.id).await.unwrap()[0].id,
        next
    );
}

/// MOO-041 to MOO-043, with the seeds that fleets derive.
#[test]
fn ten_thousand_attacks_follow_the_formula() {
    let rules = MoonRules::default();
    for (deathstars, diameter) in [(1_i64, 4_000), (1, 9_000), (4, 7_000), (9, 8_500)] {
        let (mut destroyed, mut failed, mut lost) = (0_u32, 0_u32, 0_i64);
        for number in 0_u32..10_000 {
            let mut seed = [0_u8; 32];
            seed[..4].copy_from_slice(&number.to_be_bytes());
            let seed = phase_seed(&seed, 7, 0, b"moon-destruction");
            let outcome = resolve_destruction(deathstars, diameter, seed, &rules);
            if outcome.moon_destroyed {
                destroyed += 1;
                assert_eq!(outcome.deathstars_lost, 0);
            } else {
                failed += 1;
                lost += outcome.deathstars_lost;
            }
        }
        let chance = f64::from(destroyed) / 100.0;
        let formula =
            ((100.0 - f64::from(diameter).sqrt()) * (deathstars as f64).sqrt()).min(100.0);
        assert!((destroy_chance_percent(deathstars, diameter, &rules) - formula).abs() < 1e-9);
        assert!(
            (chance - formula).abs() < 2.0,
            "{chance} instead of {formula}"
        );
        let risk = lost as f64 * 100.0 / (f64::from(failed) * deathstars as f64);
        let expected = f64::from(diameter).sqrt() / 2.0;
        assert!((deathstar_loss_percent(diameter, &rules) - expected).abs() < 1e-9);
        assert!(
            (risk - expected).abs() < 2.0,
            "{risk} instead of {expected}"
        );
    }
}

/// Steps 140 and 141 on a database that is already in use, and twice. Such a
/// database has step 222, which has a higher number but is older.
#[tokio::test]
async fn an_existing_database_gets_moon_orders_and_settings() {
    let db = TestDatabase::create_empty().await;
    db.migrate().await;
    let client = db.client().await;
    client
        .batch_execute(
            "DROP TABLE phalanx_scans;
             DROP INDEX idx_construction_queue_due_anywhere, idx_shipyard_queue_due_anywhere,
                        idx_construction_queue_waiting_moon, idx_shipyard_queue_waiting_moon,
                        idx_fleets_moving_from, idx_fleets_moving_to;
             DELETE FROM config_parameters
             WHERE parameter_key IN
                ('moon.daily_scan_limit', 'moon.destroy_launch_pause_seconds');
             DELETE FROM universus_schema_migrations WHERE version IN (140, 141);
             INSERT INTO users (username, email, password_hash)
             VALUES ('Early', 'early@example.test', '!');
             INSERT INTO planets (user_id, name, galaxy, system, position)
             VALUES (1, 'Prime', 1, 1, 1);
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, user_id, universe_id, 'Luna', 5000, 1 FROM planets;
             INSERT INTO construction_queue
                (moon_id, location_type, building_type, level, end_time, status, paid,
                 metal_cost, crystal_cost, deuterium_cost)
             VALUES (1, 'moon', 'lunar_base', 1, now() - INTERVAL '1 hour', 'queued', TRUE,
                     20000, 40000, 0);",
        )
        .await
        .unwrap();
    db.migrate().await;
    for step in [
        include_str!("../../../database/sql/steps/140_moon_orders_and_scans.sql"),
        include_str!("../../../database/sql/steps/141_moon_settings.sql"),
    ] {
        client.batch_execute(step).await.unwrap();
    }
    let database = db.database();
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((result.buildings, result.failed), (1, 0));
    let moon = database.moon_for_user("1", 1).await.unwrap().unwrap();
    assert_eq!(moon.buildings["lunar_base"], 1);
    let limits = database.balance_settings().await.unwrap().moon_limits;
    assert_eq!(
        (limits.daily_scans, limits.destroy_launch_pause_seconds),
        (0, 3_600)
    );
}

/// MKT-005: a scan shows that a trade flies, and never what it carries. A
/// treasury fleet flies to no planet and is not seen at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phalanx_sees_trade_fleets_without_their_cargo() {
    let mut world = World::create().await;
    world.move_next_to_attacker(2).await;
    let (galaxy, system, _) = world.attacker.coordinates;
    world
        .client
        .batch_execute(&format!(
            "UPDATE planets SET large_cargo = 100;
             UPDATE planets SET galaxy = {galaxy}, system = {system}, position = 11
             WHERE id = {};",
            world.outsider.planet_id
        ))
        .await
        .unwrap();
    let watcher = world.moon_for(&world.outsider, 5_000).await;
    set_moon(
        &world,
        watcher,
        "lunar_base = 1, sensor_phalanx = 3, deuterium = 1000000",
    )
    .await;
    let ships = CargoShips {
        small_cargo: 0,
        large_cargo: 7,
    };
    let listing = world
        .database
        .create_market_listing(
            world.attacker.user_id,
            &MarketListingInput {
                command_id: "sell".to_string(),
                planet_id: world.attacker.planet_id,
                offered_resource: "metal".to_string(),
                offered_amount: 34_567,
                wanted_resource: "crystal".to_string(),
                wanted_amount: 23_045,
                ships,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        missions(&scan(&world, watcher, world.attacker.coordinates).await),
        []
    );
    world
        .database
        .accept_market_listing(
            world.defender.user_id,
            &MarketAcceptInput {
                command_id: "buy".to_string(),
                listing_id: listing.id,
                planet_id: world.defender.planet_id,
                ships,
            },
        )
        .await
        .unwrap();
    world
        .database
        .found_alliance(
            world.attacker.user_id,
            &AllianceFoundInput {
                name: "Traders".to_string(),
                tag: "TRD".to_string(),
                description: String::new(),
                planet_id: world.attacker.planet_id,
            },
        )
        .await
        .unwrap();
    world
        .database
        .move_alliance_treasury(
            world.attacker.user_id,
            TreasuryMove::Deposit,
            &TreasuryMoveInput {
                command_id: "deposit".to_string(),
                planet_id: world.attacker.planet_id,
                metal: 45_678,
                crystal: 0,
                deuterium: 0,
                ships,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM fleets WHERE cargo_metal + cargo_crystal > 0")
            .await,
        3
    );
    for returning in [false, true] {
        for place in [world.attacker.coordinates, world.defender.coordinates] {
            let seen = scan(&world, watcher, place).await;
            assert_eq!(missions(&seen), [("trade", returning); 2]);
            let shown = format!("{seen:?}");
            for secret in ["34567", "23045", "45678", "cargo", "metal", "treasury"] {
                assert!(!shown.contains(secret), "{secret}: {shown}");
            }
        }
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
    }
}
