mod fleet_support;

use fleet_support::World;
use game_economy::{Building, Technology, Unit};
use platform_db::{
    end_modifier, lower_score_for_units, save_ships_in_dock, start_modifier, AccountCreateInput,
    Database, GameplayCompletionKind, GameplayPlanetRow, GameplayQueueInput, GameplayQueueRow,
    GameplayVacationError, GameplayWriteError, ModifierEffect, ModifierScope,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

const GAMEPLAY_SCHEMA: &str =
    include_str!("../../../database/sql/steps/49_durable_gameplay_loop.sql");
const AUTHORITATIVE_GAMEPLAY_SCHEMA: &str =
    include_str!("../../../database/sql/steps/50_authoritative_gameplay_state.sql");
const RESOURCE_ACCRUAL_SCHEMA: &str =
    include_str!("../../../database/sql/steps/51_resource_accrual_remainders.sql");

/// Saved settings of the round trip; not the defaults, to show they are read.
const STARTING_METAL: i64 = 125_000;
const STARTING_CRYSTAL: i64 = 94_500;
const STARTING_DEUTERIUM: i64 = 40_250;

/// A connection of the kind that the services have.
async fn pooled_client(db: &TestDatabase) -> deadpool_postgres::ClientWrapper {
    // Its task ends with the connection and is not ours to end.
    deadpool_postgres::ClientWrapper::new(db.client().await, tokio::spawn(async {}))
}

async fn set_starting_stock(client: &Client, metal: i64, crystal: i64, deuterium: i64) {
    for (resource, amount) in [
        ("metal", metal),
        ("crystal", crystal),
        ("deuterium", deuterium),
    ] {
        let updated = client
            .execute(
                "UPDATE config_parameters SET current_value = $2 WHERE parameter_key = $1",
                &[
                    &format!("resources.starting_{resource}"),
                    &amount.to_string(),
                ],
            )
            .await
            .unwrap();
        assert_eq!(updated, 1);
    }
}

fn account_input(username: &str, email: &str) -> AccountCreateInput {
    AccountCreateInput {
        username: username.to_string(),
        email: email.to_string(),
        password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
    }
}

fn building_input(user_id: &str, planet_id: &str) -> GameplayQueueInput {
    GameplayQueueInput {
        user_id: user_id.to_string(),
        planet_id: planet_id.to_string(),
        item_type: "metal_mine".to_string(),
        target_level: Some(1),
        quantity: None,
        metal_cost: 60,
        crystal_cost: 15,
        deuterium_cost: 0,
        energy_required: 0,
        duration_seconds: 0,
    }
}

/// Upgrades a database that holds rows from before migration 49, then
/// exercises the repository on the full migration chain.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn durable_gameplay_schema_and_repository_round_trip() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(48).await;
    let client = db.client().await;

    // Seed pre-status prototype rows. Valid unknown rows must be quarantined,
    // malformed rows terminalized, and moon work isolated from planet workers.
    client
        .batch_execute(
            "ALTER TABLE shipyard_queue ADD COLUMN status VARCHAR(20);
             INSERT INTO users (username, email, password_hash)
             VALUES ('Legacy', 'legacy@example.com', '!legacy!');
             INSERT INTO planets
                (user_id, name, galaxy, system, position, metal, crystal, deuterium,
                 small_cargo)
             VALUES (1, 'Legacy Prime', 9, 499, 15, 1000, 1000, 1000, 10);
             INSERT INTO moons
                (planet_id, user_id, name, diameter, total_fields, used_fields)
             VALUES (1, 1, 'Legacy Moon', 5000, 20, 0);
             INSERT INTO construction_queue
                (planet_id, moon_id, location_type, building_type, level, end_time,
                 metal_cost, crystal_cost, deuterium_cost)
             VALUES (NULL, 1, 'moon', 'lunar_base', 1, now() - interval '1 hour',
                     100, 100, 0);
             INSERT INTO shipyard_queue
                (planet_id, location_type, unit_type, quantity, end_time,
                 metal_cost, crystal_cost, deuterium_cost, status)
             VALUES
                (1, 'planet', 'small_cargo', 2, now() - interval '1 hour', 10, 10, 0, NULL),
                (1, 'planet', 'small_cargo', -5, now() - interval '1 hour', 0, 0, 0, NULL),
                (1, 'planet', 'small_cargo', 5, now() - interval '2 hours', 0, 0, 0,
                 'completed');",
        )
        .await
        .expect("seed legacy queue rows");

    db.migrate_through(49).await;
    client
        .batch_execute(GAMEPLAY_SCHEMA)
        .await
        .expect("gameplay migration repeat application");
    db.migrate_through(50).await;
    client
        .batch_execute(AUTHORITATIVE_GAMEPLAY_SCHEMA)
        .await
        .expect("authoritative gameplay migration repeat application");
    client
        .batch_execute(
            "SET TIME ZONE 'America/New_York';
             UPDATE planets
             SET last_resource_update = TIMESTAMP '2024-03-10 01:30:00'
             WHERE id = 1;",
        )
        .await
        .expect("seed timezone-free resource timestamp across DST boundary");
    // The runner connects on its own, so give it the hostile zone as well.
    let set_zone = |zone: &str| format!("ALTER DATABASE {} SET timezone TO '{zone}'", db.name());
    client
        .batch_execute(&set_zone("America/New_York"))
        .await
        .unwrap();
    db.migrate_through(51).await;
    client
        .batch_execute(RESOURCE_ACCRUAL_SCHEMA)
        .await
        .expect("resource accrual migration repeat application");
    assert!(client
        .query_one(
            "SELECT last_resource_update =
                    TIMESTAMPTZ '2024-03-10 01:30:00+00' AS interpreted_as_utc
             FROM planets WHERE id = 1",
            &[],
        )
        .await
        .unwrap()
        .get::<_, bool>("interpreted_as_utc"));
    client.batch_execute("SET TIME ZONE 'UTC';").await.unwrap();
    client.batch_execute(&set_zone("UTC")).await.unwrap();
    db.migrate().await;

    let legacy_rows = client
        .query(
            "SELECT quantity, status FROM shipyard_queue ORDER BY id",
            &[],
        )
        .await
        .expect("read migrated legacy queues");
    assert_eq!(
        legacy_rows[0].get::<_, String>("status"),
        "legacy_unclassified"
    );
    assert_eq!(legacy_rows[1].get::<_, String>("status"), "failed");
    assert_eq!(legacy_rows[2].get::<_, String>("status"), "completed");
    assert_eq!(
        client
            .query_one("SELECT status FROM construction_queue", &[])
            .await
            .unwrap()
            .get::<_, String>("status"),
        "legacy_unclassified"
    );

    let database = db.database();
    database
        .gameplay_repository_ready()
        .await
        .expect("repository readiness");
    client
        .batch_execute(
            "DROP INDEX idx_shipyard_queue_due;
             CREATE INDEX idx_shipyard_queue_due ON shipyard_queue (id)
             WHERE status = 'queued';",
        )
        .await
        .unwrap();
    assert!(database.gameplay_repository_ready().await.is_err());
    client
        .batch_execute("DROP INDEX idx_shipyard_queue_due;")
        .await
        .unwrap();
    client
        .batch_execute(GAMEPLAY_SCHEMA)
        .await
        .expect("restore validated gameplay index definition");
    database
        .gameplay_repository_ready()
        .await
        .expect("readiness after index restoration");
    client
        .batch_execute(
            "ALTER TABLE planets
             DROP CONSTRAINT planets_metal_production_remainder_valid;",
        )
        .await
        .unwrap();
    assert!(database.gameplay_repository_ready().await.is_err());
    client
        .batch_execute(RESOURCE_ACCRUAL_SCHEMA)
        .await
        .expect("restore validated resource remainder constraint");
    database
        .gameplay_repository_ready()
        .await
        .expect("readiness after resource constraint restoration");
    assert!(client
        .batch_execute(
            "UPDATE planets
             SET metal_production_remainder = 'NaN'::DOUBLE PRECISION
             WHERE id = 1;"
        )
        .await
        .is_err());
    let legacy_result = database
        .process_due_gameplay_queues(10)
        .await
        .expect("legacy quarantine processing pass");
    assert_eq!(legacy_result, Default::default());
    assert_eq!(
        client
            .query_one(
                "SELECT small_cargo::BIGINT AS count FROM planets WHERE id = 1",
                &[]
            )
            .await
            .unwrap()
            .get::<_, i64>("count"),
        10,
        "malformed legacy quantity must never subtract inventory"
    );

    client
        .execute(
            "INSERT INTO shipyard_queue
                (planet_id, location_type, unit_type, quantity, start_time, end_time,
                 metal_cost, crystal_cost, deuterium_cost, status, processing_started_at)
             VALUES (1, 'planet', 'small_cargo', 1, now() - interval '1 hour',
                     now() - interval '30 minutes', 0, 0, 0, 'processing',
                     now() - interval '30 minutes')",
            &[],
        )
        .await
        .expect("seed stale external processing claim");
    assert_eq!(
        database.process_due_gameplay_queues(10).await.unwrap(),
        Default::default()
    );
    assert_eq!(
        client
            .query_one(
                "SELECT status FROM shipyard_queue ORDER BY id DESC LIMIT 1",
                &[]
            )
            .await
            .unwrap()
            .get::<_, String>("status"),
        "stale_processing",
        "stale external claims must stop blocking the active queue index"
    );

    // A failure after the user insert must roll the whole registration back.
    client
        .batch_execute(
            "CREATE FUNCTION reject_starting_planet() RETURNS trigger
             LANGUAGE plpgsql AS $$ BEGIN
                 RAISE EXCEPTION 'injected starting planet failure';
             END $$;
             CREATE TRIGGER reject_starting_planet
             BEFORE INSERT ON planets FOR EACH ROW
             EXECUTE FUNCTION reject_starting_planet();",
        )
        .await
        .unwrap();
    assert!(database
        .register_account_with_starting_state(account_input(
            "RollbackCommander",
            "rollback@example.com"
        ))
        .await
        .is_err());
    client
        .batch_execute(
            "DROP TRIGGER reject_starting_planet ON planets;
             DROP FUNCTION reject_starting_planet();",
        )
        .await
        .unwrap();
    assert_eq!(
        client
            .query_one(
                "SELECT COUNT(*)::BIGINT AS count FROM users
                 WHERE email = 'rollback@example.com'",
                &[]
            )
            .await
            .unwrap()
            .get::<_, i64>("count"),
        0
    );

    set_starting_stock(
        &client,
        STARTING_METAL,
        STARTING_CRYSTAL,
        STARTING_DEUTERIUM,
    )
    .await;
    let first_registration = database
        .register_account_with_starting_state(account_input("CommanderOne", "one@example.com"));
    let second_registration = database
        .register_account_with_starting_state(account_input("CommanderTwo", "two@example.com"));
    let (first, second) = tokio::join!(first_registration, second_registration);
    let first = first.expect("concurrent first registration");
    let second = second.expect("concurrent second registration");
    assert_eq!(first.universe_id, Some(1));
    assert_eq!(second.universe_id, Some(1));
    assert_eq!(database.gameplay_universe_speed(1).await.unwrap(), Some(1));
    // Equal scores have an order: who reached the score first (RNK-005). The
    // player of the legacy database was there before both.
    let mut ranks = Vec::new();
    for player in [&first, &second] {
        let meta = database.gameplay_profile_meta_for_user(&player.id).await;
        ranks.push(meta.unwrap().unwrap().rank);
    }
    ranks.sort();
    assert_eq!(ranks, [Some(2), Some(3)]);
    let first_planet = database
        .gameplay_planets_for_user(&first.id)
        .await
        .unwrap()
        .remove(0);
    let second_planet = database
        .gameplay_planets_for_user(&second.id)
        .await
        .unwrap()
        .remove(0);
    assert_ne!(
        (
            first_planet.galaxy,
            first_planet.system,
            first_planet.position
        ),
        (
            second_planet.galaxy,
            second_planet.system,
            second_planet.position
        ),
        "registration coordinate allocation must be unique"
    );
    assert_eq!(first_planet.metal, STARTING_METAL);
    assert_eq!(first_planet.crystal, STARTING_CRYSTAL);
    assert_eq!(first_planet.deuterium, STARTING_DEUTERIUM);
    assert!(database
        .gameplay_research_for_user(&first.id)
        .await
        .unwrap()
        .is_some());
    assert_eq!(first_planet.universe_id, 1);
    assert_eq!(
        database
            .gameplay_score_for_user(&first.id)
            .await
            .unwrap()
            .unwrap()
            .total_score,
        0,
        "registration must provision score state"
    );

    let provisioned = database
        .gameplay_provision_planet_at_next_coordinate(&first.id, "Silent Colony")
        .await
        .expect("shared coordinate provisioning contract");
    assert_eq!(provisioned.user_id, first.id);
    assert_eq!(provisioned.name, "Silent Colony");
    assert_eq!(provisioned.universe_id, first_planet.universe_id);
    assert_eq!(
        (
            provisioned.metal,
            provisioned.crystal,
            provisioned.deuterium
        ),
        (0, 0, 0)
    );
    assert_ne!(
        (provisioned.galaxy, provisioned.system, provisioned.position),
        (
            first_planet.galaxy,
            first_planet.system,
            first_planet.position
        )
    );

    // Tick-less accrual is persisted under the same planet lock used by
    // affordability checks. Account aggregates are owned reads too, so they
    // must materialize before summing rather than returning stale stock.
    let accrual_account = database
        .register_account_with_starting_state(account_input(
            "AccrualCommander",
            "accrual@example.com",
        ))
        .await
        .unwrap();
    let accrual_planet = database
        .gameplay_planets_for_user(&accrual_account.id)
        .await
        .unwrap()
        .remove(0);
    let accrual_planet_id = accrual_planet.id.parse::<i32>().unwrap();
    client
        .execute(
            "UPDATE planets
             SET metal = 0, crystal = 0, deuterium = 0, energy = 0,
                 metal_mine = 1, crystal_mine = 0, deuterium_synthesizer = 0,
                 solar_plant = 20, fusion_reactor = 0,
                 metal_storage = 5, crystal_storage = 5, deuterium_tank = 5,
                 metal_production_remainder = 0,
                 crystal_production_remainder = 0,
                 deuterium_production_remainder = 0,
                 last_resource_update = clock_timestamp() - interval '1 hour'
             WHERE id = $1",
            &[&accrual_planet_id],
        )
        .await
        .unwrap();
    let offline = database
        .gameplay_account_resources(&accrual_account.id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        (63..=64).contains(&offline.metal),
        "one offline hour of base income and a level-one mine: {offline:?}"
    );
    assert_eq!(offline.crystal, 15);
    assert_eq!(offline.deuterium, 0);
    let immediate = database
        .gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(immediate.metal, offline.metal);

    // Production caps new resources, while a pre-existing over-cap grant is
    // never silently destroyed by a read.
    client
        .execute(
            "UPDATE planets
             SET metal = 9995, metal_mine = 10, solar_plant = 20,
                 metal_storage = 0, metal_production_remainder = 0,
                 last_resource_update = clock_timestamp() - interval '1 hour'
             WHERE id = $1",
            &[&accrual_planet_id],
        )
        .await
        .unwrap();
    assert_eq!(
        database
            .gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
            .await
            .unwrap()
            .unwrap()
            .metal,
        10_000
    );
    client
        .execute(
            "UPDATE planets
             SET metal = 10123, metal_production_remainder = 0,
                 last_resource_update = clock_timestamp() - interval '1 hour'
             WHERE id = $1",
            &[&accrual_planet_id],
        )
        .await
        .unwrap();
    assert_eq!(
        database
            .gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
            .await
            .unwrap()
            .unwrap()
            .metal,
        10_123
    );

    // A database clock that appears behind the saved snapshot neither grants
    // resources nor rewinds the timestamp.
    client
        .execute(
            "UPDATE planets
             SET metal = 100, metal_mine = 10, metal_production_remainder = 0,
                 last_resource_update = clock_timestamp() + interval '1 hour'
             WHERE id = $1",
            &[&accrual_planet_id],
        )
        .await
        .unwrap();
    assert_eq!(
        database
            .gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
            .await
            .unwrap()
            .unwrap()
            .metal,
        100
    );
    assert!(client
        .query_one(
            "SELECT last_resource_update > clock_timestamp() AS future
             FROM planets WHERE id = $1",
            &[&accrual_planet_id],
        )
        .await
        .unwrap()
        .get::<_, bool>("future"));

    // Concurrent owned reads serialize on the planet and consume the offline
    // interval once rather than multiplying production by the reader count.
    client
        .execute(
            "UPDATE planets
             SET metal = 0, crystal = 0, deuterium = 0,
                 metal_mine = 1, crystal_mine = 0, deuterium_synthesizer = 0,
                 solar_plant = 20, metal_storage = 5,
                 metal_production_remainder = 0,
                 crystal_production_remainder = 0,
                 deuterium_production_remainder = 0,
                 last_resource_update = clock_timestamp() - interval '1 hour'
             WHERE id = $1",
            &[&accrual_planet_id],
        )
        .await
        .unwrap();
    let read_a = database.clone();
    let read_b = database.clone();
    let (read_a, read_b) = tokio::join!(
        read_a.gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id),
        read_b.gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
    );
    read_a.unwrap().unwrap();
    read_b.unwrap().unwrap();
    let once = database
        .gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
        .await
        .unwrap()
        .unwrap();
    assert!((63..=64).contains(&once.metal));

    // A read racing an enqueue shares the same lock. The trusted integer cost
    // is deducted exactly once from the materialized stock and survives a new
    // pool instance (the restart boundary).
    client
        .execute(
            "UPDATE planets
             SET metal = 1000, crystal = 1000, deuterium = 100,
                 metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                 solar_plant = 0, fusion_reactor = 0,
                 metal_production_remainder = 0,
                 crystal_production_remainder = 0,
                 deuterium_production_remainder = 0,
                 last_resource_update = clock_timestamp() - interval '1 hour'
             WHERE id = $1",
            &[&accrual_planet_id],
        )
        .await
        .unwrap();
    let accrual_build = GameplayQueueInput {
        user_id: accrual_account.id.clone(),
        planet_id: accrual_planet.id.clone(),
        item_type: "metal_mine".to_string(),
        target_level: Some(1),
        quantity: None,
        metal_cost: 60,
        crystal_cost: 15,
        deuterium_cost: 0,
        energy_required: 0,
        duration_seconds: 3600,
    };
    let concurrent_reader = database.clone();
    let concurrent_writer = database.clone();
    let (read_result, queue_result) = tokio::join!(
        concurrent_reader.gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id),
        concurrent_writer.gameplay_enqueue_building(&accrual_build)
    );
    read_result.unwrap().unwrap();
    queue_result.unwrap();
    let after_deduction = database
        .gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
        .await
        .unwrap()
        .unwrap();
    // An hour of base income came first.
    assert_eq!(after_deduction.metal, 970);
    assert_eq!(after_deduction.crystal, 1_000);
    let accrual_restart = db.database();
    let after_restart = accrual_restart
        .gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_restart.metal, 970);
    assert_eq!(after_restart.crystal, 1_000);
    client
        .execute(
            "DELETE FROM construction_queue WHERE planet_id = $1",
            &[&accrual_planet_id],
        )
        .await
        .unwrap();

    client
        .batch_execute(
            "INSERT INTO universes (id, name, speed, registration_open)
             VALUES (2, 'Parallel Universe', 1, FALSE);",
        )
        .await
        .expect("create a second universe");
    let parallel_user = client
        .query_one(
            "INSERT INTO users
                (username, email, password_hash, universe_id)
             VALUES ('Parallel', 'parallel@example.com', '!parallel!', 2)
             RETURNING id",
            &[],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO planets
                (user_id, universe_id, name, galaxy, system, position)
             VALUES ($1, 2, 'Parallel Prime', $2, $3, $4)",
            &[
                &parallel_user.get::<_, i32>("id"),
                &first_planet.galaxy,
                &first_planet.system,
                &first_planet.position,
            ],
        )
        .await
        .expect("same coordinate is valid in a different universe");

    let wrong_owner = building_input(&second.id, &first_planet.id);
    assert_eq!(
        database.gameplay_enqueue_building(&wrong_owner).await,
        Err(GameplayWriteError::NotFound)
    );
    let mut unaffordable = building_input(&first.id, &first_planet.id);
    unaffordable.metal_cost = i64::MAX;
    assert_eq!(
        database.gameplay_enqueue_building(&unaffordable).await,
        Err(GameplayWriteError::InsufficientResources)
    );

    let building = building_input(&first.id, &first_planet.id);
    database
        .gameplay_enqueue_building(&building)
        .await
        .expect("queue building");
    assert_eq!(
        database.gameplay_enqueue_building(&building).await,
        Err(GameplayWriteError::QueueBusy)
    );
    let research = GameplayQueueInput {
        user_id: first.id.clone(),
        planet_id: first_planet.id.clone(),
        item_type: "energy_technology".to_string(),
        target_level: Some(1),
        quantity: None,
        metal_cost: 0,
        crystal_cost: 800,
        deuterium_cost: 400,
        energy_required: 0,
        duration_seconds: 0,
    };
    database
        .gameplay_enqueue_research(&research)
        .await
        .expect("queue research");
    let ships = GameplayQueueInput {
        user_id: first.id.clone(),
        planet_id: first_planet.id.clone(),
        item_type: "small_cargo".to_string(),
        target_level: None,
        quantity: Some(2),
        metal_cost: 4_000,
        crystal_cost: 4_000,
        deuterium_cost: 0,
        energy_required: 0,
        duration_seconds: 0,
    };
    database
        .gameplay_enqueue_ships(&ships)
        .await
        .expect("queue ships");

    let processed = database
        .process_due_gameplay_queues(1)
        .await
        .expect("fair due processing");
    assert_eq!(processed.buildings, 1);
    assert_eq!(processed.research, 1);
    assert_eq!(processed.ships, 1);
    assert_eq!(processed.failed, 0);
    assert_eq!(processed.completions.len(), 3);
    assert!(processed.completions.iter().any(|completion| {
        completion.kind == GameplayCompletionKind::Building
            && completion.item_type == "metal_mine"
            && completion.target_level == Some(1)
    }));
    assert!(processed.completions.iter().any(|completion| {
        completion.kind == GameplayCompletionKind::Research
            && completion.item_type == "energy_technology"
            && completion.score_delta == 1
    }));
    assert!(processed.completions.iter().any(|completion| {
        completion.kind == GameplayCompletionKind::Shipyard
            && completion.item_type == "small_cargo"
            && completion.quantity == Some(2)
            && completion.score_delta == 8
    }));
    let initial_score = database
        .gameplay_score_for_user(&first.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(initial_score.total_score, 9);
    assert_eq!(initial_score.economy_score, 0);
    assert_eq!(initial_score.research_score, 1);
    assert_eq!(initial_score.military_score, 8);
    assert_eq!(
        database.process_due_gameplay_queues(10).await.unwrap(),
        Default::default(),
        "completed rows must be exactly-once"
    );

    let restarted = db.database();
    let persisted_planet = restarted
        .gameplay_planet_for_user(&first.id, &first_planet.id)
        .await
        .unwrap()
        .expect("persisted owned planet");
    assert_eq!(persisted_planet.buildings["metal_mine"], 1);
    assert_eq!(persisted_planet.ships["small_cargo"], 2);
    assert_eq!(
        restarted
            .gameplay_research_for_user(&first.id)
            .await
            .unwrap()
            .unwrap()
            .levels["energy_technology"],
        1
    );

    // Same-kind concurrent enqueues serialize on the owned planet and deduct
    // exactly once; one wins and the other observes the active queue.
    let second_building = building_input(&second.id, &second_planet.id);
    let (same_kind_a, same_kind_b) = tokio::join!(
        database.gameplay_enqueue_building(&second_building),
        database.gameplay_enqueue_building(&second_building)
    );
    assert!(matches!(
        (&same_kind_a, &same_kind_b),
        (Ok(_), Err(GameplayWriteError::QueueBusy)) | (Err(GameplayWriteError::QueueBusy), Ok(_))
    ));
    let second_after_race = database
        .gameplay_planet_for_user(&second.id, &second_planet.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second_after_race.metal, STARTING_METAL - 60);
    assert_eq!(second_after_race.crystal, STARTING_CRYSTAL - 15);

    // Different queue kinds still share the same resource lock. Two
    // individually affordable 100k orders cannot jointly overspend 125k.
    let third = database
        .register_account_with_starting_state(account_input("CommanderThree", "three@example.com"))
        .await
        .unwrap();
    let third_planet = database
        .gameplay_planets_for_user(&third.id)
        .await
        .unwrap()
        .remove(0);
    let mut expensive_building = building_input(&third.id, &third_planet.id);
    expensive_building.metal_cost = 100_000;
    expensive_building.crystal_cost = 0;
    let expensive_research = GameplayQueueInput {
        user_id: third.id.clone(),
        planet_id: third_planet.id.clone(),
        item_type: "energy_technology".to_string(),
        target_level: Some(1),
        quantity: None,
        metal_cost: 100_000,
        crystal_cost: 0,
        deuterium_cost: 0,
        energy_required: 0,
        duration_seconds: 0,
    };
    let (cross_kind_a, cross_kind_b) = tokio::join!(
        database.gameplay_enqueue_building(&expensive_building),
        database.gameplay_enqueue_research(&expensive_research)
    );
    assert!(matches!(
        (&cross_kind_a, &cross_kind_b),
        (Ok(_), Err(GameplayWriteError::InsufficientResources))
            | (Err(GameplayWriteError::InsufficientResources), Ok(_))
    ));
    assert_eq!(
        database
            .gameplay_planet_for_user(&third.id, &third_planet.id)
            .await
            .unwrap()
            .unwrap()
            .metal,
        STARTING_METAL - 100_000
    );

    let second_ships = GameplayQueueInput {
        user_id: second.id.clone(),
        planet_id: second_planet.id.clone(),
        item_type: "small_cargo".to_string(),
        target_level: None,
        quantity: Some(3),
        metal_cost: 0,
        crystal_cost: 0,
        deuterium_cost: 0,
        energy_required: 0,
        duration_seconds: 0,
    };
    database
        .gameplay_enqueue_ships(&second_ships)
        .await
        .unwrap();
    let worker_a = database.clone();
    let worker_b = database.clone();
    let (worker_a, worker_b) = tokio::join!(
        worker_a.process_due_gameplay_queues(10),
        worker_b.process_due_gameplay_queues(10)
    );
    let worker_a = worker_a.unwrap();
    let worker_b = worker_b.unwrap();
    assert_eq!(worker_a.failed + worker_b.failed, 0);
    assert_eq!(
        worker_a.buildings
            + worker_a.research
            + worker_a.ships
            + worker_b.buildings
            + worker_b.research
            + worker_b.ships,
        3,
        "two workers must collectively apply each due row once"
    );
    let second_completed = database
        .gameplay_planet_for_user(&second.id, &second_planet.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second_completed.buildings["metal_mine"], 1);
    assert_eq!(second_completed.ships["small_cargo"], 3);
    let third_completed = database
        .gameplay_planet_for_user(&third.id, &third_planet.id)
        .await
        .unwrap()
        .unwrap();
    let third_research = database
        .gameplay_research_for_user(&third.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        third_completed.buildings["metal_mine"] + third_research.levels["energy_technology"],
        1
    );

    // A poison overflow row is terminal-failed without aborting peer queue
    // completion in the same transaction/batch.
    client
        .execute(
            "UPDATE planets SET small_cargo = $2 WHERE id = $1",
            &[&first_planet.id.parse::<i32>().unwrap(), &i64::MAX],
        )
        .await
        .unwrap();
    let metal_before_overflow_rejection = restarted
        .gameplay_planet_for_user(&first.id, &first_planet.id)
        .await
        .unwrap()
        .unwrap()
        .metal;
    let overflow_request = GameplayQueueInput {
        user_id: first.id.clone(),
        planet_id: first_planet.id.clone(),
        item_type: "small_cargo".to_string(),
        target_level: None,
        quantity: Some(1),
        metal_cost: 100,
        crystal_cost: 0,
        deuterium_cost: 0,
        energy_required: 0,
        duration_seconds: 0,
    };
    assert!(matches!(
        restarted.gameplay_enqueue_ships(&overflow_request).await,
        Err(GameplayWriteError::Invalid(message)) if message.contains("overflow")
    ));
    assert_eq!(
        restarted
            .gameplay_planet_for_user(&first.id, &first_planet.id)
            .await
            .unwrap()
            .unwrap()
            .metal,
        metal_before_overflow_rejection,
        "overflow must be rejected before resource deduction"
    );
    client
        .execute(
            "INSERT INTO shipyard_queue
                (planet_id, location_type, unit_type, quantity, end_time,
                 metal_cost, crystal_cost, deuterium_cost, status)
             VALUES ($1, 'planet', 'small_cargo', 1, now() - interval '1 second',
                     0, 0, 0, 'queued')",
            &[&first_planet.id.parse::<i32>().unwrap()],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO research_queue
                (user_id, planet_id, research_type, level, end_time,
                 metal_cost, crystal_cost, deuterium_cost, status)
             VALUES ($1, $2, 'energy_technology', 2, now() - interval '1 second',
                     0, 0, 0, 'queued')",
            &[
                &first.id.parse::<i32>().unwrap(),
                &first_planet.id.parse::<i32>().unwrap(),
            ],
        )
        .await
        .unwrap();
    let poison = restarted.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(poison.ships, 0);
    assert_eq!(poison.research, 1);
    assert_eq!(poison.failed, 1);
    let overflow_row = client
        .query_one(
            "SELECT status FROM shipyard_queue
             WHERE status = 'failed' ORDER BY id DESC LIMIT 1",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(overflow_row.get::<_, String>("status"), "failed");
    assert_eq!(
        restarted
            .gameplay_planet_for_user(&first.id, &first_planet.id)
            .await
            .unwrap()
            .unwrap()
            .ships["small_cargo"],
        i64::MAX
    );
}

struct Player {
    user: String,
    planet: String,
    user_id: i32,
    planet_id: i32,
}

const RICH: i64 = 10_000_000;

/// A registered player with plenty of everything and no production.
async fn rich_player(db: &TestDatabase, client: &Client, name: &str) -> Player {
    let database = db.database();
    let account = database
        .register_account_with_starting_state(account_input(name, &format!("{name}@example.com")))
        .await
        .unwrap();
    let planet = database
        .gameplay_planets_for_user(&account.id)
        .await
        .unwrap()
        .remove(0);
    let planet_id = planet.id.parse::<i32>().unwrap();
    client
        .execute(
            "UPDATE planets SET metal = $2, crystal = $2, deuterium = $2 WHERE id = $1",
            &[&planet_id, &RICH],
        )
        .await
        .unwrap();
    Player {
        user_id: account.id.parse().unwrap(),
        user: account.id,
        planet: planet.id,
        planet_id,
    }
}

impl Player {
    async fn planet(&self, database: &Database) -> GameplayPlanetRow {
        database
            .gameplay_planet_for_user(&self.user, &self.planet)
            .await
            .unwrap()
            .unwrap()
    }

    /// An order at the prices of the rules table.
    fn units(&self, unit: Unit, quantity: i64, duration_seconds: i64) -> GameplayQueueInput {
        let cost = unit.spec().cost.times(quantity).unwrap();
        GameplayQueueInput {
            user_id: self.user.clone(),
            planet_id: self.planet.clone(),
            item_type: unit.key().to_string(),
            target_level: None,
            quantity: Some(quantity),
            metal_cost: cost.metal,
            crystal_cost: cost.crystal,
            deuterium_cost: cost.deuterium,
            energy_required: 0,
            duration_seconds,
        }
    }

    async fn order(
        &self,
        database: &Database,
        unit: Unit,
        quantity: i64,
        duration_seconds: i64,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        database
            .gameplay_enqueue_ships(&self.units(unit, quantity, duration_seconds))
            .await
    }

    /// The metal of a [`rich_player`] who bought only mines for 60 and rocket
    /// launchers: in stock, in finished goods, and paid for open orders.
    async fn metal_in_goods_and_orders(&self, client: &Client, database: &Database) -> i64 {
        let planet = self.planet(database).await;
        let open: i64 = client
            .query_one(
                "SELECT ((SELECT COALESCE(SUM(metal_cost), 0) FROM construction_queue
                          WHERE status IN ('queued', 'waiting') AND paid)
                       + (SELECT COALESCE(SUM(metal_cost / quantity
                                              * (quantity - delivered_quantity)), 0)
                          FROM shipyard_queue WHERE status IN ('queued', 'waiting')))::BIGINT",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        planet.metal
            + i64::from(planet.buildings["metal_mine"]) * 60
            + planet.defences["rocket_launcher"] * 2_000
            + open
    }

    async fn military_score(&self, database: &Database) -> i64 {
        let score = database
            .gameplay_score_for_user(&self.user)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            score.total_score,
            score.economy_score + score.research_score + score.military_score
        );
        score.military_score
    }
}

