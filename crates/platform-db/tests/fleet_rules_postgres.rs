//! The fleet rules on PostgreSQL: flight times, battles, colonies, harvests,
//! expeditions, espionage limits, and what happens when things meet.

mod fleet_support;

use std::collections::BTreeSet;

use fleet_support::{Player, World};
use game_combat::{resolve_battle, Battle, CombatRules};
use platform_db::{FleetLaunchInput, FleetWriteError};
use serde_json::{json, Value};

fn towards(mut input: FleetLaunchInput, target: (i32, i32, i32)) -> FleetLaunchInput {
    (
        input.target_galaxy,
        input.target_system,
        input.target_position,
    ) = target;
    input
}

/// The same order from another player's planet.
fn from(mut input: FleetLaunchInput, player: &Player) -> FleetLaunchInput {
    input.user_id = player.id.clone();
    input.origin_planet_id = player.planet_id.to_string();
    input
}

async fn events(world: &World, player: &Player) -> Vec<String> {
    world
        .notices(player)
        .await
        .iter()
        .map(|(_, metadata)| metadata["event"].as_str().unwrap_or_default().to_string())
        .collect()
}

async fn combat_report(world: &World) -> tokio_postgres::Row {
    world
        .client
        .query_one("SELECT * FROM combat_reports", &[])
        .await
        .unwrap()
}

async fn military_score(world: &World, player: &Player, points: i64) {
    world
        .client
        .execute(
            "INSERT INTO player_scores (user_id, total_score, military_score) VALUES ($1, $2, $2)
             ON CONFLICT (user_id) DO UPDATE SET total_score = $2, military_score = $2,
                                                 military_remainder = 0",
            &[&player.user_id, &points],
        )
        .await
        .unwrap();
}

async fn score(world: &World, player: &Player) -> i64 {
    world
        .number(&format!(
            "SELECT military_score::BIGINT FROM player_scores WHERE user_id = {}",
            player.user_id
        ))
        .await
}

/// FLT-006 to FLT-008 and FLT-026.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn flights_take_the_documented_time() {
    let mut world = World::create().await;
    world.move_next_to_attacker(1).await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 10")
        .await;
    let order =
        |command: &str| world.mission(command, "transport", "planet", &[("small_cargo", 1)]);

    let first = world.launch(order("no-drives")).await.unwrap();
    assert_eq!(first.duration_seconds, 4_972);
    assert_eq!(first.arrives_at_unix - first.departed_at_unix, 4_972);
    assert_eq!(first.returns_at_unix - first.arrives_at_unix, 4_972);
    world
        .research(&world.attacker, "combustion_drive = 6")
        .await;
    let combustion = world.launch(order("combustion")).await.unwrap();
    assert_eq!(combustion.duration_seconds, 3_933);
    world.research(&world.attacker, "impulse_drive = 5").await;
    let impulse = world.launch(order("impulse")).await.unwrap();
    assert_eq!(impulse.duration_seconds, 2_491);

    // Speed changes apply to the next flight only.
    world
        .client
        .batch_execute("UPDATE universes SET speed = 2")
        .await
        .unwrap();
    let faster = world.launch(order("faster")).await.unwrap();
    assert!((faster.duration_seconds * 2 - 2_491).abs() <= 1);
    world.setting("fleet.speed_multiplier", "2").await;
    let fastest = world.launch(order("fastest")).await.unwrap();
    assert!((fastest.duration_seconds * 4 - 2_491).abs() <= 2);
    assert_eq!(world.fleet(&first.id).await, first);

    // A fleet launched under the old rules keeps its times through arrival.
    assert_eq!(world.tick().await.arrivals, 0);
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    let returning = world.fleet(&first.id).await;
    assert_eq!(returning.returns_at_unix, first.returns_at_unix);
    assert_eq!(returning.duration_seconds, first.duration_seconds);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn play_hours_move_both_legs_without_changing_travel_time_or_fuel() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 5")
        .await;
    let input = world.mission("clock", "transport", "planet", &[("small_cargo", 5)]);
    let fleet = world.launch(input).await.unwrap();
    world.client.execute(
        "UPDATE universes SET play_hours=jsonb_build_object('timeZone','UTC','pauseGameplay',true,
           'windows',jsonb_build_array(jsonb_build_object('days',jsonb_build_array(
                 extract(isodow FROM (now() AT TIME ZONE 'UTC')::date + 3)::integer),
                 'start','00:00','end','24:00'))) WHERE id=$1", &[&world.universe_id]
    ).await.unwrap();
    let later = world.fleet(&fleet.id).await;
    assert!(later.arrives_at_unix >= fleet.arrives_at_unix + 86_400);
    assert_eq!(later.phase_due_at_unix, later.arrives_at_unix);
    assert!(later.returns_at_unix >= fleet.returns_at_unix + 86_400);
    assert_eq!(later.duration_seconds, fleet.duration_seconds);
    assert_eq!(later.fuel_consumed, fleet.fuel_consumed);
    world
        .client
        .execute(
            "UPDATE universes SET play_hours=NULL WHERE id=$1",
            &[&world.universe_id],
        )
        .await
        .unwrap();
    let restored = world.fleet(&fleet.id).await;
    assert_eq!(restored.phase_due_at_unix, restored.arrives_at_unix);
    assert!(restored.arrives_at_unix >= fleet.arrives_at_unix);
    assert!(restored.arrives_at_unix < later.arrives_at_unix);
    assert_eq!(
        restored.returns_at_unix - restored.arrives_at_unix,
        fleet.duration_seconds
    );
}

/// FLT-024: the preview is the launch, without the launch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_preview_matches_the_launch_and_changes_nothing() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 5")
        .await;
    let before = world.holdings(&world.attacker).await;
    let mut input = world.mission("order", "transport", "planet", &[("small_cargo", 5)]);
    input.cargo_metal = 1_000;
    input.speed_percent = 55;
    assert!(matches!(
        world.database.preview_fleet(input.clone()).await,
        Err(FleetWriteError::Invalid(_))
    ));
    input.speed_percent = 50;
    let preview = world.database.preview_fleet(input.clone()).await.unwrap();
    assert_eq!(world.holdings(&world.attacker).await, before);
    assert_eq!(world.number("SELECT count(*) FROM fleets").await, 0);
    let fleet = world.launch(input.clone()).await.unwrap();
    assert_eq!(preview.duration_seconds, fleet.duration_seconds);
    assert_eq!(preview.fuel_required, fleet.fuel_consumed);
    assert_eq!(
        preview.arrives_at_unix - preview.now_unix,
        fleet.arrives_at_unix - fleet.departed_at_unix
    );
    assert_eq!(
        preview.returns_at_unix.unwrap() - preview.now_unix,
        fleet.returns_at_unix - fleet.departed_at_unix
    );
    assert_eq!(preview.free_cargo, 25_000 - fleet.fuel_consumed - 1_000);
    assert_eq!(
        world.database.preview_fleet(input.clone()).await,
        Err(FleetWriteError::InsufficientShips)
    );
}

