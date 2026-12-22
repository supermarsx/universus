//! Settings that the rest of the game cannot follow must not be accepted.

mod fleet_support;

use fleet_support::World;
use platform_db::{AccountCreateInput, Database, SettingChangeError};
use platform_testkit::TestDatabase;

const REPAIR: &str =
    include_str!("../../../database/sql/steps/228_settings_the_game_can_follow.sql");
const MAP: [(&str, i32); 3] = [
    ("universe.max_galaxies", 9),
    ("universe.max_systems", 499),
    ("universe.max_planets", 15),
];

async fn register(database: &Database, name: &str) -> Result<i32, String> {
    database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{name}@example.test"),
            password_hash: "!test!".to_string(),
        })
        .await
        .map(|account| account.id.parse().unwrap())
        .map_err(|error| format!("{error:?}"))
}

fn refused(result: Result<platform_db::SettingRow, SettingChangeError>) -> String {
    match result {
        Err(SettingChangeError::Invalid(message)) => message,
        other => panic!("not refused: {other:?}"),
    }
}

#[tokio::test]
async fn the_map_cannot_be_larger_than_the_planets_table() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = register(&database, "MapAdmin").await.unwrap();
    for (key, largest) in MAP {
        refused(
            database
                .set_setting(key, &(largest + 1).to_string(), admin, None)
                .await,
        );
        let setting = database.setting(key).await.unwrap();
        assert_eq!(setting.value, Some(largest.to_string()));
        assert_eq!(setting.max_value, Some(largest.to_string()));
    }
    // A home planet needs one of the positions from 4 on.
    refused(
        database
            .set_setting("universe.max_planets", "3", admin, None)
            .await,
    );
}

#[tokio::test]
async fn a_map_of_the_smallest_size_still_takes_players() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = register(&database, "MapAdmin").await.unwrap();
    db.client()
        .await
        .batch_execute("UPDATE planets SET galaxy = 1, system = 1, position = 4")
        .await
        .unwrap();
    for (key, _) in MAP {
        let smallest = database.setting(key).await.unwrap().min_value.unwrap();
        database
            .set_setting(key, &smallest, admin, None)
            .await
            .unwrap_or_else(|error| panic!("{key} = {smallest}: {error}"));
    }
    register(&database, "Second").await.unwrap();
}

#[tokio::test]
async fn a_map_does_not_shrink_past_a_planet_or_a_debris_field() {
    let world = World::create().await;
    let admin = world.outsider.user_id;
    world
        .client
        .batch_execute(&format!(
            "UPDATE planets SET galaxy = 7, system = 300, position = 13 WHERE id = {}",
            world.defender.planet_id
        ))
        .await
        .unwrap();
    for (key, inside, outside) in [
        ("universe.max_galaxies", "7", "6"),
        ("universe.max_systems", "300", "299"),
        ("universe.max_planets", "13", "12"),
    ] {
        let message = refused(world.database.set_setting(key, outside, admin, None).await);
        assert!(
            message.contains(key) && message.contains("1 planet"),
            "{message}"
        );
        world
            .database
            .set_setting(key, inside, admin, None)
            .await
            .unwrap();
    }
    // The database holds to it too, for any other writer.
    let written = world
        .client
        .batch_execute(
            "UPDATE config_parameters SET current_value = '5'
             WHERE parameter_key = 'universe.max_planets'",
        )
        .await;
    assert!(written.is_err());
    let founded = world
        .client
        .batch_execute(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT user_id, universe_id, 'Beyond', 1, 1, 14 FROM planets LIMIT 1",
        )
        .await;
    assert!(founded.is_err(), "a planet outside the map");

    world
        .client
        .batch_execute(&format!(
            "UPDATE planets SET galaxy = 1, system = 2, position = 5 WHERE id = {};
             INSERT INTO debris_fields (universe_id, galaxy, system, position, metal, crystal)
             VALUES ({}, 7, 1, 5, 100, 0)",
            world.defender.planet_id, world.universe_id
        ))
        .await
        .unwrap();
    let shrink = || {
        world
            .database
            .set_setting("universe.max_galaxies", "6", admin, None)
    };
    assert!(refused(shrink().await).contains("1 debris field"));
    world
        .client
        .batch_execute("UPDATE debris_fields SET metal = 0")
        .await
        .unwrap();
    shrink().await.unwrap();
}

