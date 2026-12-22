//! A fleet that something disturbs for a moment still arrives on time.

mod fleet_support;

use std::time::{Duration, Instant};

use fleet_support::World;
use tokio_postgres::Client;

/// A transport on its way that is due, and its id.
async fn due_transport(world: &World) -> i32 {
    world
        .stock(world.attacker.planet_id, "large_cargo = 100")
        .await;
    let mut input = world.mission("late", "transport", "planet", &[("large_cargo", 5)]);
    input.cargo_metal = 1_000;
    let fleet = world.launch(input).await.unwrap();
    world.make_due().await;
    fleet.id.parse().unwrap()
}

/// Until somebody waits for a lock.
async fn somebody_waits(client: &Client, how_many: i64) {
    let limit = Instant::now() + Duration::from_secs(10);
    loop {
        let waiting: i64 = client
            .query_one(
                "SELECT COUNT(*) FROM pg_stat_activity
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        if waiting >= how_many {
            return;
        }
        assert!(Instant::now() < limit, "nobody waits");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn facts(world: &World, fleet: i32) -> (String, i32, bool) {
    let row = world
        .client
        .query_one(
            "SELECT status, failed_attempts, retry_at IS NULL AS on_time FROM fleets WHERE id = $1",
            &[&fleet],
        )
        .await
        .unwrap();
    (
        row.get("status"),
        row.get("failed_attempts"),
        row.get("on_time"),
    )
}

/// Somebody else locks the player and then the fleet, the arrival the fleet and
/// then the player. One of the two is ended by the database.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_arrival_that_loses_a_deadlock_is_tried_again_at_once() {
    let world = World::create().await;
    let fleet = due_transport(&world).await;
    let other = world.db.client().await;
    // Never the one that is ended.
    other
        .batch_execute(&format!(
            "SET deadlock_timeout = '20s'; BEGIN;
             SELECT 1 FROM users WHERE id = {} FOR UPDATE",
            world.attacker.user_id
        ))
        .await
        .unwrap();
    let start = Instant::now();
    let database = world.db.database();
    let tick = tokio::spawn(async move {
        database
            .process_due_fleet_missions("test-worker", 100, 30)
            .await
            .unwrap()
    });
    somebody_waits(&world.client, 1).await;
    other
        .batch_execute(&format!(
            "SELECT 1 FROM fleets WHERE id = {fleet} FOR UPDATE; COMMIT"
        ))
        .await
        .unwrap();
    let result = tick.await.unwrap();
    assert_eq!(result.errors, Vec::<String>::new());
    assert_eq!((result.arrivals, result.failed), (1, 0));
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(
        facts(&world, fleet).await,
        ("returning".to_string(), 0, true)
    );
}

/// The clock of the database can step back a little, and an alliance attack can
/// be put off, after the fleet was claimed. It must not stay claimed until the
/// lease runs out, which also counted as a lost attempt: a minute in all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_claimed_fleet_that_is_not_due_yet_is_not_put_aside() {
    for (put_off, arrives_in_the_same_tick) in [("300 milliseconds", true), ("4 seconds", false)] {
        let world = World::create().await;
        let fleet = due_transport(&world).await;
        let other = world.db.client().await;
        other
            .batch_execute(&format!(
                "BEGIN; SELECT 1 FROM planets WHERE id = {} FOR UPDATE",
                world.defender.planet_id
            ))
            .await
            .unwrap();
        let database = world.db.database();
        let tick = tokio::spawn(async move {
            database
                .process_due_fleet_missions("test-worker", 100, 30)
                .await
                .unwrap()
        });
        // It is claimed, and waits for the planet.
        somebody_waits(&world.client, 1).await;
        world
            .client
            .batch_execute(&format!(
                "SET session_replication_role = 'replica';
                 UPDATE fleets SET phase_due_at = clock_timestamp() + INTERVAL '{put_off}';
                 SET session_replication_role = 'origin'"
            ))
            .await
            .unwrap();
        other.batch_execute("COMMIT").await.unwrap();
        let result = tick.await.unwrap();
        assert_eq!(result.arrivals == 1, arrives_in_the_same_tick, "{put_off}");
        if !arrives_in_the_same_tick {
            tokio::time::sleep(Duration::from_millis(4_100)).await;
            assert_eq!(world.tick().await.arrivals, 1, "as soon as it is due");
        }
        assert_eq!(
            facts(&world, fleet).await,
            ("returning".to_string(), 0, true)
        );
    }
}

/// Staff see a fleet that is held back, with the kind of cause.
#[tokio::test(flavor = "multi_thread")]
async fn a_fleet_that_is_held_back_is_listed_with_its_cause() {
    let world = World::create().await;
    let fleet = due_transport(&world).await;
    assert_eq!(world.database.delayed_fleets(None).await.unwrap(), []);
    world
        .client
        .batch_execute(
            "CREATE FUNCTION refuse() RETURNS TRIGGER LANGUAGE plpgsql AS
                $$ BEGIN RAISE EXCEPTION 'injected fault'; END $$;
             CREATE TRIGGER refuse BEFORE INSERT ON notifications
                FOR EACH ROW EXECUTE FUNCTION refuse();",
        )
        .await
        .unwrap();
    let result = world.tick().await;
    assert_eq!(result.failed, 1);
    assert!(result.errors[0].contains("injected fault"), "{result:?}");
    let delayed = world.database.delayed_fleets(None).await.unwrap();
    assert_eq!(delayed.len(), 1);
    assert_eq!(
        (delayed[0].fleet_id, delayed[0].failed_attempts),
        (fleet, 1)
    );
    assert_eq!(delayed[0].reason, "resolution_failed");
    assert!(delayed[0].next_attempt_at_unix.is_some());
}

/// Every attempt ends in a deadlock. That counts as no failure, so the fleet is
/// never given up, but staff see it, also while they wait for a merge.
#[tokio::test(flavor = "multi_thread")]
async fn a_fleet_that_always_meets_a_deadlock_is_seen_after_a_minute() {
    let world = World::create().await;
    let fleet = due_transport(&world).await;
    world
        .client
        .batch_execute(
            "CREATE FUNCTION deadlock() RETURNS TRIGGER LANGUAGE plpgsql AS
                $$ BEGIN RAISE EXCEPTION 'injected' USING ERRCODE = '40P01'; END $$;
             CREATE TRIGGER deadlock BEFORE INSERT ON notifications
                FOR EACH ROW EXECUTE FUNCTION deadlock();",
        )
        .await
        .unwrap();
    let overdue = |since: &'static str| {
        let client = &world.client;
        async move {
            client
                .batch_execute(&format!(
                    "SET session_replication_role = 'replica';
                     UPDATE fleets SET departed_at = departed_at - INTERVAL '1 hour',
                         phase_due_at = clock_timestamp() - INTERVAL '{since}';
                     SET session_replication_role = 'origin'"
                ))
                .await
                .unwrap();
        }
    };
    let stuck = || async {
        let id = world.universe_id;
        let landing = world.database.universe_landing(id, id).await.unwrap();
        (landing.fleets, landing.stuck_fleets)
    };
    overdue("30 seconds").await;
    for _ in 0..6 {
        let result = world.tick().await;
        assert_eq!((result.arrivals, result.failed), (0, 0), "{result:?}");
    }
    assert_eq!(world.database.delayed_fleets(None).await.unwrap(), []);
    assert_eq!(stuck().await, (1, 0));

    overdue("61 seconds").await;
    world.tick().await;
    let delayed = world.database.delayed_fleets(None).await.unwrap();
    assert_eq!(delayed.len(), 1);
    assert_eq!(
        (
            delayed[0].fleet_id,
            delayed[0].failed_attempts,
            delayed[0].reason.as_str()
        ),
        (fleet, 0, "overdue")
    );
    assert_eq!(stuck().await, (1, 1));

    world
        .client
        .batch_execute("DROP TRIGGER deadlock ON notifications")
        .await
        .unwrap();
    assert_eq!(world.tick().await.arrivals, 1);
    assert_eq!(world.database.delayed_fleets(None).await.unwrap(), []);
    assert_eq!(stuck().await, (1, 0));
}