/// CMB-009 to CMB-013, CMB-016, DEB-001, RNK-002, SET-007.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_battle_uses_both_sides_and_the_saved_settings_and_can_be_replayed() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "cruiser = 100, small_cargo = 2, large_cargo = 1",
        )
        .await;
    world
        .stock(
            world.defender.planet_id,
            "light_fighter = 60, solar_satellite = 40, rocket_launcher = 50",
        )
        .await;
    world
        .research(
            &world.attacker,
            "weapons_technology = 3, armor_technology = 2",
        )
        .await;
    world
        .research(&world.defender, "shielding_technology = 4")
        .await;
    for (key, value) in [
        ("combat.damage_multiplier", "1.5"),
        ("combat.loot_percentage", "0.75"),
        ("combat.debris_field_percentage", "0.4"),
        ("moon.chance_cap_percent", "0"),
    ] {
        world.setting(key, value).await;
    }
    military_score(&world, &world.attacker, 100_000).await;
    military_score(&world, &world.defender, 100_000).await;
    let raider_before = world.holdings(&world.attacker).await;
    let settler_before = world.holdings(&world.defender).await;

    let mut input = world.mission(
        "raid",
        "attack",
        "planet",
        &[("cruiser", 100), ("small_cargo", 2)],
    );
    input.cargo_metal = 700;
    let fleet = world.launch(input).await.unwrap();
    world.make_due().await;
    let tick = world.tick().await;
    assert_eq!((tick.arrivals, tick.failed), (1, 0), "{tick:?}");

    let row = combat_report(&world).await;
    let stored = row.get::<_, Value>("battle_input");
    let battle = serde_json::from_value::<Battle>(stored["battle"].clone()).unwrap();
    let rules = serde_json::from_value::<CombatRules>(stored["rules"].clone()).unwrap();
    assert_eq!(rules.weapon_multiplier_milli, 1_500);
    assert_eq!(rules.loot_share, 7_500);
    assert_eq!(rules.debris_metal_share, 4_000);
    assert_eq!(battle.attackers[0].technology.weapons, 3);
    assert_eq!(battle.attackers[0].technology.armour, 2);
    assert_eq!(battle.defenders[0].technology.shielding, 4);
    let seed: [u8; 32] = row.get::<_, Vec<u8>>("battle_seed").try_into().unwrap();

    // The settings change; the stored battle still gives the same report.
    world.setting("combat.damage_multiplier", "1").await;
    let again = resolve_battle(&battle, &rules, &seed).unwrap();
    assert_eq!(
        row.get::<_, Value>("rounds"),
        serde_json::to_value(&again.rounds).unwrap()
    );
    assert_eq!(row.get::<_, String>("winner"), "attacker");
    let forces = row.get::<_, Value>("defender_forces");
    assert_eq!(forces["solar_satellite"], 40, "satellites fight");
    assert_eq!(
        row.get::<_, Value>("defender_losses")["solar_satellite"],
        40
    );

    // Loot fits beside the cargo in the ships that survived.
    let returning = world.fleet(&fleet.id).await;
    let hold = returning.ships["cruiser"] * 800 + returning.ships["small_cargo"] * 5_000;
    let aboard = returning.cargo_metal + returning.cargo_crystal + returning.cargo_deuterium;
    assert!(aboard > 700 && aboard <= hold, "{aboard} of {hold}");

    // Ships and satellites leave debris, defences none.
    let lost_cruisers = 100 - returning.ships["cruiser"];
    let lost_cargos = 2 - returning.ships["small_cargo"];
    let cost = |unit: &str| game_economy::unit_spec(unit).unwrap().cost;
    let wreck = |part: fn(game_economy::Cost) -> i64| {
        (lost_cruisers * part(cost("cruiser"))
            + lost_cargos * part(cost("small_cargo"))
            + 60 * part(cost("light_fighter"))
            + 40 * part(cost("solar_satellite")))
            * 4
            / 10
    };
    assert_eq!(row.get::<_, i64>("debris_metal"), wreck(|cost| cost.metal));
    assert_eq!(
        row.get::<_, i64>("debris_crystal"),
        wreck(|cost| cost.crystal)
    );

    // Nothing appears or vanishes, and both scores fall.
    let raider = world.holdings(&world.attacker).await;
    let settler = world.holdings(&world.defender).await;
    assert_eq!(
        raider.metal + settler.metal,
        raider_before.metal + settler_before.metal
    );
    assert_eq!(
        raider.crystal + settler.crystal,
        raider_before.crystal + settler_before.crystal
    );
    let launchers = world
        .number(&format!(
            "SELECT rocket_launcher::BIGINT FROM planets WHERE id = {}",
            world.defender.planet_id
        ))
        .await;
    let total = |unit: &str| cost(unit).metal + cost(unit).crystal + cost(unit).deuterium;
    let settler_lost = 60 * total("light_fighter")
        + 40 * total("solar_satellite")
        + (50 - launchers) * total("rocket_launcher");
    let raider_lost = lost_cruisers * total("cruiser") + lost_cargos * total("small_cargo");
    let after = |lost: i64| (100_000_000 - lost) / 1_000;
    assert_eq!(score(&world, &world.defender).await, after(settler_lost));
    assert_eq!(score(&world, &world.attacker).await, after(raider_lost));
}

/// BLD-011: the dock keeps part of the lost ships. They leave no debris, count
/// as lost in the report and the score, and come back when they are claimed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_space_dock_keeps_ships_out_of_the_debris() {
    let world = World::create().await;
    world.stock(world.attacker.planet_id, "deathstar = 5").await;
    world
        .stock(
            world.defender.planet_id,
            "light_fighter = 100, solar_satellite = 10, rocket_launcher = 10, space_dock = 2",
        )
        .await;
    military_score(&world, &world.defender, 100_000).await;
    let score_before = score(&world, &world.defender).await;
    world
        .launch(world.mission("raid", "attack", "planet", &[("deathstar", 5)]))
        .await
        .unwrap();
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);

    let row = combat_report(&world).await;
    assert_eq!(row.get::<_, Value>("defender_losses")["light_fighter"], 100);
    let input = row.get::<_, Value>("battle_input");
    assert_eq!(input["savedInDock"], json!({ "light_fighter": 30 }));
    let cost = |unit: &str| game_economy::unit_spec(unit).unwrap().cost;
    let wreck = |part: fn(game_economy::Cost) -> i64| {
        (70 * part(cost("light_fighter")) + 10 * part(cost("solar_satellite"))) * 3 / 10
    };
    for (column, expected) in [
        ("metal", wreck(|cost| cost.metal)),
        ("crystal", wreck(|cost| cost.crystal)),
    ] {
        assert_eq!(
            row.get::<_, i64>(format!("debris_{column}").as_str()),
            expected
        );
        let field = format!("SELECT {column}::BIGINT FROM debris_fields");
        assert_eq!(world.number(&field).await, expected, "{column}");
    }
    let lost = 100 * 4_000 / 1_000;
    let after = score(&world, &world.defender).await;
    assert!(score_before - after >= lost, "{score_before} to {after}");

    let planet = world.defender.planet_id.to_string();
    let claimed = world
        .database
        .gameplay_claim_dock_ships(&world.defender.id, &planet)
        .await
        .unwrap();
    assert_eq!(claimed["light_fighter"], 30);
    let fighters = format!("SELECT light_fighter::BIGINT FROM planets WHERE id = {planet}");
    assert_eq!(world.number(&fighters).await, 30);
    assert_eq!(score(&world, &world.defender).await, after + 30 * 4);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mutual_destruction_is_a_draw_without_loot() {
    let world = World::create().await;
    world.setting("combat.damage_multiplier", "10").await;
    world
        .stock(world.attacker.planet_id, "light_fighter = 1")
        .await;
    world
        .stock(world.defender.planet_id, "light_fighter = 1")
        .await;
    let settler_before = world.holdings(&world.defender).await;
    let mut input = world.mission("duel", "attack", "planet", &[("light_fighter", 1)]);
    input.cargo_metal = 20;
    let fleet = world.launch(input).await.unwrap();
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    let row = combat_report(&world).await;
    assert_eq!(row.get::<_, String>("winner"), "draw");
    assert_eq!(row.get::<_, i64>("loot_metal"), 0);
    assert_eq!(row.get::<_, i64>("debris_metal"), 2 * 3_000 * 3 / 10);
    let lost = world.fleet(&fleet.id).await;
    assert_eq!((lost.status.as_str(), lost.cargo_metal), ("destroyed", 0));
    let settler = world.holdings(&world.defender).await;
    assert_eq!(settler.metal, settler_before.metal);
    assert_eq!(settler.ships, settler_before.ships - 1);
}

/// Cargo aboard ships that are shot down is lost with them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_beaten_fleet_brings_home_only_what_its_survivors_hold() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "large_cargo = 10, deathstar = 1")
        .await;
    world
        .stock(world.attacker.planet_id, "metal = 5000000")
        .await;
    // Enough launchers to outlast the battle, whatever the deathstar does.
    world
        .stock(world.defender.planet_id, "rocket_launcher = 20000")
        .await;
    let mut input = world.mission(
        "escort",
        "attack",
        "planet",
        &[("large_cargo", 10), ("deathstar", 1)],
    );
    input.cargo_metal = 1_100_000;
    let fleet = world.launch(input).await.unwrap();
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    assert_eq!(
        combat_report(&world).await.get::<_, String>("winner"),
        "draw"
    );
    let left = world.fleet(&fleet.id).await;
    assert_eq!((left.ships["large_cargo"], left.ships["deathstar"]), (0, 1));
    assert_eq!(left.cargo_metal, 1_000_000);
}

/// MOO-001 to MOO-005 and MOO-008.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn debris_makes_a_moon_once() {
    let world = World::create().await;
    world.setting("moon.chance_unit", "1000").await;
    world.setting("moon.chance_cap_percent", "100").await;
    world.stock(world.attacker.planet_id, "cruiser = 400").await;
    for round in 0..2 {
        world
            .stock(world.defender.planet_id, "light_fighter = 200")
            .await;
        world
            .launch(world.mission(
                &format!("battle-{round}"),
                "attack",
                "planet",
                &[("cruiser", 200)],
            ))
            .await
            .unwrap();
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
    }
    let rolls = world
        .client
        .query("SELECT moon_creation FROM combat_reports ORDER BY id", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<_, Option<Value>>("moon_creation"))
        .collect::<Vec<_>>();
    let first = rolls[0].as_ref().unwrap();
    assert_eq!(
        (&first["created"], &first["chancePercent"]),
        (&json!(true), &json!(100))
    );
    assert_eq!(rolls[1], None, "a planet with a moon makes no roll");
    assert_eq!(
        world
            .number(&format!(
                "SELECT count(*) FROM moons
                 WHERE planet_id = {} AND user_id = {} AND destroyed_at IS NULL
                   AND diameter = {}",
                world.defender.planet_id, world.defender.user_id, first["diameter"]
            ))
            .await,
        1
    );
    for player in [&world.attacker, &world.defender] {
        let told = world.notices(player).await;
        assert!(told
            .iter()
            .any(|(_, metadata)| metadata["moonCreation"]["created"] == true));
    }
}