/// Runs both while the planet is locked, the second when the first waits for the
/// lock, and lets them go: they get the planet in this order. One that ends
/// earlier, as a worker does after two seconds, is not waited for.
async fn wait_in_turn<A: Send + 'static, B: Send + 'static>(
    client: &Client,
    holder: &mut Client,
    player: &Player,
    first: impl std::future::Future<Output = A> + Send + 'static,
    second: impl std::future::Future<Output = B> + Send + 'static,
) -> (A, B) {
    let waiting = "SELECT COUNT(*)::TEXT FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock'";
    let held = holder.transaction().await.unwrap();
    held.query(
        "SELECT id FROM planets WHERE id = $1 FOR UPDATE",
        &[&player.planet_id],
    )
    .await
    .unwrap();
    let first = tokio::spawn(first);
    while text(client, waiting).await != "1" && !first.is_finished() {}
    let second = tokio::spawn(second);
    while text(client, waiting).await != "2" && !first.is_finished() && !second.is_finished() {}
    held.commit().await.unwrap();
    (first.await.unwrap(), second.await.unwrap())
}

async fn text(client: &Client, sql: &str) -> String {
    client.query_one(sql, &[]).await.unwrap().get(0)
}

/// Moves an order back in time, as if `seconds` had passed.
async fn pass_time(client: &Client, table: &str, seconds: f64) {
    let next_unit = if table == "shipyard_queue" {
        ", next_unit_at = next_unit_at - $1 * INTERVAL '1 second'"
    } else {
        ""
    };
    client
        .execute(
            &format!(
                "UPDATE {table}
                 SET start_time = start_time - $1::DOUBLE PRECISION * INTERVAL '1 second',
                     end_time = end_time - $1 * INTERVAL '1 second'{next_unit}
                 WHERE status = 'queued'"
            ),
            &[&seconds],
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn gameplay_queue_deadline_tracks_each_kind_and_deferred_retries() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Deadline").await;
    let other = rich_player(&db, &client, "DeadlineTwo").await;
    assert_eq!(database.gameplay_queue_deadline().await.unwrap(), None);
    let start = std::time::Instant::now();
    player.build(&database, "metal_mine", 1, 40).await.unwrap();
    other.build(&database, "metal_mine", 1, 80).await.unwrap();
    player
        .order(&database, Unit::RocketLauncher, 2, 240)
        .await
        .unwrap();
    database
        .gameplay_enqueue_research(&player.building("energy_technology", 1, 160))
        .await
        .unwrap();
    let check = |delay: Option<std::time::Duration>, expected| {
        let seconds = delay.unwrap().as_secs() as i64;
        assert!(
            left_of(expected, start.elapsed()).contains(&seconds),
            "expected {expected}s less elapsed time, got {seconds}s"
        );
    };
    check(database.gameplay_queue_deadline().await.unwrap(), 40);
    // A retry can let a later order of the same kind finish first.
    client
        .execute(
            "UPDATE construction_queue SET next_attempt_at=now()+interval '200 seconds'
                    WHERE planet_id=$1",
            &[&player.planet_id],
        )
        .await
        .unwrap();
    check(database.gameplay_queue_deadline().await.unwrap(), 80);
    client
        .execute(
            "UPDATE construction_queue SET paused_at=now() WHERE planet_id=$1",
            &[&other.planet_id],
        )
        .await
        .unwrap();
    // Only the first unit is due at 120s. The whole batch takes 240s.
    check(database.gameplay_queue_deadline().await.unwrap(), 120);
    client
        .batch_execute("UPDATE shipyard_queue SET paused_at=now()")
        .await
        .unwrap();
    check(database.gameplay_queue_deadline().await.unwrap(), 160);
    client
        .batch_execute("UPDATE research_queue SET paused_at=now()")
        .await
        .unwrap();
    check(database.gameplay_queue_deadline().await.unwrap(), 200);
    client
        .batch_execute("UPDATE universes SET state='maintenance', maintenance_started_at=now()")
        .await
        .unwrap();
    assert_eq!(database.gameplay_queue_deadline().await.unwrap(), None);
}

#[tokio::test]
async fn gameplay_queue_deadline_keeps_regular_checks_for_recovery_and_overdue_orders() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "RecoveryClock").await;
    set_setting(&client, "buildings.max_queue_size", "3").await;
    player.build(&database, "metal_mine", 1, 600).await.unwrap();
    player.build(&database, "metal_mine", 2, 600).await.unwrap();
    let immediate = Some(std::time::Duration::ZERO);
    assert_eq!(database.gameplay_queue_deadline().await.unwrap(), immediate);
    client
        .batch_execute("UPDATE construction_queue SET paused_at=now() WHERE status='waiting'")
        .await
        .unwrap();
    assert!(
        database
            .gameplay_queue_deadline()
            .await
            .unwrap()
            .unwrap()
            .as_secs()
            > 0
    );
    for update in [
        "UPDATE construction_queue SET start_time=now()-interval '2 seconds',
         end_time=now()-interval '1 second' WHERE status='queued'",
        "UPDATE construction_queue SET status='processing',processing_started_at=now() WHERE status='queued'",
        "UPDATE construction_queue SET status='failed',refund_state='owed' WHERE status='processing'",
    ] {
        client.batch_execute(update).await.unwrap();
        assert_eq!(database.gameplay_queue_deadline().await.unwrap(), immediate);
    }
    client
        .batch_execute("UPDATE construction_queue SET refund_state='paid' WHERE status='failed'")
        .await
        .unwrap();
    assert_eq!(database.gameplay_queue_deadline().await.unwrap(), None);
}

