//! The worker is told to stop while it waits for the database (WRK-005). What it
//! does can be broken off at any point; that a move goes on in the next process
//! is tested in `moved_during_play_postgres.rs`.
#![cfg(unix)] // the signal exists nowhere else

use std::time::Duration;

use platform_testkit::{free_port, Program, TestDatabase};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_work_that_can_be_broken_off_does_not_hold_it_up() {
    let db = TestDatabase::create().await;
    let held = db.hold("shard_servers").await;
    let (url, port) = (db.connection_url(), free_port().to_string());
    let steps = concat!(env!("CARGO_MANIFEST_DIR"), "/../../database/sql/steps");
    let start = || {
        Program::start(
            env!("CARGO_BIN_EXE_app-sharding-worker"),
            &[
                ("DATABASE_URL", &url),
                ("SHARDING_WORKER_HEALTH_PORT", &port),
                ("MIGRATION_SQL_DIR", steps),
            ],
        )
    };
    let mut program = start();
    held.somebody_waits().await;
    program.tell_to_stop();
    program.ends_within(Duration::from_secs(3)).await;
    held.release().await;

    let client = db.client().await;
    let _next = start();
    for _ in 0..300 {
        let known: i64 = client
            .query_one("SELECT COUNT(*) FROM shard_servers", &[])
            .await
            .unwrap()
            .get(0);
        if known > 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the next one did not do the work");
}