/// MOO-039 to MOO-043 and MOO-048.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_moon_attack_costs_single_deathstars_and_needs_a_victory() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "deathstar = 201")
        .await;
    // A moon of 10,000 km cannot be destroyed; each deathstar has a risk of 50%.
    let moon_id = world.moon_for(&world.defender, 10_000).await;
    military_score(&world, &world.attacker, 10_000_000).await;
    let fleet = world
        .launch(world.mission("destroy", "destroy", "moon", &[("deathstar", 200)]))
        .await
        .unwrap();
    assert!(fleet.duration_seconds >= 1_800);
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    let left = world.fleet(&fleet.id).await;
    let survivors = left.ships["deathstar"];
    assert_eq!(left.status, "returning");
    assert!((40..160).contains(&survivors), "{survivors}");
    let attempt = &left.result["moonDestruction"];
    assert_eq!(attempt["moonDestroyed"], false);
    assert_eq!(attempt["deathstarsLost"], 200 - survivors);
    assert_eq!(
        score(&world, &world.attacker).await,
        10_000_000 - (200 - survivors) * 10_000
    );

    // Without a victory there is no attempt.
    world
        .client
        .batch_execute(&format!(
            "UPDATE moons SET rocket_launcher = 20000 WHERE id = {moon_id}"
        ))
        .await
        .unwrap();
    // This test is about losses, not the limit on launches at one moon.
    world
        .setting("moon.destroy_launch_pause_seconds", "0")
        .await;
    let draw = world
        .launch(world.mission("draw", "destroy", "moon", &[("deathstar", 1)]))
        .await
        .unwrap();
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    let draw = world.fleet(&draw.id).await;
    assert_eq!(draw.result["winner"], "draw");
    assert_eq!(draw.result["moonDestruction"], Value::Null);
}

/// FLT-020: six colony ships with room for one give one colony.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn six_colony_ships_with_room_for_one_give_one_colony() {
    let mut world = World::create().await;
    world.move_next_to_attacker(1).await;
    world
        .stock(
            world.attacker.planet_id,
            "colony_ship = 7, small_cargo = 10",
        )
        .await;
    world.research(&world.attacker, "astrophysics = 1").await;
    let before = world.holdings(&world.attacker).await;
    let (galaxy, system, _) = world.attacker.coordinates;
    let mut fuel = 0;
    let mut fleets = Vec::new();
    for position in 7..13 {
        let mut input = towards(
            world.mission(
                &format!("settle-{position}"),
                "colonize",
                "empty_coordinate",
                &[("colony_ship", 1), ("small_cargo", 1)],
            ),
            (galaxy, system, position),
        );
        input.cargo_metal = 500;
        let fleet = world.launch(input).await.unwrap();
        fuel += fleet.fuel_consumed;
        fleets.push(fleet.id);
    }
    world.make_due().await;
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!((one.failed, two.failed), (0, 0), "{one:?} {two:?}");
    assert_eq!(one.arrivals + two.arrivals, 6);
    let colonies = format!(
        "SELECT count(*) FROM planets WHERE user_id = {}",
        world.attacker.user_id
    );
    assert_eq!(world.number(&colonies).await, 2);
    let distinct = format!(
        "SELECT count(DISTINCT lower(name)) FROM planets WHERE user_id = {} AND name NOT LIKE 'Colony %:%'",
        world.attacker.user_id
    );
    assert_eq!(world.number(&distinct).await, 2);
    let mut colony_ships = 0;
    for id in &fleets {
        let fleet = world.fleet(id).await;
        assert_eq!(fleet.status, "returning");
        if fleet.result["colonized"] == true {
            assert_eq!(fleet.cargo_metal, 0);
        } else {
            assert_eq!(fleet.result["reason"], "planet_limit");
            assert_eq!(fleet.cargo_metal, 500);
        }
        colony_ships += fleet.ships["colony_ship"];
    }
    assert_eq!(colony_ships, 5);
    let told = events(&world, &world.attacker).await;
    assert_eq!(told.iter().filter(|it| *it == "colony_founded").count(), 1);
    assert_eq!(told.iter().filter(|it| *it == "colony_refused").count(), 5);
    world.make_due().await;
    assert_eq!(world.tick().await.returns, 6);
    let after = world.holdings(&world.attacker).await;
    assert_eq!(after.ships, before.ships - 1);
    assert_eq!(after.metal, before.metal);
    // The colony may have produced a little deuterium by now, never less.
    assert!(after.deuterium >= before.deuterium - fuel);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_players_cannot_settle_the_same_position() {
    let mut world = World::create().await;
    world.move_next_to_attacker(1).await;
    let (galaxy, system, _) = world.attacker.coordinates;
    for player in [&world.attacker, &world.defender] {
        world.stock(player.planet_id, "colony_ship = 1").await;
        world.research(player, "astrophysics = 9").await;
        let input = towards(
            world.mission(
                "settle",
                "colonize",
                "empty_coordinate",
                &[("colony_ship", 1)],
            ),
            (galaxy, system, 12),
        );
        world.launch(from(input, player)).await.unwrap();
    }
    world.make_due().await;
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!((one.failed, two.failed), (0, 0), "{one:?} {two:?}");
    let outcomes = world
        .client
        .query(
            "SELECT status, result->>'reason' AS reason FROM fleets ORDER BY status",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| (row.get("status"), row.get("reason")))
        .collect::<Vec<(String, Option<String>)>>();
    assert_eq!(
        outcomes,
        [
            ("completed".to_string(), None),
            ("returning".to_string(), Some("position_taken".to_string()))
        ]
    );
}

/// DEB-003 and DEB-004.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn recyclers_collect_without_escort_holds_and_never_more_than_there_is() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "recycler = 4, large_cargo = 40")
        .await;
    let (galaxy, system, position) = world.defender.coordinates;
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES ({}, {galaxy}, {system}, {position}, 30000, 20000)",
            world.universe_id
        ))
        .await
        .unwrap();
    let initial = world.holdings(&world.attacker).await;
    let mut fleets = Vec::new();
    for number in 0..4 {
        fleets.push(
            world
                .launch(world.mission(
                    &format!("harvest-{number}"),
                    "harvest",
                    "debris",
                    &[("recycler", 1), ("large_cargo", 10)],
                ))
                .await
                .unwrap()
                .id,
        );
    }
    world.make_due().await;
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!((one.failed, two.failed), (0, 0), "{one:?} {two:?}");
    let mut loads = Vec::new();
    for id in &fleets {
        let fleet = world.fleet(id).await;
        assert_eq!(fleet.status, "returning");
        assert_eq!(fleet.result["collected"]["metal"], fleet.cargo_metal);
        assert_eq!(fleet.result["collected"]["crystal"], fleet.cargo_crystal);
        loads.push(fleet.cargo_metal + fleet.cargo_crystal);
    }
    loads.sort_unstable();
    assert_eq!(loads, [0, 10_000, 20_000, 20_000]);
    assert_eq!(
        world
            .number("SELECT (metal + crystal)::BIGINT FROM debris_fields")
            .await,
        0
    );
    let told = events(&world, &world.attacker).await;
    assert_eq!(told.iter().filter(|it| *it == "harvest_empty").count(), 1);

    world.make_due().await;
    assert_eq!(world.tick().await.returns, 4);
    assert_eq!(world.tick().await.returns, 0);
    for id in &fleets {
        let fleet = world.fleet(id).await;
        assert_eq!(fleet.status, "completed");
        assert_eq!(fleet.result["returned"], true);
        assert!(fleet.result["collected"].is_object());
        assert_eq!((fleet.cargo_metal, fleet.cargo_crystal), (0, 0));
    }
    let home = world.holdings(&world.attacker).await;
    assert_eq!(home.metal, initial.metal + 30_000);
    assert_eq!(home.crystal, initial.crystal + 20_000);
    assert_eq!(home.ships, initial.ships);
}