#[tokio::test]
async fn precise_checks_are_opt_in_scoped_and_settle_each_order_once() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Precise").await;
    let world: i64 = client
        .query_one(
            "SELECT universe_id::BIGINT FROM planets WHERE id=$1",
            &[&player.planet_id],
        )
        .await
        .unwrap()
        .get(0);
    assert!(database.precise_queue_intervals().await.unwrap().is_empty());
    client.batch_execute("UPDATE config_parameters SET current_value='true' WHERE parameter_key='gameplay.precise_queue_timing'").await.unwrap();
    assert!(database
        .precise_queue_intervals()
        .await
        .unwrap()
        .contains(&(world, 25)));
    client.batch_execute("UPDATE config_parameters SET current_value='50' WHERE parameter_key='gameplay.queue_interval_ms'").await.unwrap();
    assert!(database
        .precise_queue_intervals()
        .await
        .unwrap()
        .contains(&(world, 50)));
    client.batch_execute("UPDATE universes SET game_settings = game_settings || jsonb_build_object('gameplay.precise_queue_timing', false)").await.unwrap();
    assert!(database.precise_queue_intervals().await.unwrap().is_empty());
    client.batch_execute("UPDATE config_parameters SET current_value='false' WHERE parameter_key='gameplay.precise_queue_timing';
                          UPDATE universes SET game_settings = game_settings || jsonb_build_object('gameplay.precise_queue_timing', 'true', 'gameplay.queue_interval_ms', 17)").await.unwrap();
    let intervals = database.precise_queue_intervals().await.unwrap();
    assert!(intervals.contains(&(world, 17)));
    let enabled: Vec<_> = intervals.into_iter().map(|(id, _)| id).collect();
    assert!(enabled.contains(&world));
    database
        .gameplay_enqueue_building(&building_input(&player.user, &player.planet))
        .await
        .unwrap();
    player
        .order(&database, Unit::RocketLauncher, 2, 0)
        .await
        .unwrap();
    for outside in [&[][..], &[world + 1][..]] {
        let result = database
            .process_precise_gameplay_queues(10, outside)
            .await
            .unwrap();
        assert_eq!((result.buildings, result.ships), (0, 0));
    }
    let result = database
        .process_precise_gameplay_queues(10, &enabled)
        .await
        .unwrap();
    assert_eq!((result.buildings, result.ships, result.failed), (1, 1, 0));
    assert!(database
        .process_due_gameplay_queues(10)
        .await
        .unwrap()
        .completions
        .is_empty());
}

/// Makes updates of one planet fail while `condition` holds, as an unforeseen
/// fault would.
async fn poison_planet(client: &Client, planet_id: i32, condition: &str) {
    client
        .batch_execute(&format!(
            "CREATE FUNCTION poison() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
                 RAISE EXCEPTION 'injected completion failure';
             END $$;
             CREATE TRIGGER poison BEFORE UPDATE ON planets FOR EACH ROW
             WHEN (NEW.id = {planet_id} AND ({condition}))
             EXECUTE FUNCTION poison();"
        ))
        .await
        .unwrap();
}

/// Runs passes without waiting for the pauses between tries.
async fn process_until_failed(database: &Database, client: &Client) -> usize {
    for pass in 1..20 {
        client
            .batch_execute("UPDATE construction_queue SET next_attempt_at = NULL")
            .await
            .unwrap();
        if database
            .process_due_gameplay_queues(10)
            .await
            .unwrap()
            .failed
            == 1
        {
            return pass;
        }
    }
    panic!("the poisoned order never failed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_poisoned_row_does_not_stop_the_others() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let victim = rich_player(&db, &client, "Poisoned").await;
    database
        .gameplay_enqueue_building(&building_input(&victim.user, &victim.planet))
        .await
        .unwrap();
    let mut healthy = Vec::new();
    for index in 0..5 {
        let player = rich_player(&db, &client, &format!("Healthy{index}")).await;
        database
            .gameplay_enqueue_building(&building_input(&player.user, &player.planet))
            .await
            .unwrap();
        player
            .order(&database, Unit::RocketLauncher, 2, 0)
            .await
            .unwrap();
        healthy.push(player);
    }
    poison_planet(
        &client,
        victim.planet_id,
        "NEW.metal_mine IS DISTINCT FROM OLD.metal_mine",
    )
    .await;

    // The poisoned order is the oldest, and there is room for one per pass
    // more than the healthy ones need.
    let result = database.process_due_gameplay_queues(6).await.unwrap();
    assert_eq!((result.buildings, result.ships, result.failed), (5, 5, 0));
    for player in &healthy {
        let planet = player.planet(&database).await;
        assert_eq!(planet.buildings["metal_mine"], 1);
        assert_eq!(planet.defences["rocket_launcher"], 2);
    }
    // It is not tried again at once, so it cannot fill later passes either.
    assert_eq!(
        database.process_due_gameplay_queues(1).await.unwrap(),
        Default::default()
    );
    let attempts = "SELECT attempts::TEXT FROM construction_queue WHERE status = 'queued'";
    assert_eq!(text(&client, attempts).await, "1");

    process_until_failed(&database, &client).await;
    let planet = victim.planet(&database).await;
    assert_eq!(planet.buildings["metal_mine"], 0);
    assert_eq!((planet.metal, planet.crystal), (RICH, RICH), "refunded");
    let failed = database.gameplay_failed_orders(10).await.unwrap();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].user_id, victim.user);
    assert_eq!(failed[0].item_type, "metal_mine");
    assert!(failed[0].refunded);
    assert_eq!((failed[0].metal, failed[0].crystal), (60, 15));
    assert!(
        failed[0].reason.contains("injected completion failure"),
        "{}",
        failed[0].reason
    );
    let notice = format!(
        "SELECT kind.type_name FROM notifications n
         JOIN notification_types kind ON kind.id = n.notification_type_id
         WHERE n.user_id = {}",
        victim.user_id
    );
    assert_eq!(text(&client, &notice).await, "order_failed");
    // The queue is free again.
    database
        .gameplay_enqueue_building(&building_input(&victim.user, &victim.planet))
        .await
        .unwrap();
}

