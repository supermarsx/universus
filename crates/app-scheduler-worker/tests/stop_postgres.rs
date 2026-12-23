//! The scheduler is told to stop while a job runs (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

mod support;

use std::time::Duration;

use platform_db::{FleetLaunchInput, FleetSourceKind};
use platform_testkit::{Program, TestDatabase};
use support::{serve_gateway, Player};
use tokio::time::{sleep, Instant};
use tokio_postgres::Client;

fn start(db: &TestDatabase) -> Program {
    Program::start(
        env!("CARGO_BIN_EXE_app-scheduler-worker"),
        &[
            ("DATABASE_URL", &db.connection_url()),
            ("SCHED_TASK_LEASE_SECS", "5"),
            // Only its first run counts here.
            ("ADS_INTERVAL_SECS", "86400"),
        ],
    )
}

/// State of the job whose table is held, and how often it was begun.
async fn job(client: &Client) -> (String, i64) {
    let row = client
        .query_one(
            "SELECT status, fence FROM scheduled_tasks
             WHERE task_type = 'scheduler.ads' ORDER BY id LIMIT 1",
            &[],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1))
}

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_the_job_in_hand_is_finished_and_no_other_is_begun() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let held = db.hold("ad_views").await;
    let mut program = start(&db);
    held.somebody_waits().await;
    program.tell_to_stop();
    sleep(Duration::from_secs(2)).await;
    assert!(program.runs(), "it left its work");
    let begun = "SELECT COUNT(*) FROM scheduled_tasks";
    let before: i64 = client.query_one(begun, &[]).await.unwrap().get(0);
    sleep(Duration::from_secs(3)).await;
    held.release().await;
    program.ends_within(Duration::from_secs(3)).await;
    assert_eq!(job(&client).await, ("completed".to_string(), 1));
    let after: i64 = client.query_one(begun, &[]).await.unwrap().get(0);
    assert_eq!(after, before, "it began something new");
    let left: i64 = client
        .query_one(
            "SELECT COUNT(*) FROM scheduled_tasks WHERE status = 'running'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_job_that_takes_too_long_is_left_to_the_next_scheduler() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let held = db.hold("ad_views").await;
    let mut program = start(&db);
    held.somebody_waits().await;
    program.tell_to_stop();
    program.ends_within(Duration::from_secs(16)).await;
    assert!(!held.is_waited_for().await, "its query still runs");
    assert_eq!(job(&client).await, ("running".to_string(), 1));
    held.release().await;

    let _next = start(&db);
    let begun = Instant::now();
    while job(&client).await.0 != "completed" {
        assert!(begun.elapsed() < Duration::from_secs(60), "nobody did it");
        sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(job(&client).await.1, 2);
}

/// More than a scheduler has in hand and has claimed for later.
const PLACES: i32 = 80;
const FLEETS_TO_EACH: i32 = 2;
const STARTED: &str = "resolution_started_at IS NOT NULL";
const CLAIMED: &str = "resolution_owner IS NOT NULL";
const ARRIVED: &str = "arrival_resolved_at IS NOT NULL";

/// Every colony has sent its two ships to the next one, and all are overdue.
async fn many_fleets(db: &TestDatabase, client: &Client) {
    let base = serve_gateway(db).await;
    let player = Player::register(&base, client, "Admiral").await;
    client
        .batch_execute(&format!(
            "INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = {};
             INSERT INTO planets (user_id, name, galaxy, system, position, universe_id,
                                  deuterium, small_cargo)
             SELECT {}, 'Colony', 1, 100 + n, 9, (SELECT universe_id FROM planets WHERE id = {}),
                    10000, {FLEETS_TO_EACH}
             FROM generate_series(1, {PLACES}) AS n",
            PLACES * FLEETS_TO_EACH,
            player.id,
            player.planet_id
        ))
        .await
        .unwrap();
    let colonies = client
        .query(
            "SELECT id, universe_id FROM planets WHERE name = 'Colony' ORDER BY system",
            &[],
        )
        .await
        .unwrap();
    let database = db.database();
    for number in 0..PLACES * FLEETS_TO_EACH {
        let (from, to) = (number % PLACES, (number + 1) % PLACES);
        let origin: i32 = colonies[from as usize].get("id");
        // Not over HTTP, which allows fewer flights in an hour.
        database
            .launch_fleet(FleetLaunchInput {
                user_id: player.id.to_string(),
                universe_id: colonies[0].get("universe_id"),
                command_id: format!("deploy-{number}"),
                mission_type: "deploy".to_string(),
                source_kind: FleetSourceKind::Planet,
                origin_planet_id: origin.to_string(),
                origin_moon_id: None,
                target_kind: "planet".to_string(),
                target_galaxy: 1,
                target_system: 101 + to,
                target_position: 9,
                acs_group_id: None,
                ships: [("small_cargo".to_string(), 1)].into(),
                cargo_metal: 0,
                cargo_crystal: 0,
                cargo_deuterium: 0,
                speed_percent: 100,
                hold_seconds: 0,
            })
            .await
            .unwrap();
    }
    client
        .batch_execute(
            "SET session_replication_role = 'replica';
             UPDATE fleets SET departed_at = moment - INTERVAL '1 hour', arrives_at = moment,
                 unadjusted_arrives_at = moment, returns_at = moment, phase_due_at = moment
             FROM (SELECT id AS fleet, now() - INTERVAL '1 hour' + id * INTERVAL '1 second'
                          AS moment FROM fleets) AS due
             WHERE fleet = id;
             SET session_replication_role = 'origin';",
        )
        .await
        .unwrap();
}

fn start_for_fleets(db: &TestDatabase) -> Program {
    Program::start(
        env!("CARGO_BIN_EXE_app-scheduler-worker"),
        &[
            ("DATABASE_URL", &db.connection_url()),
            ("SCHED_TASK_LEASE_SECS", "5"),
            ("FLEET_SCHEDULER_INTERVAL_SECS", "1"),
        ],
    )
}

async fn fleets(client: &Client, which: &str) -> Vec<i32> {
    client
        .query(
            &format!("SELECT id FROM fleets WHERE {which} ORDER BY id"),
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

/// Nobody can land on a planet until this ends.
async fn close_all_planets(db: &TestDatabase) -> Client {
    let lock = db.client().await;
    lock.batch_execute("BEGIN; SELECT id FROM planets ORDER BY id FOR UPDATE")
        .await
        .unwrap();
    lock
}

/// The fleets that the scheduler has in hand, once no others are added.
async fn in_hand(client: &Client) -> Vec<i32> {
    let begun = Instant::now();
    let mut before = Vec::new();
    loop {
        assert!(begun.elapsed() < Duration::from_secs(60), "{before:?}");
        sleep(Duration::from_secs(1)).await;
        let started = fleets(client, STARTED).await;
        if started.len() >= 16 && started == before {
            return started;
        }
        before = started;
    }
}

async fn until_arrived(client: &Client, count: usize) {
    let begun = Instant::now();
    while fleets(client, ARRIVED).await.len() < count {
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "they do not arrive"
        );
        sleep(Duration::from_millis(5)).await;
    }
}

/// Every ship is on its colony once, and none came before an earlier one.
async fn assert_all_once_and_in_order(client: &Client) {
    until_arrived(client, (PLACES * FLEETS_TO_EACH) as usize).await;
    let wrong = client
        .query(
            "SELECT system, small_cargo::BIGINT FROM planets
             WHERE position = 9 AND name = 'Colony' AND small_cargo <> $1",
            &[&i64::from(FLEETS_TO_EACH)],
        )
        .await
        .unwrap();
    assert!(wrong.is_empty(), "ships on the colonies: {wrong:?}");
    let overtaken = client
        .query(
            "SELECT later.id FROM fleets AS later JOIN fleets AS earlier
               ON earlier.target_planet_id = later.target_planet_id
              AND earlier.phase_due_at < later.phase_due_at
             WHERE later.arrival_resolved_at <= earlier.arrival_resolved_at",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect::<Vec<i32>>();
    assert!(overtaken.is_empty(), "came before another: {overtaken:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_fleets_in_hand_arrive_and_no_others_are_taken() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    many_fleets(&db, &client).await;
    let closed = close_all_planets(&db).await;
    let mut program = start_for_fleets(&db);
    let started = in_hand(&client).await;
    assert!(
        fleets(&client, CLAIMED).await.len() > started.len(),
        "nothing was claimed for later"
    );
    program.tell_to_stop();
    sleep(Duration::from_secs(2)).await;
    assert!(program.runs(), "it left its work");
    // Those that had not begun are free for the next scheduler at once. One in
    // hand is given back, too, if it cannot get at its planet for some seconds.
    let kept = fleets(&client, CLAIMED).await;
    assert!(!kept.is_empty());
    assert!(kept.iter().all(|fleet| started.contains(fleet)), "{kept:?}");
    closed.batch_execute("ROLLBACK").await.unwrap();
    program.ends_within(Duration::from_secs(5)).await;
    let arrived = fleets(&client, ARRIVED).await;
    assert!(!arrived.is_empty(), "nothing in hand was finished");
    assert!(
        arrived.iter().all(|fleet| kept.contains(fleet)),
        "{arrived:?}"
    );
    assert!(fleets(&client, CLAIMED).await.is_empty());

    // Told again while nothing holds it up, wherever it is by then.
    let mut second = start_for_fleets(&db);
    until_arrived(&client, started.len() + 5).await;
    second.tell_to_stop();
    second.ends_within(Duration::from_secs(12)).await;
    assert!(fleets(&client, CLAIMED).await.is_empty());

    let _third = start_for_fleets(&db);
    assert_all_once_and_in_order(&client).await;
    assert!(fleets(&client, "failed_attempts > 0").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_fleets_that_take_too_long_arrive_once_with_the_next_scheduler() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    many_fleets(&db, &client).await;
    let closed = close_all_planets(&db).await;
    let mut program = start_for_fleets(&db);
    let started = in_hand(&client).await;
    program.tell_to_stop();
    program.ends_within(Duration::from_secs(16)).await;
    assert!(fleets(&client, ARRIVED).await.is_empty());
    assert_eq!(
        fleets(&client, STARTED).await,
        started,
        "left to their lease"
    );
    closed.batch_execute("ROLLBACK").await.unwrap();

    let _next = start_for_fleets(&db);
    assert_all_once_and_in_order(&client).await;
}