const ALL_ONE: [(&str, &str); 4] = [
    (
        "empty",
        r#"{"nothing": 100, "metal": 0, "darkMatter": 0, "shipLoss": 0}"#,
    ),
    (
        "resources",
        r#"{"nothing": 0, "metal": 100, "darkMatter": 0, "shipLoss": 0}"#,
    ),
    (
        "dark_matter",
        r#"{"nothing": 0, "metal": 0, "darkMatter": 100, "shipLoss": 0}"#,
    ),
    (
        "damage",
        r#"{"nothing": 0, "metal": 0, "darkMatter": 0, "shipLoss": 100}"#,
    ),
];

/// EXP-001 to EXP-005.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expeditions_wait_and_bring_what_the_table_says() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 100")
        .await;
    let (galaxy, system, _) = world.attacker.coordinates;
    let order = |command: &str, ships: i64| {
        let mut input = towards(
            world.mission(
                command,
                "expedition",
                "expedition_slot",
                &[("small_cargo", ships)],
            ),
            (galaxy, system, 16),
        );
        input.hold_seconds = 7_200;
        input
    };
    assert!(world
        .launch(order("untrained", 8))
        .await
        .unwrap_err()
        .contains("astrophysics level 1"));
    world.research(&world.attacker, "astrophysics = 3").await;
    let dark_matter = format!(
        "SELECT dark_matter::BIGINT FROM users WHERE id = {}",
        world.attacker.user_id
    );
    for (outcome, table) in ALL_ONE {
        world.setting("fleet.expedition_outcomes", table).await;
        let dark_matter_before = world.number(&dark_matter).await;
        let fleet = world.launch(order(outcome, 8)).await.unwrap();
        assert_eq!(
            fleet.returns_at_unix - fleet.arrives_at_unix,
            7_200 + fleet.duration_seconds
        );
        assert!(world
            .launch(order(&format!("{outcome}-second"), 1))
            .await
            .unwrap_err()
            .contains("1 expeditions at once"));
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
        let holding = world.fleet(&fleet.id).await;
        assert_eq!(holding.status, "holding");
        assert_eq!(
            holding.phase_due_at_unix,
            fleet.arrives_at_unix + 7_200,
            "it stays for the hold time"
        );
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
        let done = world.fleet(&fleet.id).await;
        assert_eq!(done.status, "returning");
        assert_eq!(done.returns_at_unix, fleet.returns_at_unix);
        assert_eq!(done.result["outcome"], outcome);
        let found = world.number(&dark_matter).await - dark_matter_before;
        match outcome {
            "resources" => {
                assert!((1..=40_000).contains(&done.cargo_metal));
                assert_eq!(done.result["metal"], done.cargo_metal);
            }
            "dark_matter" => {
                assert!((1..=255).contains(&found));
                assert_eq!(done.result["amount"], found);
            }
            "damage" => assert_eq!(done.ships["small_cargo"], 6),
            _ => assert_eq!((done.cargo_metal, found), (0, 0)),
        }
        let (_, told) = world.notices(&world.attacker).await.pop().unwrap();
        assert_eq!(told["event"], "expedition_result");
        assert_eq!(told["outcome"], outcome);
        world.make_due().await;
        assert_eq!(world.tick().await.returns, 1);
    }

    // The last ship can be lost as well; then nothing returns.
    let mut last = order("last", 1);
    last.hold_seconds = 0;
    let last = world.launch(last).await.unwrap();
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    assert_eq!(world.fleet(&last.id).await.status, "destroyed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_expedition_result_does_not_change_when_it_is_retried() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "large_cargo = 100")
        .await;
    world.research(&world.attacker, "astrophysics = 1").await;
    world
        .setting("fleet.expedition_outcomes", ALL_ONE[1].1)
        .await;
    let (galaxy, system, _) = world.attacker.coordinates;
    let input = towards(
        world.mission(
            "retry",
            "expedition",
            "expedition_slot",
            &[("large_cargo", 100)],
        ),
        (galaxy, system, 16),
    );
    let fleet = world.launch(input).await.unwrap();
    world.make_due().await;
    // The first attempt fails after the roll and says what it was.
    world
        .client
        .batch_execute(
            "CREATE FUNCTION test_refuse() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN RAISE EXCEPTION 'metal %', NEW.cargo_metal; END $$;
             CREATE TRIGGER test_refuse BEFORE UPDATE OF cargo_metal ON fleets
             FOR EACH ROW WHEN (NEW.cargo_metal > OLD.cargo_metal)
             EXECUTE FUNCTION test_refuse();",
        )
        .await
        .unwrap();
    let failed = world.tick().await;
    assert_eq!(failed.failed, 1);
    world
        .client
        .batch_execute(
            "DROP TRIGGER test_refuse ON fleets;
             UPDATE fleets SET retry_at = clock_timestamp() - INTERVAL '1 second'",
        )
        .await
        .unwrap();
    assert_eq!(world.tick().await.arrivals, 1);
    let found = world.fleet(&fleet.id).await.cargo_metal;
    assert!(found > 0);
    assert!(
        failed.errors[0].ends_with(&format!("metal {found}")),
        "{:?} and {found}",
        failed.errors
    );
}

async fn spy_all_at_once(world: &World, inputs: Vec<FleetLaunchInput>) -> (usize, Vec<i64>) {
    let launches = inputs.into_iter().map(|input| {
        let database = world.database.clone();
        tokio::spawn(async move { database.launch_fleet(input).await })
    });
    let mut accepted = 0;
    let mut waits = Vec::new();
    for launch in launches.collect::<Vec<_>>() {
        match launch.await.unwrap() {
            Ok(_) => accepted += 1,
            Err(FleetWriteError::RateLimited {
                retry_after_seconds,
            }) => waits.push(retry_after_seconds),
            Err(other) => panic!("{other:?}"),
        }
    }
    (accepted, waits)
}

/// SEC-009 and ESP-007.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn espionage_launches_are_limited_per_minute_and_per_target() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "espionage_probe = 1000")
        .await;
    let spy = |command: String, target: &Player| {
        towards(
            world.mission(&command, "espionage", "planet", &[("espionage_probe", 3)]),
            target.coordinates,
        )
    };
    // Eight at once, at two players: five get through.
    let burst = (0..8)
        .map(|number| {
            let target = if number % 2 == 0 {
                &world.defender
            } else {
                &world.outsider
            };
            spy(format!("burst-{number}"), target)
        })
        .collect::<Vec<_>>();
    let (accepted, waits) = spy_all_at_once(&world, burst.clone()).await;
    assert_eq!((accepted, waits.len()), (5, 3));
    assert!(
        waits.iter().all(|wait| (1..=61).contains(wait)),
        "{waits:?}"
    );
    // Repeating an accepted order is not a new launch, and a transport is no spy.
    let repeated = spy_all_at_once(&world, burst).await;
    assert_eq!(repeated.0, 5);
    world
        .stock(world.attacker.planet_id, "small_cargo = 1")
        .await;
    world
        .launch(world.mission("peaceful", "transport", "planet", &[("small_cargo", 1)]))
        .await
        .unwrap();

    // Ten a day at one player, on all of that player's planets together.
    world
        .setting("fleet.espionage_launches_per_minute", "1000")
        .await;
    let (galaxy, system, _) = world.defender.coordinates;
    let colony = Player {
        id: world.defender.id.clone(),
        user_id: world.defender.user_id,
        planet_id: 0,
        coordinates: (galaxy, system % 499 + 1, 15),
    };
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO planets (user_id, name, galaxy, system, position, universe_id)
             VALUES ({}, 'Second', {}, {}, 15, {})",
            colony.user_id, colony.coordinates.0, colony.coordinates.1, world.universe_id
        ))
        .await
        .unwrap();
    let at_defender = format!(
        "SELECT count(*) FROM fleets WHERE mission_type = 'espionage' AND target_owner_id = {}",
        world.defender.user_id
    );
    let already = world.number(&at_defender).await;
    let daily = (0..14)
        .map(|number| {
            let target = if number % 2 == 0 {
                &world.defender
            } else {
                &colony
            };
            spy(format!("daily-{number}"), target)
        })
        .collect();
    let (accepted, waits) = spy_all_at_once(&world, daily).await;
    assert_eq!(accepted as i64 + already, 10);
    assert!(
        waits.iter().all(|wait| (86_000..=86_401).contains(wait)),
        "{waits:?}"
    );
    assert_eq!(world.number(&at_defender).await, 10);
    // Another player can still be spied on, and 0 switches the limit off.
    world
        .launch(spy("other".to_string(), &world.outsider))
        .await
        .unwrap();
    world
        .setting("fleet.espionage_launches_per_target", "0")
        .await;
    world
        .launch(spy("unlimited".to_string(), &world.defender))
        .await
        .unwrap();
}