thread_local! {
    static LOGGED: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Keeps what each thread logs, for the test that runs on it.
struct Logged;

impl std::io::Write for Logged {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOGGED.with_borrow_mut(|logged| logged.extend_from_slice(bytes));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// One thread, so that the log of this test alone is read.
#[tokio::test]
async fn a_fault_while_settling_is_logged_and_shown_and_loses_nothing() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Delayed").await;
    let order = player.build(&database, "metal_mine", 1, 0).await.unwrap();
    let next = player.build(&database, "solar_plant", 1, 0).await.unwrap();
    assert_eq!(next.status, "waiting");
    poison_planet(
        &client,
        player.planet_id,
        "NEW.metal_mine IS DISTINCT FROM OLD.metal_mine",
    )
    .await;

    // For all threads: a subscriber of one thread can miss a line that another
    // thread reached first without one.
    tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(|| Logged)
        .init();
    let pass = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(pass, Default::default(), "neither completed nor given up");
    let log = String::from_utf8(LOGGED.take()).unwrap();
    let line = log
        .lines()
        .find(|line| line.contains("an order could not be completed"))
        .expect("a line for the fault");
    assert!(line.contains("ERROR"), "{line}");
    assert!(line.contains(&format!("order_id={}", order.id)), "{line}");
    assert!(line.contains("injected completion failure"), "{line}");

    let delayed = database.delayed_orders_of(None, 10).await.unwrap();
    assert_eq!(delayed.len(), 1, "{delayed:?}");
    assert_eq!((&delayed[0].id, delayed[0].attempts), (&order.id, 1));
    assert!(delayed[0].reason.contains("injected completion failure"));
    assert!(delayed[0].next_attempt_at_unix.is_some());
    let elsewhere = database.delayed_orders_of(Some(&[-1]), 10).await.unwrap();
    assert!(elsewhere.is_empty());

    client
        .batch_execute(
            "DROP TRIGGER poison ON planets;
             UPDATE construction_queue SET next_attempt_at = now() WHERE attempts > 0",
        )
        .await
        .unwrap();
    let pass = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((pass.buildings, pass.failed), (2, 0), "the next one too");
    let planet = player.planet(&database).await;
    assert_eq!(planet.buildings["metal_mine"], 1);
    assert_eq!(planet.buildings["solar_plant"], 1);
    let costs = "SELECT SUM(metal_cost)::BIGINT::TEXT FROM construction_queue";
    let costs: i64 = text(&client, costs).await.parse().unwrap();
    assert_eq!(planet.metal, RICH - costs, "each paid once");
    assert!(database
        .delayed_orders_of(None, 10)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refund_that_cannot_be_paid_is_owed_and_paid_once_later() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let victim = rich_player(&db, &client, "Frozen").await;
    let other = rich_player(&db, &client, "Other").await;
    for player in [&victim, &other] {
        database
            .gameplay_enqueue_building(&building_input(&player.user, &player.planet))
            .await
            .unwrap();
    }
    poison_planet(&client, victim.planet_id, "TRUE").await;
    let first = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((first.buildings, first.failed), (1, 0));
    process_until_failed(&database, &client).await;
    let failed = database.gameplay_failed_orders(10).await.unwrap();
    assert!(!failed[0].refunded, "the debt is visible");
    assert_eq!(failed[0].metal, 60);

    client
        .batch_execute("DROP TRIGGER poison ON planets")
        .await
        .unwrap();
    for _ in 0..3 {
        client
            .batch_execute("UPDATE construction_queue SET next_attempt_at = NULL")
            .await
            .unwrap();
        let other_worker = db.database();
        let (left, right) = tokio::join!(
            database.process_due_gameplay_queues(10),
            other_worker.process_due_gameplay_queues(10)
        );
        left.unwrap();
        right.unwrap();
    }
    let planet = victim.planet(&database).await;
    assert_eq!((planet.metal, planet.crystal), (RICH, RICH));
    assert!(database.gameplay_failed_orders(10).await.unwrap()[0].refunded);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_planet_delays_only_its_own_orders() {
    let db = TestDatabase::create().await;
    let mut client = db.client().await;
    let database = db.database();
    let locked = rich_player(&db, &client, "Locked").await;
    let free = rich_player(&db, &client, "Free").await;
    for player in [&locked, &free] {
        player
            .order(&database, Unit::RocketLauncher, 1, 0)
            .await
            .unwrap();
    }
    let transaction = client.transaction().await.unwrap();
    transaction
        .execute(
            "SELECT 1 FROM planets WHERE id = $1 FOR UPDATE",
            &[&locked.planet_id],
        )
        .await
        .unwrap();
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((result.ships, result.failed), (1, 0));
    transaction.rollback().await.unwrap();
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(result.ships, 1);
    assert_eq!(
        text(&client, "SELECT SUM(attempts)::TEXT FROM shipyard_queue").await,
        "0"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn defences_and_missiles_are_built_within_their_limits() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Defender").await;

    player
        .order(&database, Unit::RocketLauncher, 3, 0)
        .await
        .unwrap();
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(result.completions[0].item_type, "rocket_launcher");
    assert_eq!(result.completions[0].score_delta, 6);
    let planet = player.planet(&database).await;
    assert_eq!(planet.defences["rocket_launcher"], 3);
    assert_eq!(planet.metal, RICH - 6_000);
    // Facts only: the reader's language is known when the notice is read (NOT-008).
    assert_eq!(
        text(
            &client,
            "SELECT concat(title IS NULL, message IS NULL) FROM notifications"
        )
        .await,
        "tt"
    );
    let facts = "SELECT concat_ws(' ', notice.metadata ->> 'event', notice.metadata ->> 'item',
                       notice.metadata ->> 'quantity',
                       notice.metadata -> 'target' = jsonb_build_object('kind', 'planet',
                           'galaxy', planet.galaxy, 'system', planet.system,
                           'position', planet.position),
                       (notice.metadata ->> 'planetId')::INTEGER = planet.id)
                 FROM notifications AS notice JOIN planets AS planet USING (user_id)";
    assert_eq!(
        text(&client, facts).await,
        "shipyard_complete rocket_launcher 3 t t"
    );

    // One dome: the second is refused while the first is queued, and after.
    let refused = |result: Result<GameplayQueueRow, GameplayWriteError>| {
        assert!(
            matches!(result, Err(GameplayWriteError::Invalid(_))),
            "{result:?}"
        );
    };
    refused(player.order(&database, Unit::SmallShieldDome, 2, 0).await);
    let second = db.database();
    let (left, right) = tokio::join!(
        player.order(&database, Unit::SmallShieldDome, 1, 0),
        player.order(&second, Unit::SmallShieldDome, 1, 0)
    );
    assert_eq!(i32::from(left.is_ok()) + i32::from(right.is_ok()), 1);
    refused(player.order(&database, Unit::SmallShieldDome, 1, 0).await);
    database.process_due_gameplay_queues(10).await.unwrap();
    refused(player.order(&database, Unit::SmallShieldDome, 1, 0).await);
    player
        .order(&database, Unit::LargeShieldDome, 1, 0)
        .await
        .unwrap();

    // Missiles share ten silo slots a level, queued ones included.
    let abm = Unit::AntiBallisticMissile;
    let ipm = Unit::InterplanetaryMissile;
    refused(player.order(&database, abm, 1, 0).await);
    client
        .batch_execute("UPDATE planets SET missile_silo = 1")
        .await
        .unwrap();
    let before = player.planet(&database).await.metal;
    player.order(&database, ipm, 3, 0).await.unwrap();
    refused(player.order(&database, abm, 5, 0).await);
    player.order(&database, abm, 4, 0).await.unwrap();
    refused(player.order(&database, abm, 1, 0).await);
    database.process_due_gameplay_queues(10).await.unwrap();
    let planet = player.planet(&database).await;
    assert_eq!(planet.defences["small_shield_dome"], 1);
    assert_eq!(planet.defences["large_shield_dome"], 1);
    assert_eq!(planet.missiles["interplanetary_missile"], 3);
    assert_eq!(planet.missiles["anti_ballistic_missile"], 4);
    assert_eq!(planet.metal, before - 3 * 12_500 - 4 * 8_000);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn units_arrive_one_by_one_and_a_cancel_refunds_the_rest() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Builder").await;
    // Solar satellites cost 2,500 each, so points do not divide evenly.
    let order = player
        .order(&database, Unit::SolarSatellite, 10, 1_000)
        .await
        .unwrap();
    let waiting = player
        .order(&database, Unit::LightLaser, 4, 400)
        .await
        .unwrap();
    assert_eq!(
        (order.status.as_str(), order.finishes_in_seconds),
        ("queued", 1_000)
    );
    assert_eq!(waiting.status, "waiting");
    // Its own 400 seconds after what was left of the first when it was given.
    let left = "SELECT CEIL(400 + EXTRACT(EPOCH FROM active.end_time - next.start_time))::TEXT
                FROM shipyard_queue active, shipyard_queue next
                WHERE active.status = 'queued' AND next.status = 'waiting'";
    assert_eq!(
        waiting.finishes_in_seconds.to_string(),
        text(&client, left).await
    );

    pass_time(&client, "shipyard_queue", 350.0).await;
    let partial = database.process_due_gameplay_queues(10).await.unwrap();
    assert!(partial.completions.is_empty(), "the order is not finished");
    assert_eq!(player.planet(&database).await.ships["solar_satellite"], 3);
    assert_eq!(player.military_score(&database).await, 7);
    database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(player.planet(&database).await.ships["solar_satellite"], 3);

    // Two more are finished when the player cancels, but no pass has run.
    pass_time(&client, "shipyard_queue", 200.0).await;
    let cancelled = database
        .gameplay_cancel_order(
            GameplayCompletionKind::Shipyard,
            &player.user,
            Some(&player.planet),
            &order.id,
        )
        .await
        .unwrap();
    assert_eq!(cancelled.delivered, Some(5));
    assert_eq!(
        (cancelled.metal, cancelled.crystal, cancelled.deuterium),
        (0, 5 * 2_000, 5 * 500)
    );
    let planet = player.planet(&database).await;
    assert_eq!(planet.ships["solar_satellite"], 5);
    assert_eq!(planet.deuterium, RICH - 5 * 500);
    assert_eq!(player.military_score(&database).await, 12);

    // The waiting order starts now, with its full time.
    let full = "SELECT (end_time - start_time = INTERVAL '400 seconds')::TEXT
                FROM shipyard_queue WHERE status = 'queued'";
    assert_eq!(text(&client, full).await, "true");
    let left = "SELECT CEIL(EXTRACT(EPOCH FROM end_time - clock_timestamp()::TIMESTAMP))::TEXT
                FROM shipyard_queue WHERE status = 'queued'";
    let before: i64 = text(&client, left).await.parse().unwrap();
    let queue = database
        .gameplay_shipyard_queue_for_user(&player.user)
        .await
        .unwrap();
    let after: i64 = text(&client, left).await.parse().unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].id, waiting.id);
    assert_eq!(queue[0].status, "queued");
    assert!((after..=before).contains(&queue[0].finishes_in_seconds));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shipyard_limit_large_orders_quote_debit_and_deliver_without_truncation() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Industrial").await;
    let amount = 100_000_000_i64;
    client
        .execute(
            "UPDATE planets SET metal=$2, shipyard=15, nanite_factory=12 WHERE id=$1",
            &[&player.planet_id, &(amount * 2_000 + 5_000)],
        )
        .await
        .unwrap();
    let context = || async {
        database
            .gameplay_order_context(&player.user, &player.planet)
            .await
            .unwrap()
            .unwrap()
    };
    let unit = Unit::RocketLauncher;
    let quote = |state: &platform_db::GameplayOrderContext, count| {
        platform_db::quotes::unit_quote(&player.user, state, unit, count)
    };
    let default = context().await;
    assert!(quote(&default, 10_000_000).is_ok());
    assert!(quote(&default, 10_000_001).is_err());
    set_setting(&client, "ships.max_units_per_order", "100000000").await;
    let maximum = context().await;
    assert!(quote(&maximum, amount + 1).is_err());
    let input = quote(&maximum, amount).unwrap();
    assert_eq!(input.metal_cost, 200_000_000_000);
    assert_eq!(input.duration_seconds, amount);
    database.gameplay_enqueue_ships(&input).await.unwrap();
    let queue = database
        .gameplay_shipyard_queue_for_user(&player.user)
        .await
        .unwrap();
    assert!(matches!(queue[0].next_unit_in_seconds, Some(0 | 1)));
    assert!(queue[0].finishes_in_seconds > amount - 60);
    assert_eq!(player.planet(&database).await.metal, 5000);
    pass_time(&client, "shipyard_queue", amount as f64 + 1.0).await;
    database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(
        player.planet(&database).await.defences["rocket_launcher"],
        amount
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_orders_are_limited_and_follow_without_a_gap() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Planner").await;
    // The answers count from the moment they are given, while the first order
    // is already running. Everything is therefore measured with the clock of
    // the database, from the end of the running order, in microseconds.
    const RUNNING_ENDS: &str = "SELECT (EXTRACT(EPOCH FROM end_time) * 1000000)::BIGINT
         FROM shipyard_queue WHERE status = 'queued'";
    const CLOCK: &str = "SELECT (EXTRACT(EPOCH FROM clock_timestamp()::TIMESTAMP)
         * 1000000)::BIGINT";
    let micros = |query: &'static str| {
        let client = &client;
        async move { client.query_one(query, &[]).await.unwrap().get::<_, i64>(0) }
    };
    for _ in 0..10 {
        player
            .order(&database, Unit::RocketLauncher, 1, 100)
            .await
            .unwrap();
    }
    let first_ends = micros(RUNNING_ENDS).await;
    let asked = micros(CLOCK).await;
    let last = player
        .order(&database, Unit::RocketLauncher, 1, 100)
        .await
        .unwrap();
    let answered = micros(CLOCK).await;
    let whole_seconds_from = |now: i64| (first_ends + 1_000_000_000 - now + 999_999) / 1_000_000;
    let possible = whole_seconds_from(answered)..=whole_seconds_from(asked);
    assert!(
        possible.contains(&last.finishes_in_seconds),
        "{} is not in {possible:?}",
        last.finishes_in_seconds
    );
    // One reading has one clock: each order ends 100 seconds after the one
    // before it, without a gap.
    let queue = database
        .gameplay_shipyard_queue_for_user(&player.user)
        .await
        .unwrap();
    assert_eq!(queue.len(), 11);
    for (place, order) in (0..).zip(&queue) {
        assert_eq!(
            order.finishes_in_seconds,
            queue[0].finishes_in_seconds + 100 * place
        );
    }
    let before = player.planet(&database).await.metal;
    assert!(matches!(
        player.order(&database, Unit::RocketLauncher, 1, 100).await,
        Err(GameplayWriteError::Conflict(_))
    ));
    assert!(matches!(
        player
            .order(&database, Unit::RocketLauncher, 10_000_001, 1)
            .await,
        Err(GameplayWriteError::Invalid(_))
    ));
    // Both limits are settings.
    set_setting(&client, "ships.max_waiting_orders", "11").await;
    set_setting(&client, "ships.max_units_per_order", "2").await;
    assert!(matches!(
        player.order(&database, Unit::RocketLauncher, 3, 100).await,
        Err(GameplayWriteError::Invalid(_))
    ));
    assert_eq!(player.planet(&database).await.metal, before);
    let extra = player
        .order(&database, Unit::RocketLauncher, 2, 100)
        .await
        .unwrap();
    database
        .gameplay_cancel_order(
            GameplayCompletionKind::Shipyard,
            &player.user,
            None,
            &extra.id,
        )
        .await
        .unwrap();
    assert_eq!(player.planet(&database).await.metal, before);

    // A cancelled waiting order gives everything back and leaves no hole.
    let cancelled = database
        .gameplay_cancel_order(
            GameplayCompletionKind::Shipyard,
            &player.user,
            None,
            &last.id,
        )
        .await
        .unwrap();
    assert_eq!((cancelled.metal, cancelled.delivered), (2_000, Some(0)));

    // After 350 seconds of downtime three orders are done and the fourth is
    // half built.
    pass_time(&client, "shipyard_queue", 350.0).await;
    let result = database.process_due_gameplay_queues(20).await.unwrap();
    assert_eq!(result.ships, 3);
    assert_eq!(
        player.planet(&database).await.defences["rocket_launcher"],
        3
    );
    let queue = database
        .gameplay_shipyard_queue_for_user(&player.user)
        .await
        .unwrap();
    assert_eq!(queue.len(), 7);
    // The fourth runs since the moment the third was over.
    assert_eq!(
        micros(RUNNING_ENDS).await,
        first_ends + (300 - 350) * 1_000_000
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_cancels_refund_once() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let player = rich_player(&db, &client, "Clicker").await;
    let stranger = rich_player(&db, &client, "Stranger").await;
    let database = db.database();
    // Every cancel has its own pool, and therefore its own connection.
    let pools = (0..6).map(|_| db.database()).collect::<Vec<_>>();
    let research = GameplayQueueInput {
        item_type: "energy_technology".to_string(),
        crystal_cost: 800,
        deuterium_cost: 400,
        metal_cost: 0,
        duration_seconds: 1_000,
        ..building_input(&player.user, &player.planet)
    };
    let mut building = building_input(&player.user, &player.planet);
    building.duration_seconds = 1_000;
    for _ in 0..5 {
        let orders = [
            (
                GameplayCompletionKind::Building,
                database.gameplay_enqueue_building(&building).await.unwrap(),
            ),
            (
                GameplayCompletionKind::Research,
                database.gameplay_enqueue_research(&research).await.unwrap(),
            ),
            (
                GameplayCompletionKind::Shipyard,
                player
                    .order(&database, Unit::HeavyLaser, 5, 1_000)
                    .await
                    .unwrap(),
            ),
        ];
        for (kind, order) in orders {
            assert_eq!(
                database
                    .gameplay_cancel_order(kind, &stranger.user, None, &order.id)
                    .await,
                Err(GameplayWriteError::NotFound)
            );
            assert_eq!(
                database
                    .gameplay_cancel_order(kind, &player.user, Some(&stranger.planet), &order.id)
                    .await,
                Err(GameplayWriteError::NotFound)
            );
            let mut cancels = tokio::task::JoinSet::new();
            for pool in &pools {
                let (pool, user, id) = (pool.clone(), player.user.clone(), order.id.clone());
                cancels
                    .spawn(async move { pool.gameplay_cancel_order(kind, &user, None, &id).await });
            }
            let mut won = 0;
            while let Some(result) = cancels.join_next().await {
                match result.unwrap() {
                    Ok(_) => won += 1,
                    Err(GameplayWriteError::Conflict(_)) => {}
                    Err(other) => panic!("{other:?}"),
                }
            }
            assert_eq!(won, 1, "{kind:?}");
        }
        let planet = player.planet(&database).await;
        assert_eq!(
            (planet.metal, planet.crystal, planet.deuterium),
            (RICH, RICH, RICH)
        );
    }
}

/// An order ends while it is cancelled. Either side may win, but the player
/// gets the goods or the money for each unit, never both and never neither.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_racing_a_completion_never_pays_twice() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let player = rich_player(&db, &client, "Racer").await;
    let database = db.database();
    let cancelling = db.database();
    let workers = [db.database(), db.database()];
    let (mut completed, mut cancelled) = (0, 0);
    for round in 0..60_i32 {
        let units = round % 2 == 0;
        let (kind, table, order) = if units {
            (
                GameplayCompletionKind::Shipyard,
                "shipyard_queue",
                player.order(&database, Unit::RocketLauncher, 4, 1).await,
            )
        } else {
            let mut input = building_input(&player.user, &player.planet);
            input.target_level = Some(player.planet(&database).await.buildings["metal_mine"] + 1);
            input.duration_seconds = 1;
            (
                GameplayCompletionKind::Building,
                "construction_queue",
                database.gameplay_enqueue_building(&input).await,
            )
        };
        let order = order.unwrap();
        client
            .batch_execute("UPDATE planets SET solar_plant = 0, metal_production_remainder = 0")
            .await
            .unwrap();
        // The order ends in 100 ms. The cancel is sent between 20 and 140 ms from
        // now while two workers look for due orders without a pause.
        client
            .execute(
                &format!(
                    "UPDATE {table}
                     SET end_time = clock_timestamp() + INTERVAL '100 milliseconds',
                         start_time = clock_timestamp() - INTERVAL '900 milliseconds'
                     WHERE status = 'queued'"
                ),
                &[],
            )
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let work = |worker: Database| async move {
            while started.elapsed() < std::time::Duration::from_millis(180) {
                worker.process_due_gameplay_queues(10).await.unwrap();
            }
        };
        let (result, (), ()) = tokio::join!(
            async {
                let delay = 20 + (round as u64 * 7) % 121;
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                cancelling
                    .gameplay_cancel_order(kind, &player.user, None, &order.id)
                    .await
            },
            work(workers[0].clone()),
            work(workers[1].clone()),
        );
        // On a busy machine the last pass of the workers can begin before the
        // order ends. The cancel is refused then, and the order is still open
        // with its cost in it: nothing is lost, and the next pass delivers it.
        assert_eq!(
            player.metal_in_goods_and_orders(&client, &database).await,
            RICH,
            "round {round}"
        );
        let ending = match result {
            Ok(_) => {
                cancelled += 1;
                "cancelled"
            }
            Err(GameplayWriteError::Conflict(_)) => {
                completed += 1;
                database.process_due_gameplay_queues(10).await.unwrap();
                "completed"
            }
            Err(other) => panic!("{other:?}"),
        };
        let status = format!("SELECT status::TEXT FROM {table} WHERE id = {}", order.id);
        assert_eq!(text(&client, &status).await, ending, "round {round}");
        let planet = player.planet(&database).await;
        let spent = i64::from(planet.buildings["metal_mine"]) * 60
            + planet.defences["rocket_launcher"] * 2_000;
        assert_eq!(planet.metal + spent, RICH, "round {round}");
        assert_eq!(
            player.military_score(&database).await,
            planet.defences["rocket_launcher"] * 2
        );
    }
    // How often each side wins depends on the machine. That both can win is
    // asserted by the next test, which decides the order of events itself.
    println!("completed {completed}, cancelled {cancelled}");
}