/// The map shrank after the launch, or the fleet left while 18 was allowed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_colony_fleet_to_a_place_outside_the_map_comes_home() {
    let world = World::create().await;
    let attacker = &world.attacker;
    world
        .stock(attacker.planet_id, "colony_ship = 2, small_cargo = 2")
        .await;
    world.research(attacker, "astrophysics = 9").await;
    let before = world.holdings(attacker).await;
    let mut fuel = 0;
    let mut fleets = Vec::new();
    for position in [14, 15] {
        let mut input = world.mission(
            &format!("settle-{position}"),
            "colonize",
            "empty_coordinate",
            &[("colony_ship", 1), ("small_cargo", 1)],
        );
        input.target_position = position;
        input.cargo_metal = 500;
        let fleet = world.launch(input).await.unwrap();
        fuel += fleet.fuel_consumed;
        fleets.push(fleet.id);
    }
    world
        .client
        .batch_execute(&format!(
            "ALTER TABLE fleets DISABLE TRIGGER fleets_launch_facts_immutable;
             UPDATE fleets SET target_position = 18, applied_max_positions = 50 WHERE id = {};
             ALTER TABLE fleets ENABLE TRIGGER fleets_launch_facts_immutable",
            fleets[1]
        ))
        .await
        .unwrap();
    world
        .database
        .set_setting("universe.max_planets", "13", world.outsider.user_id, None)
        .await
        .unwrap();

    let mut late = world.mission(
        "late",
        "colonize",
        "empty_coordinate",
        &[("colony_ship", 1)],
    );
    late.target_position = 14;
    assert!(world.launch(late).await.is_err(), "outside the map now");

    world.make_due().await;
    let result = world.tick().await;
    assert_eq!((result.arrivals, result.failed), (2, 0), "{result:?}");
    for id in &fleets {
        let fleet = world.fleet(id).await;
        assert_eq!(fleet.status, "returning");
        assert_eq!(fleet.result["reason"], "outside_map");
    }
    world.make_due().await;
    assert_eq!(world.tick().await.returns, 2);
    let after = world.holdings(attacker).await;
    assert_eq!((after.metal, after.ships), (before.metal, before.ships));
    assert!(after.deuterium >= before.deuterium - fuel);
}

/// Values stored before step 228 are brought back to what the game can follow,
/// and the history says so.
#[tokio::test]
async fn stored_values_nothing_can_follow_are_repaired_with_a_record() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let admin = register(&database, "MapAdmin").await.unwrap();
    let client = db.client().await;
    client
        .batch_execute(
            "ALTER TABLE config_parameters DISABLE TRIGGER USER;
             UPDATE config_parameters SET current_value = '9999'
             WHERE parameter_key = 'universe.max_systems';
             UPDATE config_parameters SET current_value = '50'
             WHERE parameter_key = 'universe.max_planets';
             UPDATE config_parameters SET current_value = '2'
             WHERE parameter_key = 'universe.max_galaxies';
             UPDATE config_parameters SET current_value = '4'
             WHERE parameter_key = 'universe.player_starting_planets';
             ALTER TABLE config_parameters ENABLE TRIGGER USER;
             ALTER TABLE planets DISABLE TRIGGER USER;
             UPDATE planets SET galaxy = 5;
             ALTER TABLE planets ENABLE TRIGGER USER;",
        )
        .await
        .unwrap();
    client.batch_execute(REPAIR).await.unwrap();
    client.batch_execute(REPAIR).await.expect("a second run");

    for (key, old, new) in [
        ("universe.max_systems", "9999", "499"),
        ("universe.max_planets", "50", "15"),
        // Shrunk past a planet: as large again as that planet needs.
        ("universe.max_galaxies", "2", "5"),
    ] {
        assert_eq!(database.setting(key).await.unwrap().value.unwrap(), new);
        let history = database.setting_history(Some(key), 10).await.unwrap();
        assert_eq!(history.len(), 1, "{key}: {history:?}");
        assert_eq!(history[0].old_value.as_deref(), Some(old));
        assert_eq!(history[0].new_value.as_deref(), Some(new));
        assert!(history[0].reason.as_deref().unwrap().contains("228"));
    }
    register(&database, "Second").await.unwrap();

    // A setting nothing reads is no longer offered; its value stays on record.
    let retired = "universe.player_starting_planets";
    assert_eq!(
        database.setting(retired).await,
        Err(SettingChangeError::NotFound)
    );
    assert_eq!(
        database.set_setting(retired, "2", admin, None).await,
        Err(SettingChangeError::NotFound)
    );
    let kept: String = client
        .query_one(
            "SELECT current_value FROM config_parameters
             WHERE parameter_key = $1 AND retired_at IS NOT NULL",
            &[&retired],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(kept, "4");
}

/// Every setting on offer is read by the game.
#[tokio::test]
async fn settings_that_do_nothing_are_not_offered() {
    let db = TestDatabase::create().await;
    let database = db.database();
    for setting in database.settings(None).await.unwrap() {
        for dead in ["gameplay.", "notifications.", "universe.player_starting"] {
            assert!(!setting.key.starts_with(dead), "{} is offered", setting.key);
        }
    }
    let categories = database.setting_categories().await.unwrap();
    assert!(!categories.iter().any(|it| it.category == "notifications"));
}
