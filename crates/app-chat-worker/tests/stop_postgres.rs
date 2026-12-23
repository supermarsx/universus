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
             VALUES (101, 'Ended', 'a@example.test', '!', 1);
             INSERT INTO chat_restrictions (user_id, restriction_type, reason, expires_at)
             VALUES (101, 'mute', 'over', now() - interval '1 minute');",
        )
        .await
        .unwrap();
    let held = db.hold("chat_restrictions").await;
    let url = db.connection_url();
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-chat-worker"),
        &[("DATABASE_URL", &url)],
    );
    held.somebody_waits().await;
    program.tell_to_stop();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(program.runs(), "it left its work");
    held.release().await;
    program.ends_within(Duration::from_secs(3)).await;
    let left: i64 = client
        .query_one("SELECT COUNT(*) FROM chat_restrictions", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
}