/// The same in each order of events, held by locks: the cancel and the worker
/// both wait for the planet, and the order is over, or not, when they get it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_and_a_completion_that_wait_for_the_planet_agree() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let mut holder = db.client().await;
    let player = rich_player(&db, &client, "Waiter").await;
    let database = db.database();
    let worker = db.database();
    let waiting = "SELECT COUNT(*)::TEXT FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock'";
    for (units, cancel_first, is_over) in [
        (false, true, true),
        (false, true, false),
        (false, false, true),
        (false, false, false),
        (true, true, true),
        (true, true, false),
        (true, false, true),
        (true, false, false),
    ] {
        let case = format!("units {units}, cancel first {cancel_first}, over {is_over}");
        let mine = player.planet(&database).await.buildings["metal_mine"];
        let (kind, table, order) = if units {
            let order = player.order(&database, Unit::RocketLauncher, 4, 0).await;
            (GameplayCompletionKind::Shipyard, "shipyard_queue", order)
        } else {
            let order = player.build(&database, "metal_mine", mine + 1, 0).await;
            (
                GameplayCompletionKind::Building,
                "construction_queue",
                order,
            )
        };
        let order = order.unwrap();

        let held = holder.transaction().await.unwrap();
        held.query(
            "SELECT id FROM planets WHERE id = $1 FOR UPDATE",
            &[&player.planet_id],
        )
        .await
        .unwrap();
        let cancel = || {
            let (pool, user, id) = (database.clone(), player.user.clone(), order.id.clone());
            tokio::spawn(async move { pool.gameplay_cancel_order(kind, &user, None, &id).await })
        };
        let work = || {
            let worker = worker.clone();
            tokio::spawn(async move { worker.process_due_gameplay_queues(10).await.map(|_| ()) })
        };
        // The first stands at the lock before the second is sent. A worker
        // gives up after two seconds, which must not change anything.
        let (cancelling, working) = if cancel_first {
            let cancelling = cancel();
            while text(&client, waiting).await != "1" {
                assert!(!cancelling.is_finished(), "{case}");
            }
            let working = work();
            while text(&client, waiting).await != "2" && !working.is_finished() {}
            (cancelling, working)
        } else {
            let working = work();
            while text(&client, waiting).await != "1" && !working.is_finished() {}
            let cancelling = cancel();
            while text(&client, waiting).await != "2" && !working.is_finished() {
                assert!(!cancelling.is_finished(), "{case}");
            }
            (cancelling, working)
        };
        if !is_over {
            // The end moves while they wait.
            held.batch_execute(&format!(
                "UPDATE {table} SET start_time = clock_timestamp(),
                                    end_time = clock_timestamp() + INTERVAL '1 hour'
                 WHERE id = {}",
                order.id
            ))
            .await
            .unwrap();
        }
        held.commit().await.unwrap();
        let result = cancelling.await.unwrap();
        working.await.unwrap().unwrap();
        assert_eq!(
            player.metal_in_goods_and_orders(&client, &database).await,
            RICH,
            "{case}"
        );
        database.process_due_gameplay_queues(10).await.unwrap();

        let refund = match result {
            Ok(cancelled) => Some(cancelled.metal),
            Err(GameplayWriteError::Conflict(_)) => None,
            Err(other) => panic!("{case}: {other:?}"),
        };
        let price = if units { 8_000 } else { 60 };
        assert_eq!(refund, (!is_over).then_some(price), "{case}");
        let status = format!("SELECT status::TEXT FROM {table} WHERE id = {}", order.id);
        assert_eq!(
            text(&client, &status).await,
            if is_over { "completed" } else { "cancelled" },
            "{case}"
        );
        let planet = player.planet(&database).await;
        let built = i32::from(is_over && !units);
        assert_eq!(planet.buildings["metal_mine"], mine + built, "{case}");
        assert_eq!(
            planet.metal
                + i64::from(planet.buildings["metal_mine"]) * 60
                + planet.defences["rocket_launcher"] * 2_000,
            RICH,
            "{case}"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_shipyard_yields_to_units_until_the_last_batch_finishes() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Shipwright").await;
    let mine = player
        .build(&database, "metal_mine", 1, 1000)
        .await
        .unwrap();
    let yard = player.build(&database, "shipyard", 1, 1000).await.unwrap();
    assert_eq!(yard.status, "waiting");
    let units = player
        .order(&database, Unit::RocketLauncher, 1, 1000)
        .await
        .unwrap();
    player
        .order(&database, Unit::SmallCargo, 1, 1000)
        .await
        .unwrap();
    database
        .gameplay_cancel_order(
            GameplayCompletionKind::Building,
            &player.user,
            None,
            &mine.id,
        )
        .await
        .unwrap();
    let queue = database
        .planet_build_queue_with_estimates(&player.user, &player.planet)
        .await
        .unwrap()
        .unwrap();
    let estimate = queue[0].estimate.as_ref().unwrap();
    assert!((1970..=2000).contains(&estimate.starts_in_seconds.unwrap()));
    assert_eq!(
        estimate.finishes_in_seconds,
        Some(queue[0].order.finishes_in_seconds)
    );
    assert_eq!(
        queue[0].order.finishes_in_seconds - estimate.starts_in_seconds.unwrap(),
        1000
    );
    let inspect =
        "SELECT status || ':' || paid::text FROM construction_queue WHERE building_type='shipyard'";
    assert_eq!(text(&client, inspect).await, "waiting:false");
    database
        .gameplay_cancel_order(
            GameplayCompletionKind::Shipyard,
            &player.user,
            None,
            &units.id,
        )
        .await
        .unwrap();
    assert_eq!(text(&client, inspect).await, "waiting:false");
    pass_time(&client, "shipyard_queue", 1001.0).await;
    database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(text(&client, inspect).await, "queued:true");
    assert!(matches!(
        player.order(&database, Unit::SmallCargo, 1, 1000).await,
        Err(GameplayWriteError::Conflict(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_facility_in_use_cannot_be_upgraded() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Architect").await;
    let upgrade = |item: &str| GameplayQueueInput {
        item_type: item.to_string(),
        duration_seconds: 1_000,
        ..building_input(&player.user, &player.planet)
    };
    let conflict = |result: Result<GameplayQueueRow, GameplayWriteError>| {
        assert!(
            matches!(result, Err(GameplayWriteError::Conflict(_))),
            "{result:?}"
        );
    };
    let research = upgrade("energy_technology");
    let units = player
        .order(&database, Unit::RocketLauncher, 1, 1_000)
        .await
        .unwrap();
    database.gameplay_enqueue_research(&research).await.unwrap();
    let controls = database
        .gameplay_building_controls(&player.user, &player.planet, None)
        .await
        .unwrap();
    assert!(controls.upgrade_busy(Building::ResearchLab));
    assert!(controls.upgrade_busy(Building::Shipyard));
    assert!(!controls.upgrade_busy(Building::MetalMine));
    conflict(
        database
            .gameplay_enqueue_building(&upgrade("shipyard"))
            .await,
    );
    conflict(
        database
            .gameplay_enqueue_building(&upgrade("research_lab"))
            .await,
    );

    database
        .gameplay_cancel_order(
            GameplayCompletionKind::Shipyard,
            &player.user,
            None,
            &units.id,
        )
        .await
        .unwrap();
    let controls = database
        .gameplay_building_controls(&player.user, &player.planet, None)
        .await
        .unwrap();
    assert!(controls.demolition_busy());
    assert!(controls.upgrade_busy(Building::ResearchLab));
    assert!(!controls.upgrade_busy(Building::Shipyard));
    database
        .gameplay_enqueue_building(&upgrade("shipyard"))
        .await
        .unwrap();
    conflict(
        player
            .order(&database, Unit::RocketLauncher, 1, 1_000)
            .await,
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn destroyed_units_take_back_the_points_they_gave() {
    let db = TestDatabase::create().await;
    let mut client = pooled_client(&db).await;
    let database = db.database();
    let player = rich_player(&db, &client, "Loser").await;
    for _ in 0..3 {
        player
            .order(&database, Unit::SolarSatellite, 1, 0)
            .await
            .unwrap();
    }
    player
        .order(&database, Unit::RocketLauncher, 5, 0)
        .await
        .unwrap();
    database.process_due_gameplay_queues(10).await.unwrap();
    // 3 * 2,500 + 5 * 2,000 = 17,500 resources.
    assert_eq!(player.military_score(&database).await, 17);

    let transaction = client.transaction().await.unwrap();
    let change = lower_score_for_units(
        &transaction,
        player.user_id,
        &[(Unit::SolarSatellite, 3), (Unit::RocketLauncher, 4)],
    )
    .await
    .unwrap();
    transaction.commit().await.unwrap();
    assert_eq!(change, -15);
    assert_eq!(player.military_score(&database).await, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_planet_gets_the_saved_starting_stock() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let register = |name: &'static str| {
        let database = database.clone();
        async move {
            let account = database
                .register_account_with_starting_state(account_input(
                    name,
                    &format!("{name}@example.com"),
                ))
                .await?;
            let planet = database
                .gameplay_planets_for_user(&account.id)
                .await
                .unwrap()
                .remove(0);
            Ok::<_, platform_db::AccountCreateError>((
                planet.metal,
                planet.crystal,
                planet.deuterium,
            ))
        }
    };
    assert_eq!(register("Default").await.unwrap(), (500, 500, 0));
    set_starting_stock(&client, 1_234, 77, 8).await;
    assert_eq!(register("Changed").await.unwrap(), (1_234, 77, 8));
    client
        .batch_execute(
            "UPDATE config_parameters SET current_value = 'plenty'
             WHERE parameter_key = 'resources.starting_metal'",
        )
        .await
        .unwrap();
    assert!(register("Broken").await.is_err());
}

/// Orders from before the upgrade are neither lost nor delivered twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orders_from_before_the_upgrade_are_carried_over() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(118).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash)
             VALUES ('old', 'old@example.com', 'hash');
             INSERT INTO planets (user_id, name, galaxy, system, position, rocket_launcher)
             SELECT id, 'Old', 1, 1, 1, 7 FROM users;
             INSERT INTO shipyard_queue
                 (planet_id, unit_type, quantity, start_time, end_time, metal_cost,
                  crystal_cost, deuterium_cost, status)
             SELECT id, 'rocket_launcher', 7, now() - INTERVAL '2 hours',
                    now() - INTERVAL '1 hour', 14000, 0, 0, 'completed' FROM planets;
             INSERT INTO shipyard_queue
                 (planet_id, unit_type, quantity, start_time, end_time, metal_cost,
                  crystal_cost, deuterium_cost, status)
             SELECT id, 'rocket_launcher', 4, now() - INTERVAL '150 seconds',
                    now() + INTERVAL '250 seconds', 8000, 0, 0, 'queued' FROM planets;",
        )
        .await
        .unwrap();
    db.migrate().await;
    let database = db.database();
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((result.ships, result.failed), (0, 0));
    let counts = "SELECT rocket_launcher::TEXT FROM planets";
    assert_eq!(text(&client, counts).await, "8", "one of four is finished");
    pass_time(&client, "shipyard_queue", 260.0).await;
    assert_eq!(
        database
            .process_due_gameplay_queues(10)
            .await
            .unwrap()
            .ships,
        1
    );
    assert_eq!(text(&client, counts).await, "11");
}

impl Player {
    fn building(&self, item: &str, level: i32, duration_seconds: i64) -> GameplayQueueInput {
        GameplayQueueInput {
            item_type: item.to_string(),
            target_level: Some(level),
            duration_seconds,
            ..building_input(&self.user, &self.planet)
        }
    }

    async fn build(
        &self,
        database: &Database,
        item: &str,
        level: i32,
        duration_seconds: i64,
    ) -> Result<GameplayQueueRow, GameplayWriteError> {
        database
            .gameplay_enqueue_building(&self.building(item, level, duration_seconds))
            .await
    }

    async fn building_queue(&self, database: &Database) -> Vec<(String, i32, String, i64)> {
        database
            .gameplay_construction_queue_for_user(&self.user)
            .await
            .unwrap()
            .into_iter()
            .map(|order| {
                (
                    order.item_type,
                    order.target_level.unwrap(),
                    order.status,
                    order.finishes_in_seconds,
                )
            })
            .collect()
    }

    /// A colony without mines and without stock.
    async fn colony(&self, database: &Database, client: &Client) -> Player {
        let planet = database
            .gameplay_provision_planet_at_next_coordinate(&self.user, "Colony")
            .await
            .unwrap();
        let planet_id = planet.id.parse().unwrap();
        client
            .execute(
                "UPDATE planets SET last_resource_update = clock_timestamp() WHERE id = $1",
                &[&planet_id],
            )
            .await
            .unwrap();
        Player {
            user: self.user.clone(),
            user_id: self.user_id,
            planet: planet.id,
            planet_id,
        }
    }
}

/// Moves everything the gameplay module times back, as if `seconds` had passed.
async fn let_time_pass(client: &Client, seconds: f64) {
    let past = |column: &str| format!("{column} = {column} - INTERVAL '1 second' * {seconds}");
    let mut script = format!(
        "UPDATE planets SET {};
         UPDATE users SET {};
         UPDATE gameplay_modifiers SET {}, {};
         UPDATE space_dock_wrecks SET {};
         UPDATE production_rate_changes SET {};",
        past("last_resource_update"),
        past("vacation_started_at"),
        past("starts_at"),
        past("ends_at"),
        past("expires_at"),
        past("changed_at"),
    );
    for queue in ["construction_queue", "research_queue", "shipyard_queue"] {
        script.push_str(&format!(
            "UPDATE {queue} SET {}, {}, {} WHERE status IN ('queued', 'waiting');",
            past("start_time"),
            past("end_time"),
            past("paused_at")
        ));
    }
    script.push_str(&format!(
        "UPDATE shipyard_queue SET {} WHERE status = 'queued';",
        past("next_unit_at")
    ));
    client.batch_execute(&script).await.unwrap();
}

async fn set_setting(client: &Client, key: &str, value: &str) {
    let updated = client
        .execute(
            "UPDATE config_parameters SET current_value = $2 WHERE parameter_key = $1",
            &[&key, &value],
        )
        .await
        .unwrap();
    assert_eq!(updated, 1, "{key}");
}

fn assert_conflict<T: std::fmt::Debug>(result: Result<T, GameplayWriteError>, part: &str) {
    assert!(
        matches!(&result, Err(GameplayWriteError::Conflict(message)) if message.contains(part)),
        "{result:?} does not say {part:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_planet_needs_a_terraformer() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Settler").await;
    let planet = player.planet(&database).await;
    assert_eq!((planet.used_fields(), planet.total_fields()), (0, 163));
    client
        .execute(
            "UPDATE planets SET robotics_factory = 160 WHERE id = $1",
            &[&player.planet_id],
        )
        .await
        .unwrap();
    // Three fields are free. Levels in the queue count as used.
    for level in 1..=3 {
        player
            .build(&database, "shipyard", level, 100)
            .await
            .unwrap();
    }
    let before = player.planet(&database).await.metal;
    assert_conflict(
        player.build(&database, "metal_mine", 1, 100).await,
        "building fields",
    );
    assert_eq!(player.planet(&database).await.metal, before, "nothing paid");
    player
        .build(&database, "terraformer", 1, 100)
        .await
        .unwrap();
    // Its fields exist only when it is finished.
    assert_conflict(
        player.build(&database, "metal_mine", 1, 100).await,
        "building fields",
    );
    let_time_pass(&client, 401.0).await;
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((result.buildings, result.failed), (4, 0));
    let planet = player.planet(&database).await;
    assert_eq!((planet.used_fields(), planet.total_fields()), (164, 168));
    player.build(&database, "metal_mine", 1, 100).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_colony_without_mines_earns_the_base_income() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Settler").await;
    let colony = player.colony(&database, &client).await;
    let_time_pass(&client, 10.0 * 3_600.0).await;
    let planet = colony.planet(&database).await;
    assert_eq!((planet.metal, planet.crystal), (300, 150));
    assert_eq!(planet.deuterium, 0);
    let rates = database
        .gameplay_resource_projection_for_user(&colony.user, &colony.planet)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((rates.metal_per_hour, rates.crystal_per_hour), (30, 15));
    assert_eq!(rates.base_metal_per_hour, 30);
}

/// Metal, crystal and deuterium of ten hours on a planet with one mine each.
async fn ten_hours(database: &Database, client: &Client, player: &Player) -> [i64; 3] {
    client
        .execute(
            "UPDATE planets
             SET metal = 0, crystal = 0, deuterium = 0, metal_mine = 5, crystal_mine = 5,
                 deuterium_synthesizer = 5, solar_plant = 20, metal_storage = 10,
                 crystal_storage = 10, deuterium_tank = 10, temperature = 40, temperature_min = 0,
                 metal_production_remainder = 0, crystal_production_remainder = 0,
                 deuterium_production_remainder = 0,
                 last_resource_update = clock_timestamp()
             WHERE id = $1",
            &[&player.planet_id],
        )
        .await
        .unwrap();
    let_time_pass(client, 36_000.0).await;
    let planet = player.planet(database).await;
    [planet.metal, planet.crystal, planet.deuterium]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_production_setting_changes_what_a_planet_earns() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Miner").await;
    let near = |amounts: [i64; 3], expected: [f64; 3], what: &str| {
        for (amount, expected) in amounts.iter().zip(expected) {
            // The planet earns a little more while the test runs.
            let difference = *amount as f64 - expected;
            assert!((-1.0..=5.0).contains(&difference), "{what}: {amounts:?}");
        }
    };
    let base = ten_hours(&database, &client, &player).await;
    let [metal, crystal, deuterium] = base.map(|amount| amount as f64);
    assert!(metal > 300.0 && crystal > 150.0 && deuterium > 0.0);
    for (key, expected) in [
        (
            "resources.production_multiplier",
            [metal * 2.0, crystal * 2.0, deuterium * 2.0],
        ),
        // The base income is not a mine's.
        (
            "resources.metal_multiplier",
            [metal * 2.0 - 300.0, crystal, deuterium],
        ),
        (
            "resources.crystal_multiplier",
            [metal, crystal * 2.0 - 150.0, deuterium],
        ),
        (
            "resources.deuterium_multiplier",
            [metal, crystal, deuterium * 2.0],
        ),
    ] {
        set_setting(&client, key, "2.0").await;
        near(ten_hours(&database, &client, &player).await, expected, key);
        set_setting(&client, key, "1.0").await;
    }
    client
        .batch_execute("UPDATE universes SET speed = 3")
        .await
        .unwrap();
    near(
        ten_hours(&database, &client, &player).await,
        [metal * 3.0, crystal * 3.0, deuterium * 3.0],
        "universe speed",
    );
    client
        .batch_execute("UPDATE universes SET speed = 1")
        .await
        .unwrap();

    set_setting(&client, "resources.production_multiplier", "a lot").await;
    assert!(database
        .gameplay_planet_for_user(&player.user, &player.planet)
        .await
        .is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn modifiers_feed_the_displayed_rate_and_the_credited_amount() {
    let db = TestDatabase::create().await;
    let mut client = pooled_client(&db).await;
    let database = db.database();
    let player = rich_player(&db, &client, "Booster").await;
    let other = rich_player(&db, &client, "Plain").await;
    let base = ten_hours(&database, &client, &player).await;

    // Five of ten hours with +20%, and all ten with +10% for the universe.
    ten_hours(&database, &client, &player).await;
    client
        .execute(
            "UPDATE planets SET metal = 0, metal_production_remainder = 0,
                    last_resource_update = clock_timestamp() WHERE id = $1",
            &[&player.planet_id],
        )
        .await
        .unwrap();
    let universe_id = player.planet(&database).await.universe_id;
    let transaction = client.transaction().await.unwrap();
    start_modifier(
        &transaction,
        ModifierScope::Player(player.user_id),
        ModifierEffect::Metal,
        20.0,
        "test booster",
        Some(18_000),
    )
    .await
    .unwrap();
    let event = start_modifier(
        &transaction,
        ModifierScope::Universe(universe_id),
        ModifierEffect::Metal,
        10.0,
        "test event",
        None,
    )
    .await
    .unwrap();
    start_modifier(
        &transaction,
        ModifierScope::Player(player.user_id),
        ModifierEffect::BuildingTime,
        100.0,
        "test officer",
        None,
    )
    .await
    .unwrap();
    transaction.commit().await.unwrap();

    let mine = (base[0] - 300) as f64;
    let rate = |projection: platform_db::GameplayResourceProjectionRow| projection.metal_per_hour;
    let shown = rate(
        database
            .gameplay_resource_projection_for_user(&player.user, &player.planet)
            .await
            .unwrap()
            .unwrap(),
    );
    assert!((shown as f64 - (30.0 + mine / 10.0 * 1.3)).abs() <= 1.0);
    let_time_pass(&client, 36_000.0).await;
    let earned = player.planet(&database).await.metal as f64;
    let expected = 300.0 + mine * 1.2;
    assert!(
        (-1.0..=5.0).contains(&(earned - expected)),
        "{earned} {expected}"
    );

    let speeds = |player: &Player| {
        let (database, user, planet) =
            (database.clone(), player.user.clone(), player.planet.clone());
        async move {
            database
                .gameplay_order_context(&user, &planet)
                .await
                .unwrap()
                .unwrap()
                .speeds
        }
    };
    assert_eq!(speeds(&player).await.building, 2.0);
    assert_eq!(speeds(&player).await.research, 1.0);
    assert_eq!(speeds(&other).await.building, 1.0);

    let transaction = client.transaction().await.unwrap();
    assert!(end_modifier(&transaction, event).await.unwrap());
    assert!(!end_modifier(&transaction, event).await.unwrap());
    transaction.commit().await.unwrap();
    let after = rate(
        database
            .gameplay_resource_projection_for_user(&player.user, &player.planet)
            .await
            .unwrap()
            .unwrap(),
    );
    assert!((after as f64 - (30.0 + mine / 10.0)).abs() <= 1.0);
}

/// What can be left of `seconds` of which up to `passed` are over by the clock of
/// the machine, however slow it is.
fn left_of(seconds: i64, passed: std::time::Duration) -> std::ops::RangeInclusive<i64> {
    seconds - passed.as_secs() as i64 - 1..=seconds
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn buildings_wait_for_each_other_up_to_the_saved_limit() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Planner").await;
    set_setting(&client, "buildings.max_queue_size", "3").await;
    let ordered = std::time::Instant::now();
    let first = player.build(&database, "metal_mine", 1, 100).await.unwrap();
    let second = player.build(&database, "metal_mine", 2, 200).await.unwrap();
    let possible = left_of(300, ordered.elapsed());
    player.build(&database, "shipyard", 1, 50).await.unwrap();
    assert_eq!(first.status, "queued");
    assert_eq!(second.status, "waiting");
    assert!(possible.contains(&second.finishes_in_seconds), "{second:?}");
    assert_conflict(
        player.build(&database, "crystal_mine", 1, 1).await,
        "at most 3 orders",
    );
    assert_eq!(
        player.build(&database, "metal_mine", 1, 1).await,
        Err(GameplayWriteError::QueueBusy)
    );

    // Without level 1 there is no level 2, which was not paid yet. The shipyard
    // starts and is paid now.
    assert_eq!(player.planet(&database).await.metal, RICH - 60);
    let shipyard_starts = std::time::Instant::now();
    let cancelled = database
        .gameplay_cancel_order(
            GameplayCompletionKind::Building,
            &player.user,
            None,
            &first.id,
        )
        .await
        .unwrap();
    assert_eq!((cancelled.metal, cancelled.crystal), (60, 15));
    let planet = player.planet(&database).await;
    assert_eq!((planet.metal, planet.crystal), (RICH - 60, RICH - 15));
    let queue = player.building_queue(&database).await;
    assert_eq!(queue.len(), 1);
    assert_eq!(
        (queue[0].0.as_str(), queue[0].2.as_str()),
        ("shipyard", "queued")
    );
    set_setting(&client, "buildings.max_queue_size", "1").await;
    assert_conflict(
        player.build(&database, "crystal_mine", 1, 1).await,
        "at most 1 orders",
    );
    set_setting(&client, "buildings.max_queue_size", "5").await;

    // Downtime costs nothing: the next one starts when the one before it ended.
    player.build(&database, "metal_mine", 1, 100).await.unwrap();
    player.build(&database, "metal_mine", 2, 200).await.unwrap();
    let_time_pass(&client, 160.0).await;
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((result.buildings, result.failed), (2, 0));
    let queue = player.building_queue(&database).await;
    assert_eq!(queue[0].1, 2);
    let possible = left_of(190, shipyard_starts.elapsed());
    assert!(possible.contains(&queue[0].3), "{queue:?}");
}

/// A waiting level whose predecessor fails for good is refunded with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_building_takes_its_later_levels_along() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let victim = rich_player(&db, &client, "Victim").await;
    victim.build(&database, "metal_mine", 1, 0).await.unwrap();
    victim.build(&database, "metal_mine", 2, 0).await.unwrap();
    victim.build(&database, "crystal_mine", 1, 0).await.unwrap();
    poison_planet(
        &client,
        victim.planet_id,
        "NEW.metal_mine IS DISTINCT FROM OLD.metal_mine",
    )
    .await;
    process_until_failed(&database, &client).await;
    database.process_due_gameplay_queues(10).await.unwrap();
    let planet = victim.planet(&database).await;
    assert_eq!(planet.buildings["metal_mine"], 0);
    assert_eq!(planet.buildings["crystal_mine"], 1);
    assert_eq!((planet.metal, planet.crystal), (RICH - 60, RICH - 15));
    assert!(victim.building_queue(&database).await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn linked_laboratories_take_part_in_research() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Scholar").await;
    let far = player.colony(&database, &client).await;
    let small = player.colony(&database, &client).await;
    client
        .batch_execute(&format!(
            "UPDATE planets SET research_lab = 8 WHERE id = {};
             UPDATE planets SET research_lab = 6, metal = 1000000, crystal = 1000000
             WHERE id = {};
             UPDATE planets SET research_lab = 3, metal = 1000000, crystal = 1000000
             WHERE id = {};
             UPDATE research SET intergalactic_research_network = 1 WHERE user_id = {};",
            player.planet_id, far.planet_id, small.planet_id, player.user_id
        ))
        .await
        .unwrap();
    let level = || async {
        let context = database
            .gameplay_research_context(&player.user)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(context.planet.id, player.planet, "the highest laboratory");
        context.laboratory_level(Technology::EnergyTechnology)
    };
    assert_eq!(level().await, 8 + 6);
    client
        .batch_execute("UPDATE research SET intergalactic_research_network = 2")
        .await
        .unwrap();
    assert_eq!(level().await, 8 + 6 + 3);
    client
        .batch_execute("UPDATE research SET intergalactic_research_network = 1")
        .await
        .unwrap();

    let research = player.building("energy_technology", 1, 1_000);
    let order = database.gameplay_enqueue_research(&research).await.unwrap();
    assert_eq!(
        text(
            &client,
            "SELECT linked_planet_ids::TEXT FROM research_queue"
        )
        .await,
        format!("{{{}}}", far.planet_id)
    );
    for (colony, used) in [(&player, true), (&far, true), (&small, false)] {
        let controls = database
            .gameplay_building_controls(&player.user, &colony.planet, None)
            .await
            .unwrap();
        assert_eq!(controls.upgrade_busy(Building::ResearchLab), used);
        assert!(!controls.upgrade_busy(Building::Shipyard));
    }
    assert_conflict(far.build(&database, "research_lab", 7, 100).await, "");
    // The third laboratory is not used. While it is upgraded it cannot be.
    small
        .build(&database, "research_lab", 4, 100)
        .await
        .unwrap();
    database
        .gameplay_cancel_order(
            GameplayCompletionKind::Research,
            &player.user,
            None,
            &order.id,
        )
        .await
        .unwrap();
    assert!(!database
        .gameplay_building_controls(&player.user, &far.planet, None)
        .await
        .unwrap()
        .upgrade_busy(Building::ResearchLab));
    far.build(&database, "research_lab", 7, 100).await.unwrap();
    assert_eq!(level().await, 8, "both others are being upgraded");
}

async fn start_vacation(database: &Database, player: &Player) {
    let vacation = database
        .gameplay_start_vacation(&player.user)
        .await
        .unwrap();
    assert!(vacation.active);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_vacation_everything_stands_still() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Traveller").await;
    client
        .execute(
            "UPDATE planets SET metal = 1000, crystal = 1000, deuterium = 1000, metal_mine = 5,
                    solar_plant = 9, fusion_reactor = 3, research_lab = 1, shipyard = 1
             WHERE id = $1",
            &[&player.planet_id],
        )
        .await
        .unwrap();
    let ordered = std::time::Instant::now();
    player
        .build(&database, "robotics_factory", 1, 100)
        .await
        .unwrap();
    player
        .build(&database, "robotics_factory", 2, 300)
        .await
        .unwrap();
    let research = player.building("energy_technology", 1, 500);
    database.gameplay_enqueue_research(&research).await.unwrap();
    let mut units = player.units(Unit::RocketLauncher, 4, 400);
    units.metal_cost = 100;
    let units = database.gameplay_enqueue_ships(&units).await.unwrap();
    let_time_pass(&client, 40.0).await;

    start_vacation(&database, &player).await;
    let worked = ordered.elapsed();
    assert_eq!(
        database.gameplay_start_vacation(&player.user).await,
        Err(GameplayVacationError::AlreadyActive)
    );
    let before = player.planet(&database).await;
    let stock = |planet: &GameplayPlanetRow| (planet.metal, planet.crystal, planet.deuterium);
    let_time_pass(&client, 24.0 * 3_600.0).await;
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(result, Default::default());
    let after = player.planet(&database).await;
    assert_eq!(stock(&after), stock(&before));
    assert_eq!(after.buildings, before.buildings);
    let rates = database
        .gameplay_resource_projection_for_user(&player.user, &player.planet)
        .await
        .unwrap()
        .unwrap();
    assert!(rates.on_vacation);
    assert_eq!((rates.metal_per_hour, rates.deuterium_per_hour), (0, 0));
    let queue = player.building_queue(&database).await;
    assert!(queue.iter().all(|order| order.2 == "paused"), "{queue:?}");
    assert!(
        left_of(60, worked).contains(&queue[0].3) && left_of(360, worked).contains(&queue[1].3),
        "{queue:?}"
    );

    // No orders and no cancels.
    let refusal = "vacation";
    assert_conflict(player.build(&database, "shipyard", 2, 1).await, refusal);
    assert_conflict(database.gameplay_enqueue_research(&research).await, refusal);
    assert_conflict(
        player.order(&database, Unit::RocketLauncher, 1, 1).await,
        refusal,
    );
    assert_conflict(
        database
            .gameplay_cancel_order(
                GameplayCompletionKind::Shipyard,
                &player.user,
                None,
                &units.id,
            )
            .await,
        refusal,
    );

    // 24 hours are not enough, and neither is a minute less than 48.
    for seconds in [0.0, 24.0 * 3_600.0 - 60.0] {
        let_time_pass(&client, seconds).await;
        let started = database.gameplay_vacation(&player.user).await.unwrap();
        assert_eq!(
            database.gameplay_end_vacation(&player.user).await,
            Err(GameplayVacationError::TooEarly {
                earliest_end_at: started.earliest_end_at.unwrap()
            })
        );
    }
    let_time_pass(&client, 61.0).await;
    let goes_on = std::time::Instant::now();
    let ended = database.gameplay_end_vacation(&player.user).await.unwrap();
    assert!(!ended.active);
    assert_eq!(ended.started_at, None);
    let home = player.planet(&database).await;
    assert!(home.metal - before.metal <= 1, "nothing for the vacation");
    let queue = player.building_queue(&database).await;
    assert_eq!(
        (queue[0].2.as_str(), queue[1].2.as_str()),
        ("queued", "waiting")
    );
    let worked = worked + goes_on.elapsed();
    assert!(
        left_of(60, worked).contains(&queue[0].3) && left_of(360, worked).contains(&queue[1].3),
        "{queue:?}"
    );
    // Two of the four launchers were due 160 seconds after the vacation.
    let_time_pass(&client, 165.0).await;
    database.process_due_gameplay_queues(10).await.unwrap();
    let planet = player.planet(&database).await;
    assert_eq!(planet.defences["rocket_launcher"], 2);
    assert_eq!(planet.buildings["robotics_factory"], 1);
    assert_eq!(
        database.gameplay_end_vacation(&player.user).await,
        Err(GameplayVacationError::NotActive)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vacation_protects_and_waits_for_fleets() {
    let world = World::create().await;
    world
        .stock(
            world.attacker.planet_id,
            "light_fighter = 10, small_cargo = 10, espionage_probe = 10",
        )
        .await;
    let fleet = world
        .launch(world.mission("a", "attack", "planet", &[("light_fighter", 1)]))
        .await
        .unwrap();
    // The attacker has a fleet out; the refusal names it.
    match world
        .database
        .gameplay_start_vacation(&world.attacker.id)
        .await
    {
        Err(GameplayVacationError::FleetsInFlight(fleets)) => {
            assert_eq!(fleets.len(), 1);
            assert_eq!(fleets[0].fleet_id, fleet.id);
            assert_eq!(fleets[0].mission, "attack");
            assert_eq!(fleets[0].target, world.defender.coordinates);
        }
        other => panic!("{other:?}"),
    }
    // With the incoming attack delay disabled, protection starts immediately.
    world.setting("vacation.attack_window_minutes", "0").await;
    world
        .database
        .gameplay_start_vacation(&world.defender.id)
        .await
        .unwrap();
    for (mission, ship) in [
        ("attack", "light_fighter"),
        ("espionage", "espionage_probe"),
    ] {
        let refused = world
            .launch(world.mission(mission, mission, "planet", &[(ship, 1)]))
            .await;
        assert_eq!(refused.unwrap_err(), "TargetProtected", "{mission}");
    }
    world.make_due().await;
    world.tick().await;
    world.make_due().await;
    world.tick().await;
    world
        .database
        .gameplay_start_vacation(&world.attacker.id)
        .await
        .expect("the fleet is back");
    let refused = world
        .launch(world.mission("own", "transport", "planet", &[("small_cargo", 1)]))
        .await;
    assert_eq!(refused.unwrap_err(), "VacationMode");
}

/// A vacation starts and ends while orders complete and are cancelled. Every
/// order is delivered or refunded, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn vacation_racing_completions_and_cancels_never_pays_twice() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let player = rich_player(&db, &client, "Racer").await;
    let database = db.database();
    let leaving = db.database();
    let cancelling = db.database();
    let workers = [db.database(), db.database()];
    let pause =
        |milliseconds: u64| tokio::time::sleep(std::time::Duration::from_millis(milliseconds));
    let (mut completed, mut cancelled, mut paused) = (0, 0, 0);
    for round in 0..40_u64 {
        let level = player.planet(&database).await.buildings["metal_mine"];
        let units = round % 2 == 0;
        let (kind, order) = if units {
            let order = player.order(&database, Unit::RocketLauncher, 4, 1).await;
            (GameplayCompletionKind::Shipyard, order.unwrap())
        } else {
            let order = player.build(&database, "metal_mine", level + 1, 1).await;
            player
                .build(&database, "metal_mine", level + 2, 1)
                .await
                .unwrap();
            (GameplayCompletionKind::Building, order.unwrap())
        };
        client
            .batch_execute(
                "UPDATE construction_queue
                 SET end_time = clock_timestamp()::TIMESTAMP + INTERVAL '60 milliseconds'
                 WHERE status = 'queued';
                 UPDATE shipyard_queue
                 SET start_time = clock_timestamp()::TIMESTAMP - INTERVAL '940 milliseconds',
                     end_time = clock_timestamp()::TIMESTAMP + INTERVAL '60 milliseconds'
                 WHERE status = 'queued';",
            )
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let work = |worker: Database| async move {
            while started.elapsed() < std::time::Duration::from_millis(160) {
                let result = worker.process_due_gameplay_queues(10).await.unwrap();
                assert_eq!(result.failed, 0);
            }
        };
        let cancel = |delay: u64| {
            let (cancelling, user, id) =
                (cancelling.clone(), player.user.clone(), order.id.clone());
            async move {
                pause(delay).await;
                match cancelling
                    .gameplay_cancel_order(kind, &user, None, &id)
                    .await
                {
                    Ok(_) => true,
                    Err(GameplayWriteError::Conflict(_)) => false,
                    Err(other) => panic!("{other:?}"),
                }
            }
        };
        let (vacation, first, (), ()) = tokio::join!(
            async {
                pause(round * 13 % 110).await;
                leaving.gameplay_start_vacation(&player.user).await
            },
            cancel(round * 7 % 120),
            work(workers[0].clone()),
            work(workers[1].clone()),
        );
        vacation.unwrap();
        let open = "SELECT ((SELECT COUNT(*) FROM construction_queue WHERE paused_at IS NOT NULL)
                    + (SELECT COUNT(*) FROM shipyard_queue WHERE paused_at IS NOT NULL))::TEXT";
        if text(&client, open).await != "0" {
            paused += 1;
        }
        client
            .batch_execute(
                "UPDATE users SET vacation_started_at = now() - INTERVAL '3 days'
                 WHERE vacation_mode",
            )
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let work = |worker: Database| async move {
            while started.elapsed() < std::time::Duration::from_millis(160) {
                let result = worker.process_due_gameplay_queues(10).await.unwrap();
                assert_eq!(result.failed, 0);
            }
        };
        let (vacation, second, (), ()) = tokio::join!(
            async {
                pause(round * 5 % 60).await;
                leaving.gameplay_end_vacation(&player.user).await
            },
            cancel(round * 11 % 120),
            work(workers[0].clone()),
            work(workers[1].clone()),
        );
        vacation.unwrap();
        assert!(!(first && second), "one order cancelled twice");
        assert_eq!(
            player.metal_in_goods_and_orders(&client, &database).await,
            RICH,
            "round {round}"
        );
        if first || second {
            cancelled += 1;
        } else {
            completed += 1;
        }
        let_time_pass(&client, 10.0).await;
        database.process_due_gameplay_queues(10).await.unwrap();

        assert!(player.building_queue(&database).await.is_empty());
        let planet = player.planet(&database).await;
        let built = i64::from(planet.buildings["metal_mine"]);
        if !(units || first || second) {
            assert_eq!(built, i64::from(level) + 2, "round {round}");
        }
        let launchers = planet.defences["rocket_launcher"];
        assert_eq!(
            planet.metal + built * 60 + launchers * 2_000,
            RICH,
            "round {round}"
        );
    }
    // Which side wins, and how often, depends on the machine. The next test
    // decides it and asserts each outcome.
    println!("completed {completed}, cancelled {cancelled}, paused {paused}");
}

/// The start of a vacation before and after a cancel or a completion, held by
/// locks: the order is paused exactly if the vacation came first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_vacation_waits_its_turn_behind_a_cancel_or_a_completion() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let mut holder = db.client().await;
    let player = rich_player(&db, &client, "Waiter").await;
    let (database, other) = (db.database(), db.database());
    let mut completed_first = 0;
    for round in 0..20 {
        let (vacation_first, cancels) = (round % 2 == 0, round % 4 < 2);
        let case = format!("round {round}, vacation first {vacation_first}, cancel {cancels}");
        let level = player.planet(&database).await.buildings["metal_mine"];
        // One that is cancelled still runs, one that is completed is over.
        let duration = if cancels { 1_000 } else { 0 };
        let order = player
            .build(&database, "metal_mine", level + 1, duration)
            .await
            .unwrap();
        let vacation = {
            let (pool, user) = (other.clone(), player.user.clone());
            async move {
                pool.gameplay_start_vacation(&user).await.unwrap();
                true
            }
        };
        let action = {
            let (pool, user, id) = (database.clone(), player.user.clone(), order.id.clone());
            async move {
                if !cancels {
                    pool.process_due_gameplay_queues(10).await.unwrap();
                    return true;
                }
                match pool
                    .gameplay_cancel_order(GameplayCompletionKind::Building, &user, None, &id)
                    .await
                {
                    Ok(_) => true,
                    Err(GameplayWriteError::Conflict(_)) => false,
                    Err(other) => panic!("{other:?}"),
                }
            }
        };
        let done = if vacation_first {
            wait_in_turn(&client, &mut holder, &player, vacation, action)
                .await
                .1
        } else {
            wait_in_turn(&client, &mut holder, &player, action, vacation)
                .await
                .0
        };
        assert_eq!(
            player.metal_in_goods_and_orders(&client, &database).await,
            RICH,
            "{case}"
        );
        let stored = format!(
            "SELECT status || CASE WHEN paused_at IS NULL THEN '' ELSE ', paused' END
             FROM construction_queue WHERE id = {}",
            order.id
        );
        let stored = text(&client, &stored).await;
        if cancels {
            assert_eq!(done, !vacation_first, "{case}");
        }
        match (vacation_first, cancels) {
            (true, _) => assert_eq!(stored, "queued, paused", "{case}"),
            (false, true) => assert_eq!(stored, "cancelled", "{case}"),
            // A worker that waited two seconds has left the order to the next.
            (false, false) if stored == "queued, paused" => {}
            (false, false) => {
                assert_eq!(stored, "completed", "{case}");
                completed_first += 1;
            }
        }
        client
            .batch_execute("UPDATE users SET vacation_started_at = now() - INTERVAL '3 days'")
            .await
            .unwrap();
        other.gameplay_end_vacation(&player.user).await.unwrap();
        let_time_pass(&client, 2_000.0).await;
        database.process_due_gameplay_queues(10).await.unwrap();
        assert!(player.building_queue(&database).await.is_empty());
        let planet = player.planet(&database).await;
        let built = i32::from(stored != "cancelled");
        assert_eq!(planet.buildings["metal_mine"], level + built, "{case}");
        assert_eq!(planet.metal, RICH - 60 * i64::from(level + built), "{case}");
    }
    assert!(completed_first > 0, "a worker gave up in every round");
}

/// A poisoned order neither fails in vacation nor stops the orders of others,
/// and is refunded once afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_poisoned_order_waits_for_the_end_of_the_vacation() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let victim = rich_player(&db, &client, "Poisoned").await;
    let healthy = rich_player(&db, &client, "Healthy").await;
    for player in [&victim, &healthy] {
        player.build(&database, "metal_mine", 1, 0).await.unwrap();
    }
    poison_planet(
        &client,
        victim.planet_id,
        "NEW.metal_mine IS DISTINCT FROM OLD.metal_mine",
    )
    .await;
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((result.buildings, result.failed), (1, 0));
    start_vacation(&database, &victim).await;
    let_time_pass(&client, 49.0 * 3_600.0).await;
    for _ in 0..8 {
        client
            .batch_execute("UPDATE construction_queue SET next_attempt_at = NULL")
            .await
            .unwrap();
        let result = database.process_due_gameplay_queues(10).await.unwrap();
        assert_eq!(result, Default::default());
    }
    assert_eq!(victim.building_queue(&database).await.len(), 1);
    database.gameplay_end_vacation(&victim.user).await.unwrap();
    process_until_failed(&database, &client).await;
    database.process_due_gameplay_queues(10).await.unwrap();
    let planet = victim.planet(&database).await;
    assert_eq!((planet.metal, planet.crystal), (RICH, RICH));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_space_dock_returns_part_of_the_lost_ships() {
    let db = TestDatabase::create().await;
    let mut client = pooled_client(&db).await;
    let database = db.database();
    let player = rich_player(&db, &client, "Admiral").await;
    let lose = [
        (Unit::LightFighter, 101),
        (Unit::Cruiser, 1),
        (Unit::RocketLauncher, 50),
    ];
    // Without a dock nothing is saved.
    let transaction = client.transaction().await.unwrap();
    let saved = save_ships_in_dock(&transaction, player.planet_id, &lose).await;
    assert_eq!(saved.unwrap(), []);
    transaction
        .execute("UPDATE planets SET space_dock = 2", &[])
        .await
        .unwrap();
    let saved = save_ships_in_dock(&transaction, player.planet_id, &lose).await;
    assert_eq!(saved.unwrap(), [(Unit::LightFighter, 30)]);
    transaction.commit().await.unwrap();

    let dock = database
        .gameplay_space_dock(&player.user, &player.planet)
        .await
        .unwrap();
    assert_eq!((dock.level, dock.ships["light_fighter"]), (2, 30));
    assert!((259_100..=259_200).contains(&dock.expires_in_seconds.unwrap()));

    // Two claims at once bring them back once, with their points.
    let score = player.military_score(&database).await;
    let second = db.database();
    let (left, right) = tokio::join!(
        database.gameplay_claim_dock_ships(&player.user, &player.planet),
        second.gameplay_claim_dock_ships(&player.user, &player.planet)
    );
    assert_eq!(i32::from(left.is_ok()) + i32::from(right.is_ok()), 1);
    assert_eq!(player.planet(&database).await.ships["light_fighter"], 30);
    assert_eq!(player.military_score(&database).await, score + 30 * 4);

    let transaction = client.transaction().await.unwrap();
    save_ships_in_dock(&transaction, player.planet_id, &lose)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    let_time_pass(&client, 72.0 * 3_600.0 + 1.0).await;
    assert_conflict(
        database
            .gameplay_claim_dock_ships(&player.user, &player.planet)
            .await,
        "no ships",
    );
}

const TRAITS: &str = "SELECT jsonb_agg(jsonb_build_array(id, fields_base, temperature,
        temperature_min, diameter, planet_type, visual_archetype, visual_seed)
        ORDER BY id)::TEXT FROM planets";

/// Planets from before step 124 get their traits once, and nothing that is
/// done to a planet later changes them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn planets_keep_their_traits() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(123).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash)
             VALUES ('old', 'old@example.com', 'hash');
             INSERT INTO planets (user_id, name, galaxy, system, position, metal_mine, terraformer)
             SELECT id, 'Home', 1, 1, 8, 0, 0 FROM users;
             INSERT INTO planets (user_id, name, galaxy, system, position, metal_mine, terraformer)
             SELECT id, 'Colony', 1, 1, 15, 0, 0 FROM users;
             INSERT INTO planets (user_id, name, galaxy, system, position, metal_mine, terraformer)
             SELECT id, 'Full', 1, 2, 15, 200, 4 FROM users;",
        )
        .await
        .unwrap();
    db.migrate().await;
    let database = db.database();
    let user = text(&client, "SELECT id::TEXT FROM users").await;
    let planets = database.gameplay_planets_for_user(&user).await.unwrap();
    let (home, colony, full) = (&planets[0], &planets[1], &planets[2]);
    assert_eq!(home.fields_base, 163);
    assert_eq!(home.diameter, 12_767);
    assert!(
        (30..=70).contains(&home.temperature),
        "{}",
        home.temperature
    );
    assert!((65..=74).contains(&colony.fields_base));
    assert!((-130..=-90).contains(&colony.temperature));
    assert_eq!(colony.temperature_min, colony.temperature - 40);
    assert!(
        full.total_fields() > full.used_fields(),
        "it can still build"
    );
    assert_ne!(home.visual_seed, colony.visual_seed);

    // The same step again, a move to other coordinates and a merge into another
    // universe.
    let traits = text(&client, TRAITS).await;
    client
        .batch_execute(include_str!(
            "../../../database/sql/steps/124_planet_traits.sql"
        ))
        .await
        .unwrap();
    client
        .batch_execute(
            "INSERT INTO universes (id, name, speed) VALUES (2, 'Other', 1);
             UPDATE users SET universe_id = 2;
             UPDATE planets SET universe_id = 2, galaxy = galaxy + 1, position = 3
             WHERE name <> 'Colony';
             UPDATE planets SET universe_id = 2, galaxy = galaxy + 1;",
        )
        .await
        .unwrap();
    assert_eq!(text(&client, TRAITS).await, traits);

    // Rows that come with their values keep them, as in a restored dump.
    client
        .batch_execute(
            "UPDATE planets SET temperature = 7, visual_seed = 5;
             CREATE TEMP TABLE dump AS SELECT * FROM planets;",
        )
        .await
        .unwrap();
    let traits = text(&client, TRAITS).await;
    client
        .batch_execute("DELETE FROM planets; INSERT INTO planets SELECT * FROM dump;")
        .await
        .unwrap();
    assert_eq!(text(&client, TRAITS).await, traits);

    // The same planet always gets the same values.
    client
        .batch_execute(
            "UPDATE dump SET id = id + 100, position = position - 1, fields_base = NULL,
                    temperature = NULL, temperature_min = NULL, diameter = NULL,
                    planet_type = NULL, visual_archetype = NULL, visual_seed = NULL;
             DELETE FROM planets;
             INSERT INTO planets SELECT * FROM dump ORDER BY id;",
        )
        .await
        .unwrap();
    let first = text(&client, TRAITS).await;
    client
        .batch_execute("DELETE FROM planets; INSERT INTO planets SELECT * FROM dump ORDER BY id;")
        .await
        .unwrap();
    assert_eq!(text(&client, TRAITS).await, first);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_planet_name_has_1_to_32_characters() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Namer").await;
    let rename = |name: String| {
        let database = &database;
        let player = &player;
        async move {
            database
                .gameplay_rename_planet(&player.user, &player.planet, &name)
                .await
        }
    };
    assert_eq!(rename("  Terra  ".to_string()).await.unwrap().1, "Terra");
    assert!(rename("\u{e9}".repeat(32)).await.is_ok());
    for name in [" ".to_string(), "x".repeat(33), "a\nb".to_string()] {
        assert!(matches!(
            rename(name).await,
            Err(GameplayWriteError::Invalid(_))
        ));
    }
    let context = database
        .gameplay_order_context(&player.user, &player.planet)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(context.next_building_level(Building::MetalMine), Some(1));
}

/// Two equal planets, one read every hour and one never. Production settings,
/// the universe speed and boosters change meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_stock_does_not_depend_on_how_often_a_planet_is_read() {
    let db = TestDatabase::create().await;
    let mut client = pooled_client(&db).await;
    let database = db.database();
    let columns = [
        (
            "Plenty",
            "solar_plant = 22, metal_storage = 10, crystal_storage = 10, deuterium_tank = 10",
        ),
        (
            "Storage",
            "solar_plant = 22, metal_storage = 1, crystal_storage = 0, deuterium_tank = 0",
        ),
        (
            "Shortage",
            "solar_plant = 9, metal_storage = 10, crystal_storage = 10, deuterium_tank = 10",
        ),
        (
            "Reactor",
            "solar_plant = 9, fusion_reactor = 9, metal_storage = 10, crystal_storage = 10,
             deuterium_tank = 10",
        ),
    ];
    let mut pairs = Vec::new();
    for (name, setup) in columns {
        let read = rich_player(&db, &client, &format!("{name}Read")).await;
        let unread = rich_player(&db, &client, &format!("{name}Unread")).await;
        client
            .execute(
                &format!(
                    "UPDATE planets
                     SET metal = 100, crystal = 100, deuterium = 700, metal_mine = 12,
                         crystal_mine = 10, deuterium_synthesizer = 8, temperature = 40,
                         temperature_min = 0, {setup}
                     WHERE id IN ($1, $2)"
                ),
                &[&read.planet_id, &unread.planet_id],
            )
            .await
            .unwrap();
        pairs.push((name, read, unread));
    }
    client
        .batch_execute(
            "UPDATE planets SET last_resource_update = clock_timestamp(),
                    metal_production_remainder = 0, crystal_production_remainder = 0,
                    deuterium_production_remainder = 0",
        )
        .await
        .unwrap();
    for hour in 0..60 {
        // The changes come at odd times, not together with a reading.
        let_time_pass(&client, 1_234.0).await;
        match hour {
            5 => set_setting(&client, "resources.production_multiplier", "3").await,
            12 => set_setting(&client, "resources.deuterium_multiplier", "0.5").await,
            20 => {
                client
                    .batch_execute("UPDATE universes SET speed = 2")
                    .await
                    .unwrap();
            }
            30 => set_setting(&client, "resources.production_multiplier", "0.5").await,
            8 => {
                let transaction = client.transaction().await.unwrap();
                for (_, read, unread) in &pairs {
                    for player in [read, unread] {
                        for (effect, percent) in [
                            (ModifierEffect::Metal, 40.0),
                            (ModifierEffect::Energy, 25.0),
                        ] {
                            start_modifier(
                                &transaction,
                                ModifierScope::Player(player.user_id),
                                effect,
                                percent,
                                "booster",
                                Some(17 * 3_600 + 99),
                            )
                            .await
                            .unwrap();
                        }
                    }
                }
                transaction.commit().await.unwrap();
            }
            _ => {}
        }
        let_time_pass(&client, 2_366.0).await;
        for (_, read, _) in &pairs {
            read.planet(&database).await;
        }
    }
    for (name, read, unread) in &pairs {
        let (read, unread) = (read.planet(&database).await, unread.planet(&database).await);
        for (resource, left, right) in [
            ("metal", read.metal, unread.metal),
            ("crystal", read.crystal, unread.crystal),
            ("deuterium", read.deuterium, unread.deuterium),
        ] {
            // The second reading can be some seconds later than the first.
            assert!(
                (left - right).abs() <= 5,
                "{name}: {resource} {left} read, {right} unread"
            );
        }
        println!(
            "{name}: {} {} {}",
            unread.metal, unread.crystal, unread.deuterium
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_year_with_many_changes_is_settled_at_once() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Sleeper").await;
    client
        .execute(
            "UPDATE planets SET metal = 0, metal_mine = 5, solar_plant = 20, metal_storage = 20,
                    last_resource_update = clock_timestamp() - INTERVAL '365 days'
             WHERE id = $1",
            &[&player.planet_id],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO production_rate_changes (rate, value_before, value_after, changed_at)
             SELECT 'resources.production_multiplier', 1 + step % 2, 2 - step % 2,
                    clock_timestamp() - INTERVAL '365 days' + step * INTERVAL '30 minutes'
             FROM generate_series(1, 17000) AS step",
            &[],
        )
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO gameplay_modifiers
                 (user_id, effect, bonus_percent, source, starts_at, ends_at)
             SELECT $1, 'metal', 10, 'booster',
                    clock_timestamp() - INTERVAL '365 days' + step * INTERVAL '30 minutes',
                    clock_timestamp() - INTERVAL '364 days' + step * INTERVAL '30 minutes'
             FROM generate_series(1, 17000) AS step",
            &[&player.user_id],
        )
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let planet = player.planet(&database).await;
    println!("settled a year in {:?}", started.elapsed());
    assert!(started.elapsed() < std::time::Duration::from_secs(3));
    assert!(planet.metal > 100_000);
}

/// A waiting building costs nothing until its construction starts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_waiting_building_is_paid_when_it_starts() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Thrifty").await;
    // Enough for the first and one more.
    client
        .execute(
            "UPDATE planets SET metal = 200, crystal = 100, metal_storage = 0 WHERE id = $1",
            &[&player.planet_id],
        )
        .await
        .unwrap();
    let costing = |item: &str, level: i32, metal: i64| GameplayQueueInput {
        metal_cost: metal,
        ..player.building(item, level, 10)
    };
    for input in [
        costing("metal_mine", 1, 60),
        costing("crystal_mine", 1, 9_000),
        costing("crystal_mine", 2, 1),
        costing("solar_plant", 1, 70),
    ] {
        database.gameplay_enqueue_building(&input).await.unwrap();
    }
    assert_eq!(player.planet(&database).await.metal, 140, "only the first");
    // Cancelling an unpaid order returns nothing.
    let unpaid = player.build(&database, "shipyard", 1, 10).await.unwrap();
    assert_eq!(unpaid.status, "waiting");
    let cancelled = database
        .gameplay_cancel_order(
            GameplayCompletionKind::Building,
            &player.user,
            None,
            &unpaid.id,
        )
        .await
        .unwrap();
    assert_eq!((cancelled.metal, cancelled.crystal), (0, 0));
    assert_eq!(player.planet(&database).await.metal, 140);

    // The first ends. The crystal mine is too expensive and goes with its next
    // level; the solar plant is paid and starts.
    let_time_pass(&client, 11.0).await;
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((result.buildings, result.failed), (1, 0));
    let queue = player.building_queue(&database).await;
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert_eq!(
        (queue[0].0.as_str(), queue[0].2.as_str()),
        ("solar_plant", "queued")
    );
    let planet = player.planet(&database).await;
    assert_eq!((planet.metal, planet.crystal), (70, 70));
    let notices = "SELECT string_agg(concat_ws(' ', metadata->>'item', metadata->>'level',
                          metadata->'missing'->>'metal'), '|' ORDER BY id)
                   FROM notifications WHERE metadata->>'event' = 'order_not_started'";
    let notice = text(&client, notices).await;
    assert!(notice.starts_with("crystal_mine 1 8860"), "{notice}");
    let_time_pass(&client, 11.0).await;
    database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!(player.planet(&database).await.buildings["solar_plant"], 1);
    assert!(database
        .gameplay_failed_orders(10)
        .await
        .unwrap()
        .is_empty());
}

