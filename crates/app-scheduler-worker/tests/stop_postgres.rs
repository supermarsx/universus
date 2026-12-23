//! The scheduler is told to stop while a job runs (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use std::time::Duration;

use platform_testkit::{Program, TestDatabase};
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
