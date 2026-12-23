//! The worker is told to stop in the middle of a cycle (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use std::time::Duration;

use platform_testkit::{Program, TestDatabase};

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_the_cycle_under_way_is_finished() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash, universe_id)
             VALUES (101, 'Reader', 'a@example.test', '!', 1);
             INSERT INTO notifications (user_id, notification_type_id, title, message, expires_at)
             SELECT 101, (SELECT min(id) FROM notification_types), 'old', 'x',
                    now() - interval '1 minute'
             FROM generate_series(1, 30);",
        )
        .await
        .unwrap();
    let held = db.hold("notifications").await;
    let url = db.connection_url();
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-notifications-worker"),
        &[("DATABASE_URL", &url), ("NOTIFICATION_BATCH_SIZE", "10")],
    );
    held.somebody_waits().await;
    program.tell_to_stop();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(program.runs(), "it left its work");
    held.release().await;
    program.ends_within(Duration::from_secs(3)).await;
    let left: i64 = client
        .query_one("SELECT COUNT(*) FROM notifications", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
}