/// Orders that were paid when they were given, before step 222.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paid_waiting_orders_are_not_charged_again() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(126).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash)
             VALUES ('old', 'old@example.com', 'hash');
             INSERT INTO research (user_id) SELECT id FROM users;
             INSERT INTO planets (user_id, name, galaxy, system, position, metal, crystal)
             SELECT id, 'Old', 1, 1, 8, 50000, 50000 FROM users;
             INSERT INTO construction_queue
                 (planet_id, building_type, level, start_time, end_time, metal_cost,
                  crystal_cost, deuterium_cost, status)
             SELECT planets.id, item, 1, now() - INTERVAL '10 seconds' - duration,
                    now() - INTERVAL '10 seconds', 60, 15, 0, status
             FROM planets, (VALUES (1, 'metal_mine', 'queued', INTERVAL '10 seconds'),
                                   (2, 'crystal_mine', 'waiting', INTERVAL '10 seconds'),
                                   -- Not over, however long the migration takes.
                                   (3, 'solar_plant', 'waiting', INTERVAL '1 day'))
                  AS row (place, item, status, duration)
             ORDER BY place;",
        )
        .await
        .unwrap();
    db.migrate().await;
    let database = db.database();
    database.gameplay_repository_ready().await.unwrap();
    assert_eq!(
        database
            .process_due_gameplay_queues(10)
            .await
            .unwrap()
            .buildings,
        2,
        "the second was over during the downtime as well"
    );
    let metal = "SELECT metal::TEXT FROM planets";
    assert_eq!(text(&client, metal).await, "50000");
    let last = text(
        &client,
        "SELECT id::TEXT FROM construction_queue WHERE building_type = 'solar_plant'",
    )
    .await;
    let user = text(&client, "SELECT id::TEXT FROM users").await;
    let cancelled = database
        .gameplay_cancel_order(GameplayCompletionKind::Building, &user, None, &last)
        .await
        .unwrap();
    assert_eq!(cancelled.metal, 60, "it was paid");
    assert_eq!(text(&client, metal).await, "50060");
}

