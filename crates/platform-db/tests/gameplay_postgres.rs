use game_economy::Unit;
use platform_db::{
    lower_score_for_units, AccountCreateInput, Database, GameplayCompletionKind, GameplayPlanetRow,
    GameplayQueueInput, GameplayQueueRow, GameplayWriteError,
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
             WHEN (NEW.name = 'New Terra')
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
    assert_eq!(
        database
            .gameplay_profile_meta_for_user(&first.id)
            .await
            .unwrap()
            .unwrap()
            .rank,
        1
    );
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
        (33..=34).contains(&offline.metal),
        "one offline hour should materialize one level-one mine: {offline:?}"
    );
    assert_eq!(offline.crystal, 0);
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
    assert!((33..=34).contains(&once.metal));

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
    assert_eq!(after_deduction.metal, 940);
    assert_eq!(after_deduction.crystal, 985);
    let accrual_restart = db.database();
    let after_restart = accrual_restart
        .gameplay_planet_for_user(&accrual_account.id, &accrual_planet.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after_restart.metal, 940);
    assert_eq!(after_restart.crystal, 985);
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
    assert_eq!(
        text(&client, "SELECT message FROM notifications").await,
        "3 x Rocket Launcher finished."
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
    assert_eq!(waiting.finishes_in_seconds, 1_400);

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
    let queue = database
        .gameplay_shipyard_queue_for_user(&player.user)
        .await
        .unwrap();
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].id, waiting.id);
    assert_eq!(queue[0].status, "queued");
    assert!((398..=400).contains(&queue[0].finishes_in_seconds));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn waiting_orders_are_limited_and_follow_without_a_gap() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    let player = rich_player(&db, &client, "Planner").await;
    let mut last = None;
    for _ in 0..11 {
        last = Some(
            player
                .order(&database, Unit::RocketLauncher, 1, 100)
                .await
                .unwrap(),
        );
    }
    let last = last.unwrap();
    assert_eq!(last.finishes_in_seconds, 1_100);
    let before = player.planet(&database).await.metal;
    assert!(matches!(
        player.order(&database, Unit::RocketLauncher, 1, 100).await,
        Err(GameplayWriteError::Conflict(_))
    ));
    assert!(matches!(
        player
            .order(&database, Unit::RocketLauncher, 100_001, 100)
            .await,
        Err(GameplayWriteError::Invalid(_))
    ));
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
    assert!((45..=50).contains(&queue[0].finishes_in_seconds));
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
        match result {
            Ok(_) => cancelled += 1,
            Err(GameplayWriteError::Conflict(_)) => completed += 1,
            Err(other) => panic!("{other:?}"),
        }

        let planet = player.planet(&database).await;
        let spent = i64::from(planet.buildings["metal_mine"]) * 60
            + planet.defences["rocket_launcher"] * 2_000;
        assert_eq!(planet.metal + spent, RICH, "round {round}");
        assert_eq!(
            player.military_score(&database).await,
            planet.defences["rocket_launcher"] * 2
        );
    }
    println!("completed {completed}, cancelled {cancelled}");
    assert!(completed > 0 && cancelled > 0, "both outcomes must occur");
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
    let mut client = db.client().await;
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