/// FLT-016: the scheduler is late, and the fleet is still marked as outbound.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fleet_that_is_overdue_cannot_be_recalled() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 1")
        .await;
    let order = world.mission("late", "transport", "planet", &[("small_cargo", 1)]);
    let fleet = world.launch(order).await.unwrap();
    world
        .client
        .batch_execute(
            "SET session_replication_role = 'replica';
             UPDATE fleets SET departed_at = departed_at - INTERVAL '1 day',
                 arrives_at = departed_at, unadjusted_arrives_at = departed_at,
                 phase_due_at = departed_at;
             SET session_replication_role = 'origin'",
        )
        .await
        .unwrap();
    let refused = world
        .database
        .recall_fleet(&world.attacker.id, world.universe_id, &fleet.id)
        .await;
    match refused {
        Err(FleetWriteError::Invalid(message)) => {
            assert_eq!(message, "the fleet has already arrived");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(world.tick().await.arrivals, 1);
}

/// FLT-016 and FLT-017: a recall and the arrival at the same moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recall_and_an_arrival_never_both_happen() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 40")
        .await;
    let raider_before = world.holdings(&world.attacker).await;
    let settler_before = world.holdings(&world.defender).await;
    let mut fuel = 0;
    let mut fleets = Vec::new();
    for number in 0..40 {
        let mut input = world.mission(
            &format!("race-{number}"),
            "transport",
            "planet",
            &[("small_cargo", 1)],
        );
        input.cargo_metal = 100;
        let fleet = world.launch(input).await.unwrap();
        fuel += fleet.fuel_consumed;
        fleets.push(fleet.id);
    }
    // Due for the scheduler, while by the clock the owner may still recall.
    world.make_due().await;
    let recalls = fleets
        .iter()
        .rev()
        .map(|id| {
            let database = world.database.clone();
            let (user, universe, id) = (world.attacker.id.clone(), world.universe_id, id.clone());
            tokio::spawn(async move { database.recall_fleet(&user, universe, &id).await.is_ok() })
        })
        .collect::<Vec<_>>();
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!((one.failed, two.failed), (0, 0), "{one:?} {two:?}");
    let mut recalled = 0;
    for recall in recalls {
        recalled += usize::from(recall.await.unwrap());
    }
    assert_eq!(one.arrivals + two.arrivals + recalled, 40);
    let settler = world.holdings(&world.defender).await;
    assert_eq!(
        settler.metal - settler_before.metal,
        100 * (one.arrivals + two.arrivals) as i64
    );
    // A fleet recalled a second after its launch may be home already.
    let home = one.returns + two.returns;
    assert!(home <= recalled);
    world.make_due().await;
    let (one, two) = tokio::join!(world.tick(), world.tick());
    assert_eq!((one.failed, two.failed), (0, 0), "{one:?} {two:?}");
    assert_eq!(
        home + one.returns + two.returns,
        40,
        "{home} {one:?} {two:?}"
    );
    let raider = world.holdings(&world.attacker).await;
    assert_eq!(raider.ships, raider_before.ships);
    assert_eq!(raider.deuterium, raider_before.deuterium - fuel);
    assert_eq!(
        raider.metal + settler.metal,
        raider_before.metal + settler_before.metal
    );
}

/// Two players attack each other: orders, battles and landings meet, with
/// several workers, and each happens once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleets_that_cross_are_resolved_once_and_without_deadlock() {
    let world = World::create().await;
    // The first launches must be under way together, not one after the other.
    for player in [&world.attacker, &world.defender] {
        world.stock(player.planet_id, "large_cargo = 30").await;
    }
    let raider_before = world.holdings(&world.attacker).await;
    let settler_before = world.holdings(&world.defender).await;
    let mut launches = Vec::new();
    for number in 0..30 {
        for (player, target) in [
            (&world.attacker, &world.defender),
            (&world.defender, &world.attacker),
        ] {
            let input = world.mission(
                &format!("cross-{number}"),
                "attack",
                "planet",
                &[("large_cargo", 1)],
            );
            let input = from(towards(input, target.coordinates), player);
            let database = world.database.clone();
            launches.push(tokio::spawn(
                async move { database.launch_fleet(input).await },
            ));
        }
    }
    let mut fuel = 0;
    for launch in launches {
        fuel += launch
            .await
            .unwrap()
            .expect("no launch fails")
            .mission
            .fuel_consumed;
    }
    for _phase in 0..2 {
        world.make_due().await;
        let (one, two, three) = tokio::join!(world.tick(), world.tick(), world.tick());
        for tick in [&one, &two, &three] {
            assert_eq!(tick.failed, 0, "{:?}", tick.errors);
        }
        let ids = [&one, &two, &three]
            .iter()
            .flat_map(|tick| tick.fleet_ids.clone())
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 60);
        assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), 60);
    }
    assert_eq!(
        world
            .number("SELECT count(DISTINCT fleet_id) FROM combat_reports")
            .await,
        60
    );
    let raider = world.holdings(&world.attacker).await;
    let settler = world.holdings(&world.defender).await;
    assert_eq!(raider.ships + settler.ships, 60);
    assert_eq!(
        raider.metal + settler.metal,
        raider_before.metal + settler_before.metal
    );
    assert_eq!(
        raider.deuterium + settler.deuterium + fuel,
        raider_before.deuterium + settler_before.deuterium
    );
}

/// The target has a new owner or is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_target_sends_every_fleet_home_with_its_cargo() {
    for change in ["owner", "gone"] {
        let world = World::create().await;
        world
            .stock(
                world.attacker.planet_id,
                "cruiser = 5, small_cargo = 10, espionage_probe = 5",
            )
            .await;
        // The attacker's own second planet, for a deployment.
        let (galaxy, system, _) = world.attacker.coordinates;
        let colony = (galaxy, system % 499 + 1, 14);
        world
            .client
            .batch_execute(&format!(
                "INSERT INTO planets (user_id, name, galaxy, system, position, universe_id,
                                      metal, crystal, deuterium)
                 VALUES ({}, 'Outpost', {}, {}, {}, {}, 0, 0, 0)",
                world.attacker.user_id, colony.0, colony.1, colony.2, world.universe_id
            ))
            .await
            .unwrap();
        let before = world.holdings(&world.attacker).await;
        let mut fuel = 0;
        let mut fleets = Vec::new();
        for (mission, ship, target) in [
            ("attack", "cruiser", world.defender.coordinates),
            ("transport", "small_cargo", world.defender.coordinates),
            ("espionage", "espionage_probe", world.defender.coordinates),
            ("deploy", "small_cargo", colony),
        ] {
            let mut input = towards(
                world.mission(mission, mission, "planet", &[(ship, 5)]),
                target,
            );
            input.cargo_metal = if ship == "espionage_probe" { 0 } else { 300 };
            let fleet = world.launch(input).await.unwrap();
            fuel += fleet.fuel_consumed;
            fleets.push(fleet);
        }
        let targets = format!(
            "(id = {} OR (galaxy, system, position) = ({}, {}, {}))",
            world.defender.planet_id, colony.0, colony.1, colony.2
        );
        let sql = match change {
            "owner" => format!(
                "UPDATE planets SET user_id = {} WHERE {targets}",
                world.outsider.user_id
            ),
            // Nothing in the game deletes a planet yet, and the schema refuses
            // it while a fleet refers to it.
            _ => format!(
                "ALTER TABLE fleets DROP CONSTRAINT fleets_universe_target_planet_fkey;
                 DELETE FROM planets WHERE {targets}"
            ),
        };
        world.client.batch_execute(&sql).await.unwrap();
        world.make_due().await;
        let tick = world.tick().await;
        assert_eq!((tick.arrivals, tick.failed), (4, 0), "{change}: {tick:?}");
        let (reason, returning) = match change {
            "owner" => ("target_changed_hands", 4),
            _ => ("target_gone", 4),
        };
        for fleet in &fleets[..returning] {
            let turned = world.fleet(&fleet.id).await;
            assert_eq!(turned.status, "returning", "{change}");
            assert_eq!(turned.result["reason"], reason);
            assert_eq!(turned.ships, fleet.ships);
            assert_eq!(turned.cargo_metal, fleet.cargo_metal);
            assert!(
                turned.returns_at_unix >= fleet.arrives_at_unix.min(fleet.returns_at_unix),
                "{change}: a one-way fleet flies back as well"
            );
        }
        let deployment = world.fleet(&fleets[3].id).await;
        assert_eq!(
            deployment.returns_at_unix,
            deployment.arrival_resolved_at_unix.unwrap() + deployment.duration_seconds
        );
        let told = events(&world, &world.attacker).await;
        assert_eq!(
            told.iter()
                .filter(|it| *it == "mission_turned_back")
                .count(),
            returning
        );
        assert_eq!(
            world.number("SELECT count(*) FROM combat_reports").await
                + world.number("SELECT count(*) FROM espionage_reports").await,
            0
        );
        world.make_due().await;
        let landed = world.tick().await;
        assert_eq!(
            (landed.returns, landed.failed),
            (returning, 0),
            "{landed:?}"
        );
        let after = world.holdings(&world.attacker).await;
        assert_eq!(after.ships, before.ships, "{change}");
        assert_eq!(after.metal, before.metal, "{change}");
        assert!(after.deuterium >= before.deuterium - fuel, "{change}");
    }
}