/// The payment fails, not the building before it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fault_in_the_payment_only_delays_the_waiting_building() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let victim = rich_player(&db, &client, "Victim").await;
    let healthy = rich_player(&db, &client, "Healthy").await;
    for player in [&victim, &healthy] {
        player.build(&database, "metal_mine", 1, 0).await.unwrap();
        player.build(&database, "solar_plant", 1, 0).await.unwrap();
    }
    poison_planet(&client, victim.planet_id, "NEW.metal < OLD.metal").await;
    let result = database.process_due_gameplay_queues(10).await.unwrap();
    assert_eq!((result.buildings, result.failed), (3, 0));
    let queue = victim.building_queue(&database).await;
    assert_eq!((queue.len(), queue[0].2.as_str()), (1, "waiting"));
    assert_eq!(victim.planet(&database).await.metal, RICH - 60);
    client
        .batch_execute(
            "DROP TRIGGER poison ON planets;
             UPDATE construction_queue SET next_attempt_at = NULL;",
        )
        .await
        .unwrap();
    for _ in 0..2 {
        database.process_due_gameplay_queues(10).await.unwrap();
    }
    let planet = victim.planet(&database).await;
    assert_eq!(planet.buildings["solar_plant"], 1);
    assert_eq!(planet.metal, RICH - 120, "paid once");
}

