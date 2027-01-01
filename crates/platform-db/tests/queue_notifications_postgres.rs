//! Queue wakeups must reflect committed scheduling changes only.

use std::future::poll_fn;
use std::time::Duration;

use platform_testkit::TestDatabase;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio_postgres::{AsyncMessage, Client, NoTls, Notification};

// A second channel gives a deterministic end to each batch. Checking for
// silence with a short timeout would be ambiguous on a busy CI runner.
async fn expect_wakeups(
    listener: &Client,
    events: &mut UnboundedReceiver<Notification>,
    count: usize,
) {
    listener
        .batch_execute("NOTIFY queue_test_barrier")
        .await
        .unwrap();
    let mut received = 0;
    loop {
        let message = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("notification barrier timed out")
            .expect("listener disconnected");
        if message.channel() == "queue_test_barrier" {
            break;
        }
        assert_eq!(message.channel(), "universus_queue_changed");
        assert_eq!(message.payload(), "");
        received += 1;
    }
    assert_eq!(received, count);
}

#[tokio::test]
async fn queue_changed_notifies_only_committed_schedule_changes() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    sql.batch_execute(include_str!(
        "../../../database/sql/steps/467_queue_changed.sql"
    ))
    .await
    .expect("reapply queue notification triggers");
    sql.batch_execute(
        "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Builder', 'builder@example.test', 'hash', 1);
         INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT id, 1, 'Home', 1, 1, 1 FROM users WHERE username = 'Builder';",
    )
    .await
    .unwrap();

    let (listener, mut connection) = tokio_postgres::connect(&db.connection_url(), NoTls)
        .await
        .unwrap();
    let (tx, mut events) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        while let Some(message) = poll_fn(|cx| connection.poll_message(cx)).await {
            if let AsyncMessage::Notification(event) = message.unwrap() {
                tx.send(event).unwrap();
            }
        }
    });
    listener
        .batch_execute("LISTEN universus_queue_changed; LISTEN queue_test_barrier")
        .await
        .unwrap();

    for (queue, insert) in [
        ("construction_queue", "INSERT INTO construction_queue (planet_id, building_type, level,
            start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status, paid, location_type)
         SELECT id, 'metal_mine', 1, now(), now()+interval '1 hour', 60, 15, 0, 'queued', TRUE, 'planet'
         FROM planets WHERE name='Home'"),
        ("research_queue", "INSERT INTO research_queue (user_id, planet_id, research_type, level,
            start_time, end_time, metal_cost, crystal_cost, deuterium_cost, status)
         SELECT user_id, id, 'energy_technology', 1, now(), now()+interval '1 hour', 0, 800, 400, 'queued'
         FROM planets WHERE name='Home'"),
        ("shipyard_queue", "INSERT INTO shipyard_queue (planet_id, unit_type, quantity, start_time,
            end_time, next_unit_at, metal_cost, crystal_cost, deuterium_cost, status, location_type)
         SELECT id, 'light_fighter', 2, now(), now()+interval '1 hour', now()+interval '30 minutes',
            6000, 2000, 0, 'queued', 'planet' FROM planets WHERE name='Home'"),
    ] {
        sql.batch_execute("BEGIN").await.unwrap();
        sql.batch_execute(insert).await.unwrap();
        expect_wakeups(&listener, &mut events, 0).await;
        sql.batch_execute("COMMIT").await.unwrap();
        expect_wakeups(&listener, &mut events, 1).await;

        sql.batch_execute(&format!(
            "BEGIN; DELETE FROM {queue}; ROLLBACK;
             UPDATE {queue} SET end_time=end_time, next_attempt_at=next_attempt_at;
             DELETE FROM {queue} WHERE FALSE;"
        )).await.unwrap();
        expect_wakeups(&listener, &mut events, 0).await;
        if queue == "shipyard_queue" {
            sql.batch_execute("UPDATE shipyard_queue SET next_unit_at = next_unit_at + interval '1 minute'").await.unwrap();
            expect_wakeups(&listener, &mut events, 1).await;
        }
        for change in [
            "end_time=end_time+interval '1 minute'",
            "next_attempt_at=now()+interval '5 seconds'",
            "paused_at=now()",
        ] {
            sql.batch_execute(&format!("UPDATE {queue} SET {change}")).await.unwrap();
            expect_wakeups(&listener, &mut events, 1).await;
        }
        // Multiple schedule changes in one transaction require only one wakeup.
        sql.batch_execute(&format!(
            "BEGIN; UPDATE {queue} SET status='cancelled';
             UPDATE {queue} SET next_attempt_at=NULL; COMMIT;"
        )).await.unwrap();
        expect_wakeups(&listener, &mut events, 1).await;
        sql.batch_execute(&format!("DELETE FROM {queue}")).await.unwrap();
        expect_wakeups(&listener, &mut events, 1).await;
    }
    drop(listener);
    task.await.unwrap();
}

#[tokio::test]
async fn queue_changed_wakes_live_journal_after_commit() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let database = db.database();
    let mut reader = database.watch_live_journal();
    let wait = Duration::from_secs(10);
    tokio::time::timeout(wait, reader.changed())
        .await
        .unwrap()
        .unwrap();
    assert!(*reader.borrow_and_update());
    sql.batch_execute(
        "BEGIN; INSERT INTO live_events (universe_id, event_type) VALUES (1,'test.changed')",
    )
    .await
    .unwrap();
    assert!(!reader.has_changed().unwrap());
    sql.batch_execute("COMMIT").await.unwrap();
    tokio::time::timeout(wait, reader.changed())
        .await
        .unwrap()
        .unwrap();
    assert!(*reader.borrow_and_update());
}