/// VAC-004: the owner starts a vacation while fleets are on their way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vacation_turns_hostile_fleets_back_and_lets_deliveries_in() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "cruiser = 5, small_cargo = 5, espionage_probe = 5, deathstar = 5",
        )
        .await;
    world
        .stock(world.defender.planet_id, "light_fighter = 10")
        .await;
    world.moon_for(&world.defender, 5_000).await;
    let raider_before = world.holdings(&world.attacker).await;
    let settler_before = world.holdings(&world.defender).await;
    let mut hostile = Vec::new();
    for (mission, kind, ship) in [
        ("attack", "planet", "cruiser"),
        ("espionage", "planet", "espionage_probe"),
        ("destroy", "moon", "deathstar"),
    ] {
        let mut input = world.mission(mission, mission, kind, &[(ship, 5)]);
        input.cargo_metal = if mission == "espionage" { 0 } else { 300 };
        hostile.push(world.launch(input).await.unwrap());
    }
    let mut gift = world.mission("gift", "transport", "planet", &[("small_cargo", 5)]);
    gift.cargo_metal = 700;
    let gift = world.launch(gift).await.unwrap();
    world
        .client
        .execute(
            "UPDATE users SET vacation_mode = TRUE, vacation_started_at = clock_timestamp()
             WHERE id = $1",
            &[&world.defender.user_id],
        )
        .await
        .unwrap();
    world.make_due().await;
    let tick = world.tick().await;
    assert_eq!((tick.arrivals, tick.failed), (4, 0), "{tick:?}");
    for fleet in &hostile {
        let turned = world.fleet(&fleet.id).await;
        assert_eq!(turned.status, "returning");
        assert_eq!(turned.result["reason"], "target_protected");
        assert_eq!(turned.ships, fleet.ships);
        assert_eq!(turned.cargo_metal, fleet.cargo_metal);
        assert_eq!(turned.returns_at_unix, fleet.returns_at_unix);
    }
    assert_eq!(world.fleet(&gift.id).await.cargo_metal, 0);
    let settler = world.holdings(&world.defender).await;
    assert_eq!(settler.metal, settler_before.metal + 700);
    assert_eq!(settler.ships, settler_before.ships);
    assert_eq!(
        world.number("SELECT count(*) FROM combat_reports").await
            + world.number("SELECT count(*) FROM espionage_reports").await
            + world
                .number("SELECT count(*) FROM moons WHERE destroyed_at IS NOT NULL")
                .await,
        0
    );
    let told = |list: Vec<String>, event: &str| list.iter().filter(|it| *it == event).count();
    assert_eq!(
        told(events(&world, &world.attacker).await, "mission_turned_back"),
        3
    );
    // Told of the two attacks that were announced, not of the spies.
    assert_eq!(
        told(events(&world, &world.defender).await, "attack_turned_back"),
        2
    );
    world.make_due().await;
    let landed = world.tick().await;
    assert_eq!((landed.returns, landed.failed), (4, 0), "{landed:?}");
    let raider = world.holdings(&world.attacker).await;
    assert_eq!(raider.ships, raider_before.ships);
    assert_eq!(raider.metal, raider_before.metal - 700);
}

/// FLT-022: the planet a fleet came from is gone or has another owner.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fleet_without_its_origin_lands_on_the_home_planet() {
    for change in ["owner", "gone"] {
        let world = World::create().await;
        let (galaxy, system, _) = world.attacker.coordinates;
        let outpost = world
            .client
            .query_one(
                "INSERT INTO planets (user_id, name, galaxy, system, position, universe_id,
                                      deuterium, small_cargo)
                 VALUES ($1, 'Outpost', $2, $3, 14, $4, 100000, 3) RETURNING id",
                &[
                    &world.attacker.user_id,
                    &galaxy,
                    &(system % 499 + 1),
                    &world.universe_id,
                ],
            )
            .await
            .unwrap()
            .get::<_, i32>("id");
        let mut input = world.mission("lost", "transport", "planet", &[("small_cargo", 3)]);
        input.origin_planet_id = outpost.to_string();
        let fleet = world.launch(input).await.unwrap();
        world.make_due().await;
        assert_eq!(world.tick().await.arrivals, 1);
        let sql = if change == "owner" {
            format!(
                "UPDATE planets SET user_id = {} WHERE id = {outpost}",
                world.outsider.user_id
            )
        } else {
            format!("DELETE FROM planets WHERE id = {outpost}")
        };
        // As above: the schema does not allow this today.
        let constraints = world
            .client
            .query(
                "SELECT conname::TEXT AS name FROM pg_constraint
                 WHERE conrelid = 'fleets'::regclass AND contype = 'f'
                   AND confrelid = 'planets'::regclass",
                &[],
            )
            .await
            .unwrap();
        for constraint in constraints {
            world
                .client
                .batch_execute(&format!(
                    "ALTER TABLE fleets DROP CONSTRAINT {}",
                    constraint.get::<_, String>("name")
                ))
                .await
                .unwrap();
        }
        world.client.batch_execute(&sql).await.unwrap();
        world.make_due().await;
        let landed = world.tick().await;
        assert_eq!((landed.returns, landed.failed), (1, 0), "{landed:?}");
        assert_eq!(world.fleet(&fleet.id).await.status, "completed");
        assert_eq!(
            world
                .number(&format!(
                    "SELECT small_cargo FROM planets WHERE id = {}",
                    world.attacker.planet_id
                ))
                .await,
            3,
            "{change}"
        );
    }
}

/// Steps 122 and 123 on a database that already has fleets and changed
/// settings, and a second time after that.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_fleet_steps_upgrade_a_database_in_use() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 2")
        .await;
    let fleet = world
        .launch(world.mission("early", "transport", "planet", &[("small_cargo", 1)]))
        .await
        .unwrap();
    // Back to how step 121 left these tables.
    world
        .client
        .batch_execute(
            "ALTER TABLE fleets DROP COLUMN target_owner_id CASCADE;
             DROP INDEX idx_fleets_espionage_launches;
             ALTER TABLE combat_reports DROP COLUMN battle_input, DROP COLUMN moon_creation;
             DELETE FROM config_parameters WHERE parameter_key IN
                 ('fleet.espionage_launches_per_minute', 'fleet.espionage_launches_per_target',
                  'fleet.expedition_outcomes', 'fleet.expedition_max_metal');
             UPDATE config_parameters SET max_value = 100, current_value = '50'
             WHERE parameter_key = 'combat.max_battle_rounds';",
        )
        .await
        .unwrap();
    for _ in 0..2 {
        for step in [
            include_str!("../../../database/sql/steps/122_fleet_resolution_facts.sql"),
            include_str!("../../../database/sql/steps/123_fleet_settings.sql"),
        ] {
            world.client.batch_execute(step).await.unwrap();
        }
        // An operator's value survives the second run.
        world
            .setting("fleet.espionage_launches_per_target", "7")
            .await;
    }
    assert_eq!(world.fleet(&fleet.id).await, fleet);
    assert_eq!(
        world
            .number("SELECT target_owner_id::BIGINT FROM fleets")
            .await,
        i64::from(world.defender.user_id)
    );
    for (key, value) in [
        ("fleet.espionage_launches_per_target", 7),
        ("combat.max_battle_rounds", 20),
    ] {
        assert_eq!(
            world
                .number(&format!(
                    "SELECT current_value::BIGINT FROM config_parameters
                     WHERE parameter_key = '{key}'"
                ))
                .await,
            value,
            "{key}"
        );
    }
    world.make_due().await;
    let tick = world.tick().await;
    assert_eq!((tick.arrivals, tick.failed), (1, 0), "{tick:?}");
}