/// A waiting building starts, and is paid, while it is cancelled.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_racing_the_start_of_a_building_never_pays_twice() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let player = rich_player(&db, &client, "Racer").await;
    let database = db.database();
    let pools = [db.database(), db.database()];
    let workers = [db.database(), db.database()];
    let (mut free, mut refunded) = (0, 0);
    for round in 0..40_u64 {
        let planet = player.planet(&database).await;
        let (mine, plant) = (
            planet.buildings["metal_mine"],
            planet.buildings["solar_plant"],
        );
        player
            .build(&database, "metal_mine", mine + 1, 1)
            .await
            .unwrap();
        let waiting = player
            .build(&database, "solar_plant", plant + 1, 60)
            .await
            .unwrap();
        client
            .batch_execute(
                "UPDATE construction_queue
                 SET end_time = clock_timestamp()::TIMESTAMP + INTERVAL '50 milliseconds'
                 WHERE status = 'queued'",
            )
            .await
            .unwrap();
        let started = std::time::Instant::now();
        let work = |worker: Database| async move {
            while started.elapsed() < std::time::Duration::from_millis(140) {
                let result = worker.process_due_gameplay_queues(10).await.unwrap();
                assert_eq!(result.failed, 0);
            }
        };
        let cancel = |pool: Database| {
            let (user, id) = (player.user.clone(), waiting.id.clone());
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(20 + round * 7 % 80)).await;
                match pool
                    .gameplay_cancel_order(GameplayCompletionKind::Building, &user, None, &id)
                    .await
                {
                    Ok(cancelled) => Some(cancelled.metal),
                    Err(GameplayWriteError::Conflict(_)) => None,
                    Err(other) => panic!("{other:?}"),
                }
            }
        };
        let (left, right, (), ()) = tokio::join!(
            cancel(pools[0].clone()),
            cancel(pools[1].clone()),
            work(workers[0].clone()),
            work(workers[1].clone()),
        );
        match (left, right) {
            (Some(0), None) | (None, Some(0)) => free += 1,
            (Some(60), None) | (None, Some(60)) => refunded += 1,
            other => panic!("round {round}: {other:?}"),
        }
        assert_eq!(
            player.metal_in_goods_and_orders(&client, &database).await,
            RICH,
            "round {round}"
        );
        // The last pass of the workers can have begun before the mine was over.
        database.process_due_gameplay_queues(10).await.unwrap();
        let planet = player.planet(&database).await;
        assert_eq!(planet.buildings["metal_mine"], mine + 1);
        assert_eq!(planet.buildings["solar_plant"], plant);
        assert_eq!(
            planet.metal,
            RICH - 60 * i64::from(mine + 1),
            "round {round}"
        );
    }
    // How often each happens depends on the machine. The next test decides it.
    println!("cancelled before the start {free}, after it {refunded}");
}

/// The same with the order of events held by locks: free before the start,
/// refunded after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_that_waits_behind_the_start_of_a_building_is_refunded() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let mut holder = db.client().await;
    let player = rich_player(&db, &client, "Waiter").await;
    let (database, worker) = (db.database(), db.database());
    let (mut free, mut refunded) = (0, 0);
    for round in 0..20 {
        let worker_first = round % 2 == 0;
        let mine = player.planet(&database).await.buildings["metal_mine"];
        let active = player
            .build(&database, "metal_mine", mine + 1, 0)
            .await
            .unwrap();
        let waiting = player
            .build(&database, "solar_plant", 1, 1_000)
            .await
            .unwrap();
        assert_eq!(waiting.status, "waiting");
        let work = {
            let worker = worker.clone();
            async move { worker.process_due_gameplay_queues(10).await.unwrap().failed }
        };
        let cancel = {
            let (pool, user, id) = (database.clone(), player.user.clone(), waiting.id.clone());
            async move {
                pool.gameplay_cancel_order(GameplayCompletionKind::Building, &user, None, &id)
                    .await
                    .unwrap()
                    .metal
            }
        };
        let (failed, returned) = if worker_first {
            wait_in_turn(&client, &mut holder, &player, work, cancel).await
        } else {
            let (returned, failed) =
                wait_in_turn(&client, &mut holder, &player, cancel, work).await;
            (failed, returned)
        };
        assert_eq!(failed, 0);
        // Only a worker that was first, and did not give up after two seconds,
        // has started and charged the plant.
        let status = format!(
            "SELECT status::TEXT FROM construction_queue WHERE id = {}",
            active.id
        );
        if worker_first && text(&client, &status).await == "completed" {
            assert_eq!(returned, 60, "round {round}");
            refunded += 1;
        } else {
            assert_eq!(returned, 0, "round {round}");
            free += 1;
        }
        database.process_due_gameplay_queues(10).await.unwrap();
        // The stored rows say why, should an order be left.
        let left = "SELECT COALESCE(json_agg(q)::TEXT || clock_timestamp()::TEXT, '')
                    FROM construction_queue q WHERE status IN ('queued', 'waiting')";
        let left = text(&client, left).await;
        assert_eq!(left, "", "round {round}, worker first: {worker_first}");
        let planet = player.planet(&database).await;
        assert_eq!(planet.buildings["metal_mine"], mine + 1);
        assert_eq!(planet.buildings["solar_plant"], 0);
        assert_eq!(
            planet.metal,
            RICH - 60 * i64::from(mine + 1),
            "round {round}"
        );
    }
    assert!(free > 0 && refunded > 0, "{free} free, {refunded} refunded");
}

#[tokio::test]
async fn specialist_ships_are_delivered_once_to_the_planet() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    database.gameplay_repository_ready().await.unwrap();
    let player = rich_player(&db, &client, "Specialist").await;
    for unit in [Unit::Excavator, Unit::Salvager, Unit::Surveyor] {
        player.order(&database, unit, 2, 60).await.unwrap();
        pass_time(&client, "shipyard_queue", 75.0).await;
        let done = database.process_due_gameplay_queues(5).await.unwrap();
        assert_eq!(done.completions.len(), 1);
        assert_eq!(player.planet(&database).await.ships[unit.key()], 2);
    }
    assert!(database
        .process_due_gameplay_queues(5)
        .await
        .unwrap()
        .completions
        .is_empty());
}