#[tokio::test]
async fn specialist_salvagers_take_only_new_wreckage_and_can_harvest_again() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "salvager = 2, deathstar = 100, excavator = 1",
        )
        .await;
    world
        .stock(world.defender.planet_id, "excavator = 100")
        .await;
    world.setting("combat.loot_percentage", "0").await;
    world.setting("combat.debris_field_percentage", "0.3").await;
    world.setting("moon.chance_cap_percent", "0").await;
    military_score(&world, &world.defender, 10_000).await;
    let (galaxy, system, position) = world.defender.coordinates;
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO debris_fields (universe_id,galaxy,system,position,metal,crystal)
         VALUES ({},{galaxy},{system},{position},2000000,1000000)",
            world.universe_id
        ))
        .await
        .unwrap();
    assert!(world
        .launch(world.mission("fixed", "attack", "planet", &[("excavator", 1)]))
        .await
        .is_err());
    let raid = world
        .launch(world.mission(
            "raid",
            "attack",
            "planet",
            &[("salvager", 1), ("deathstar", 100)],
        ))
        .await
        .unwrap();
    world.make_due().await;
    let tick = world.tick().await;
    assert_eq!(tick.failed, 0, "{tick:?}");
    let returned = world.fleet(&raid.id).await;
    assert_eq!(returned.ships["salvager"], 1);
    let remaining = world
        .number(&format!(
            "SELECT excavator FROM planets WHERE id = {}",
            world.defender.planet_id
        ))
        .await;
    let lost = 100 - remaining;
    assert!(lost > 0);
    let metal = lost * 1050;
    let crystal = lost * 450;
    let recovered = [metal / 10, (crystal / 10).min(12000 - metal / 10)];
    assert_eq!([returned.cargo_metal, returned.cargo_crystal], recovered);
    assert_eq!(returned.result["salvaged"]["metal"], recovered[0]);
    assert_eq!(
        world.number("SELECT metal FROM debris_fields").await,
        2000000 + metal - recovered[0]
    );
    assert_eq!(
        world.number("SELECT crystal FROM debris_fields").await,
        1000000 + crystal - recovered[1]
    );
    let collected = world
        .launch(world.mission("recover", "harvest", "debris", &[("salvager", 1)]))
        .await
        .unwrap();
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    assert_eq!(world.fleet(&collected.id).await.cargo_metal, 12000);
}

#[tokio::test]
async fn specialist_surveyors_can_explore_and_bring_metal_home() {
    let world = World::create().await;
    world.stock(world.attacker.planet_id, "surveyor = 1").await;
    world.research(&world.attacker, "astrophysics = 3").await;
    world
        .setting("fleet.expedition_outcomes", ALL_ONE[1].1)
        .await;
    let (galaxy, system, _) = world.attacker.coordinates;
    let mut order = towards(
        world.mission(
            "explore",
            "expedition",
            "expedition_slot",
            &[("surveyor", 1)],
        ),
        (galaxy, system, 16),
    );
    order.hold_seconds = 7200;
    let fleet = world.launch(order).await.unwrap();
    for _ in 0..2 {
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
    }
    let returning = world.fleet(&fleet.id).await;
    assert!((1..=6500).contains(&returning.cargo_metal));
    assert_eq!(returning.result["metal"], returning.cargo_metal);
    world.make_due().await;
    assert_eq!(world.tick().await.returns, 1);
    assert_eq!(
        world
            .number(&format!(
                "SELECT surveyor FROM planets WHERE id = {}",
                world.attacker.planet_id
            ))
            .await,
        1
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bash_limit_serializes_competing_orders_and_preserves_replay() {
    let world = World::create().await;
    world.stock(world.attacker.planet_id, "cruiser = 10").await;
    world.setting("fair_play.bash_enabled", "true").await;
    world.setting("fair_play.bash_limit", "1").await;
    let attack = |key| world.mission(key, "attack", "planet", &[("cruiser", 1)]);
    let (one, two) = tokio::join!(
        world.database.launch_fleet(attack("first")),
        world.database.launch_fleet(attack("second"))
    );
    let (success, refused, key) = if one.is_ok() {
        (one, two, "first")
    } else {
        (two, one, "second")
    };
    let fleet = success.unwrap().mission;
    let denied = FleetWriteError::Invalid("repeated attack limit reached".into());
    assert_eq!(refused.unwrap_err(), denied);
    let remaining = world.holdings(&world.attacker).await;
    assert!(
        world
            .database
            .launch_fleet(attack(key))
            .await
            .unwrap()
            .idempotent_replay
    );
    assert_eq!(
        world
            .database
            .preview_fleet(attack("again"))
            .await
            .unwrap_err(),
        denied
    );
    assert_eq!(world.holdings(&world.attacker).await, remaining);
    assert_eq!(world.number("SELECT count(*) FROM fleets").await, 1);

    world
        .database
        .recall_fleet(&world.attacker.id, world.universe_id, &fleet.id)
        .await
        .unwrap();
    world
        .database
        .preview_fleet(attack("recalled"))
        .await
        .unwrap();
    world.setting("fair_play.bash_count_recalls", "true").await;
    assert_eq!(
        world
            .database
            .preview_fleet(attack("strict"))
            .await
            .unwrap_err(),
        denied
    );
    world.setting("fair_play.bash_observe_only", "true").await;
    world.database.preview_fleet(attack("watch")).await.unwrap();
    let flagged = "SELECT count(*) FROM player_activity_log WHERE activity_type='fleet_dispatch' AND activity_data->'bashing'->>'limit'='1'";
    assert_eq!(world.number(flagged).await, 0);
    for _ in 0..2 {
        world.database.launch_fleet(attack("watch")).await.unwrap();
    }
    assert_eq!(world.number(flagged).await, 1);
}

#[tokio::test]
async fn bash_limit_counts_escorts_and_moon_destruction_but_not_pure_probes() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "cruiser=10,espionage_probe=20,deathstar=5",
        )
        .await;
    world.moon_for(&world.defender, 9000).await;
    world
        .client
        .batch_execute(
            "UPDATE universes SET game_settings=game_settings ||
        '{\"fair_play.bash_enabled\":\"true\",\"fair_play.bash_limit\":\"1\"}'::jsonb",
        )
        .await
        .unwrap();
    let pure = world.mission("probe", "espionage", "planet", &[("espionage_probe", 1)]);
    let escorted = world.mission(
        "escort",
        "espionage",
        "planet",
        &[("espionage_probe", 1), ("cruiser", 1)],
    );
    world.launch(pure.clone()).await.unwrap();
    world.launch(escorted.clone()).await.unwrap();
    let denied = FleetWriteError::Invalid("repeated attack limit reached".into());
    world.database.preview_fleet(pure).await.unwrap();
    assert_eq!(
        world.database.preview_fleet(escorted).await.unwrap_err(),
        denied
    );
    assert_eq!(
        world
            .database
            .preview_fleet(world.mission("attack", "attack", "planet", &[("cruiser", 1)]))
            .await
            .unwrap_err(),
        denied
    );

    let destroy = world.mission("destroy", "destroy", "moon", &[("deathstar", 1)]);
    world.setting("fair_play.bash_per_player", "true").await;
    assert_eq!(
        world
            .database
            .preview_fleet(destroy.clone())
            .await
            .unwrap_err(),
        denied
    );
    world.setting("fair_play.bash_per_player", "false").await;
    world.launch(destroy).await.unwrap();
    let attack = world.mission("moon", "attack", "moon", &[("cruiser", 1)]);
    assert_eq!(
        world
            .database
            .preview_fleet(attack.clone())
            .await
            .unwrap_err(),
        denied
    );
    world
        .setting(
            "fair_play.exceptions",
            &format!("bash:{}:2099-12-31", world.attacker.id),
        )
        .await;
    world.database.preview_fleet(attack.clone()).await.unwrap();
    world
        .setting("fair_play.exceptions", "bash:0:2000-01-01")
        .await;
    assert_eq!(
        world.database.preview_fleet(attack).await.unwrap_err(),
        denied
    );
}

#[tokio::test]
async fn bash_limit_only_exempts_defender_victories_and_inactivity_when_configured() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "light_fighter=10")
        .await;
    world
        .stock(world.defender.planet_id, "rocket_launcher=20000")
        .await;
    let attack = world.mission("fighter", "attack", "planet", &[("light_fighter", 1)]);
    world.launch(attack.clone()).await.unwrap();
    world.setting("fair_play.bash_enabled", "true").await;
    world.setting("fair_play.bash_limit", "1").await;
    world
        .setting("fair_play.bash_count_defender_wins", "false")
        .await;
    let denied = FleetWriteError::Invalid("repeated attack limit reached".into());
    assert_eq!(
        world
            .database
            .preview_fleet(attack.clone())
            .await
            .unwrap_err(),
        denied
    );
    world.make_due().await;
    world.tick().await;
    assert_eq!(
        world
            .number("SELECT count(*) FROM fleets WHERE result->>'winner'='defender'")
            .await,
        1
    );
    world.database.preview_fleet(attack.clone()).await.unwrap();
    world
        .setting("fair_play.bash_count_defender_wins", "true")
        .await;
    world
        .setting("fair_play.bash_exempt_inactive", "true")
        .await;
    assert_eq!(
        world
            .database
            .preview_fleet(attack.clone())
            .await
            .unwrap_err(),
        denied
    );
    world.client.execute("UPDATE users SET created_at=now()-interval '10 days',last_login=NULL,last_login_at=NULL WHERE id=$1",&[&world.defender.user_id]).await.unwrap();
    world.database.preview_fleet(attack.clone()).await.unwrap();
    world.setting("fair_play.bash_inactive_days", "12").await;
    assert_eq!(
        world.database.preview_fleet(attack).await.unwrap_err(),
        denied
    );
}

#[tokio::test]
async fn bash_window_counts_launch_times_and_does_not_exempt_bots_by_default() {
    let world = World::create().await;
    world.stock(world.attacker.planet_id, "cruiser=20").await;
    let input = world.mission("first", "attack", "planet", &[("cruiser", 1)]);
    world.launch(input.clone()).await.unwrap();
    // Insert another launch as it stood 25 hours ago without changing the
    // immutable facts of the real one or relying on a particular time of day.
    world
        .client
        .batch_execute(
            "INSERT INTO fleets
         SELECT archived.* FROM fleets f CROSS JOIN LATERAL
         jsonb_populate_record(NULL::fleets, to_jsonb(f) || jsonb_build_object(
             'id',nextval(pg_get_serial_sequence('fleets','id')),
             'command_id','yesterday',
             'departed_at',f.departed_at-interval '25 hours',
             'unadjusted_arrives_at',f.unadjusted_arrives_at-interval '25 hours',
             'arrives_at',f.arrives_at-interval '25 hours',
             'returns_at',f.returns_at-interval '25 hours',
             'phase_due_at',f.phase_due_at-interval '25 hours',
             'departure_time',f.departure_time-interval '25 hours',
             'arrival_time',f.arrival_time-interval '25 hours',
             'return_time',f.return_time-interval '25 hours'
         )) archived WHERE f.command_id='first'",
        )
        .await
        .unwrap();
    world.setting("fair_play.bash_enabled", "true").await;
    world.setting("fair_play.bash_limit", "2").await;
    world.database.preview_fleet(input.clone()).await.unwrap();
    world.setting("fair_play.bash_window_hours", "26").await;
    let denied = FleetWriteError::Invalid("repeated attack limit reached".into());
    assert_eq!(
        world
            .database
            .preview_fleet(input.clone())
            .await
            .unwrap_err(),
        denied
    );
    world.setting("bots.raids_per_bot_per_day", "0").await;
    world.setting("bots.raids_by_player_per_day", "0").await;
    world
        .client
        .execute(
            "UPDATE users SET is_bot=true,show_bot_badge=false WHERE id=$1",
            &[&world.defender.user_id],
        )
        .await
        .unwrap();
    assert_eq!(
        world
            .database
            .preview_fleet(input.clone())
            .await
            .unwrap_err(),
        denied
    );
    world.setting("fair_play.bash_exempt_bots", "true").await;
    world.database.preview_fleet(input).await.unwrap();
}

#[tokio::test]
async fn expedition_resource_caps_and_hostile_fleets() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo = 100")
        .await;
    let (galaxy, system, _) = world.attacker.coordinates;
    let order = |command: &str, ships: i64| {
        let mut input = towards(
            world.mission(
                command,
                "expedition",
                "expedition_slot",
                &[("small_cargo", ships)],
            ),
            (galaxy, system, 16),
        );
        input.hold_seconds = 0;
        input
    };

    world.research(&world.attacker, "astrophysics = 4").await;
    for key in ["crystal", "deuterium", "pirates", "aliens"] {
        let mut table = serde_json::json!({"nothing":0,"metal":0,"darkMatter":0,"shipLoss":0,"crystal":0,"deuterium":0,"pirates":0,"aliens":0});
        table[key] = serde_json::json!(100);
        world
            .setting("fleet.expedition_outcomes", &table.to_string())
            .await;
        if matches!(key, "crystal" | "deuterium") {
            world
                .setting(&format!("fleet.expedition_max_{key}"), "1")
                .await;
        }
        let fleet = world.launch(order(key, 8)).await.unwrap();
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
        let done = world.fleet(&fleet.id).await;
        if matches!(key, "crystal" | "deuterium") {
            assert_eq!(done.result[key], 1);
            assert_eq!(done.cargo_metal, 0);
            assert_eq!(done.cargo_crystal, i64::from(key == "crystal"));
            assert_eq!(done.cargo_deuterium, i64::from(key == "deuterium"));
        } else {
            assert_eq!(done.result["outcome"], key);
            assert!(done.result["rounds"].as_u64().unwrap() > 0);
            assert_eq!(
                done.ships.get("small_cargo").copied().unwrap_or(0)
                    + done.result["lost"].as_i64().unwrap(),
                8
            );
        }
        world.make_due().await;
        assert_eq!(world.tick().await.failed, 0);
    }
}

#[tokio::test]
async fn expedition_optional_finds_land_once_and_black_holes_destroy_every_ship() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "small_cargo=20, light_fighter=20")
        .await;
    world.research(&world.attacker, "astrophysics=4").await;
    let (galaxy, system, _) = world.attacker.coordinates;
    let order = |name: &str| {
        towards(
            world.mission(
                name,
                "expedition",
                "expedition_slot",
                &[("small_cargo", 3), ("light_fighter", 2)],
            ),
            (galaxy, system, 16),
        )
    };
    let before = world.holdings(&world.attacker).await.ships;
    let mut table = serde_json::json!({"nothing":0,"metal":0,"crystal":0,"deuterium":0,"shipLoss":0,
        "darkMatter":0,"pirates":0,"aliens":0,"ships":100,"blackHole":0});
    world
        .setting("fleet.expedition_outcomes", &table.to_string())
        .await;
    world.setting("fleet.expedition_max_ships", "1").await;
    let fleet = world.launch(order("recover")).await.unwrap();
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    let found = world.fleet(&fleet.id).await;
    assert_eq!(found.result["outcome"], "ships");
    assert_eq!(found.result["amount"], 1);
    assert_eq!(world.holdings(&world.attacker).await.ships, before);
    world.make_due().await;
    assert_eq!(world.tick().await.returns, 1);
    assert_eq!(world.tick().await.returns, 0);
    assert_eq!(world.holdings(&world.attacker).await.ships, before + 1);
    table["ships"] = 0.into();
    table["blackHole"] = 100.into();
    world
        .setting("fleet.expedition_outcomes", &table.to_string())
        .await;
    let preview = world.database.preview_fleet(order("risk")).await.unwrap();
    assert_eq!(preview.black_hole_percent, Some(100));
    let fleet = world.launch(order("black-hole")).await.unwrap();
    world.make_due().await;
    assert_eq!(world.tick().await.failed, 0);
    let lost = world.fleet(&fleet.id).await;
    assert_eq!(lost.status, "destroyed");
    assert_eq!(lost.result["outcome"], "black_hole");
    assert_eq!(lost.result["lost"], 5);
    assert_eq!(world.holdings(&world.attacker).await.ships, before + 1 - 5);
    assert_eq!(world.tick().await.returns, 0);
}

#[tokio::test]
async fn expedition_planner_respects_class_switch_pathfinder_and_time() {
    let world = World::create().await;
    let (galaxy, system, _) = world.attacker.coordinates;
    let mut input = towards(
        world.mission(
            "explore",
            "expedition",
            "expedition_slot",
            &[("small_cargo", 2), ("surveyor", 1)],
        ),
        (galaxy, system, 16),
    );
    input.hold_seconds = 7200;
    world
        .client
        .execute(
            "UPDATE users SET commander_class='discoverer' WHERE id=$1",
            &[&world.attacker.user_id],
        )
        .await
        .unwrap();
    world.setting("fleet.expedition_max_metal", "1000").await;
    world
        .setting("fleet.expedition_max_dark_matter", "100")
        .await;
    let (plan, off) = world
        .database
        .calculate_expedition(input.clone())
        .await
        .unwrap();
    assert_eq!(plan.hold_seconds, 7200);
    assert_eq!(off["classBonus"], 0);
    assert_eq!(off["holdBonus"], 0);
    assert_eq!(off["maxMetal"], 1000);
    world.setting("gameplay.player_classes", "true").await;
    world.setting("fleet.expedition_hourly_bonus", "2").await;
    let (_, active) = world
        .database
        .calculate_expedition(input.clone())
        .await
        .unwrap();
    assert_eq!(active["maxMetal"], 1790);
    assert_eq!(active["maxDarkMatter"], 175);
    input.ships.remove("surveyor");
    let (_, solo) = world.database.calculate_expedition(input).await.unwrap();
    assert_eq!(solo["maxMetal"], 1540);
    assert_eq!(solo["maxDarkMatter"], 150);
}
