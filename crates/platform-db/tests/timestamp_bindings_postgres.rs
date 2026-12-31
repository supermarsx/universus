use platform_db::{
    active_chat_mutes, set_chat_mute, CrossServerMessageCreateInput, ScheduledTaskCreateInput,
};
use platform_testkit::TestDatabase;
use tokio::time::{sleep, Duration};

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

async fn expire_scheduler_lease(db: &TestDatabase, task_id: i64) {
    let client = db.client().await;
    assert_eq!(
        client
            .execute(
                "UPDATE scheduled_tasks SET lease_until = now() - INTERVAL '1 second' WHERE id = $1",
                &[&task_id],
            )
            .await
            .expect("expire claimed scheduler lease"),
        1
    );
}

#[tokio::test]
async fn concurrent_polls_claim_each_due_task_once_and_respect_type_filters() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let mut ids = Vec::new();
    for kind in ["other", "work", "work"] {
        let task = database
            .enqueue_scheduled_task(ScheduledTaskCreateInput {
                task_type: kind.to_owned(),
                payload: serde_json::json!({}),
                run_at_unix: unix_timestamp() - 1,
                task_key: None,
            })
            .await
            .expect("enqueue");
        ids.push(task.id);
    }
    let (a, b) = tokio::join!(
        database.claim_due_scheduled_tasks_of("a", &["work"], 1, 30),
        database.claim_due_scheduled_tasks_of("b", &["work"], 1, 30)
    );
    let mut claimed = Vec::new();
    for (owner, result) in [("a", a), ("b", b)] {
        let rows = result.expect("claim");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].lease_owner.as_deref(), Some(owner));
        claimed.push(rows[0].id);
    }
    claimed.sort_unstable();
    assert_eq!(claimed, ids[1..]);
    let rest = database
        .claim_due_scheduled_tasks("c", 3, 30)
        .await
        .expect("claim remaining tasks");
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].id, ids[0]);
}

/// Exercises every dynamic SQL path that converts an i64 Unix timestamp or
/// duration into PostgreSQL temporal types, on the migrated schema.
#[tokio::test]
async fn bigint_timestamp_bindings_support_durable_scheduler_shard_and_chat_lifecycles() {
    let db = TestDatabase::create().await;
    let database = db.database();

    let now = unix_timestamp();
    let scheduled = database
        .enqueue_scheduled_task(ScheduledTaskCreateInput {
            task_type: "scheduler.binding_test".to_string(),
            payload: serde_json::json!({"contract": "bigint-epoch"}),
            run_at_unix: now - 1,
            task_key: Some("scheduler-binding-test".to_string()),
        })
        .await
        .expect("enqueue i64 epoch without float inference");
    assert_eq!(scheduled.run_at_unix, now - 1);

    let claimed = database
        .claim_due_scheduled_tasks("scheduler-binding-worker", 1, 7)
        .await
        .expect("claim with an i64 lease duration")
        .pop()
        .expect("due scheduled task");
    assert_eq!(claimed.id, scheduled.id);
    assert_eq!(claimed.status, "running");
    assert_eq!(
        claimed.lease_owner.as_deref(),
        Some("scheduler-binding-worker")
    );
    assert!(claimed
        .lease_until_unix
        .is_some_and(|lease| lease >= now + 5));

    expire_scheduler_lease(&db, claimed.id).await;
    let rolled_over = database
        .claim_due_scheduled_tasks("scheduler-binding-rollover", 1, 7)
        .await
        .expect("re-claim scheduler task after lease expiry")
        .pop()
        .expect("rolled-over scheduled task");
    assert_eq!(rolled_over.id, scheduled.id);
    assert_eq!(
        rolled_over.lease_owner.as_deref(),
        Some("scheduler-binding-rollover")
    );
    assert!(!database
        .complete_scheduled_task_for_owner(rolled_over.id, "scheduler-binding-worker")
        .await
        .expect("stale owner completion is rejected"));
    assert!(!database
        .fail_scheduled_task_for_owner(
            rolled_over.id,
            "scheduler-binding-worker",
            "stale failure",
            1,
            3,
        )
        .await
        .expect("stale owner failure is rejected"));
    assert!(database
        .fail_scheduled_task_for_owner(
            rolled_over.id,
            "scheduler-binding-rollover",
            "retry me",
            1,
            3,
        )
        .await
        .expect("current lease owner persists an i64 retry delay"));
    sleep(Duration::from_millis(1_100)).await;
    let retried = database
        .claim_due_scheduled_tasks("scheduler-binding-retry", 1, 7)
        .await
        .expect("claim due scheduler retry")
        .pop()
        .expect("retry scheduled task");
    assert_eq!(retried.id, scheduled.id);
    assert_eq!(retried.attempt_count, 1);
    assert!(database
        .complete_scheduled_task_for_owner(retried.id, "scheduler-binding-retry")
        .await
        .expect("complete retried scheduled task"));

    let legacy = database
        .enqueue_scheduled_task(ScheduledTaskCreateInput {
            task_type: "scheduler.legacy_binding_test".to_string(),
            payload: serde_json::json!({}),
            run_at_unix: unix_timestamp() - 1,
            task_key: Some("scheduler-legacy-binding-test".to_string()),
        })
        .await
        .expect("enqueue legacy retry binding task");
    let legacy_claim = database
        .claim_due_scheduled_tasks("scheduler-legacy-worker", 1, 7)
        .await
        .expect("claim legacy binding task")
        .pop()
        .expect("legacy binding task");
    assert_eq!(legacy_claim.id, legacy.id);
    assert!(database
        .fail_scheduled_task(legacy.id, "legacy retry", 1, 3)
        .await
        .expect("legacy id-only retry also accepts an i64 delay"));

    let message = database
        .enqueue_cross_server_message(CrossServerMessageCreateInput {
            source_server_id: "source-a".to_string(),
            target_server_id: "target-b".to_string(),
            message_type: "binding.test".to_string(),
            payload: serde_json::json!({"sequence": 1}),
        })
        .await
        .expect("enqueue cross-server message");
    let claimed_message = database
        .claim_cross_server_messages("target-b", "shard-binding-worker", 1, 7)
        .await
        .expect("claim cross-server message with an i64 lease duration")
        .pop()
        .expect("queued cross-server message");
    assert_eq!(claimed_message.id, message.id);
    assert_eq!(claimed_message.status, "processing");
    assert!(database
        .fail_cross_server_message(
            claimed_message.id,
            "shard-binding-worker",
            "retry shard message",
            1,
            3
        )
        .await
        .expect("persist cross-server retry using an i64 delay"));
    sleep(Duration::from_millis(1_100)).await;
    let retried_message = database
        .claim_cross_server_messages("target-b", "shard-binding-retry", 1, 7)
        .await
        .expect("claim cross-server retry")
        .pop()
        .expect("retry cross-server message");
    assert_eq!(retried_message.id, message.id);
    assert_eq!(retried_message.attempt_count, 1);
    assert!(database
        .ack_cross_server_message(retried_message.id, "shard-binding-retry")
        .await
        .expect("acknowledge retried cross-server message"));

    // The migrated table has foreign keys, so the rows it names must exist.
    db.client()
        .await
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash) VALUES
                (41, 'RestrictedPlayer', 'restricted@example.test', '!test!'),
                (99, 'Moderator', 'moderator@example.test', '!test!');
             INSERT INTO chat_channels (id, channel_name, channel_type)
             VALUES (7, 'Binding channel', 'global')
             ON CONFLICT (id) DO NOTHING;",
        )
        .await
        .expect("seed chat restriction subjects");
    let expires_at = unix_timestamp() + 60;
    let mut staff = db.client().await;
    let transaction = staff.transaction().await.unwrap();
    set_chat_mute(
        &transaction,
        41,
        Some(7),
        "binding regression",
        Some(99),
        Some(expires_at),
    )
    .await
    .expect("store optional i64 chat expiry without float inference");
    let mutes = active_chat_mutes(&transaction, 41).await.unwrap();
    assert_eq!(mutes[0].expires_at_unix, Some(expires_at));
    transaction.commit().await.unwrap();
    assert_eq!(
        database
            .cleanup_expired_chat_restrictions(expires_at - 1)
            .await
            .expect("compare cleanup epoch using an i64 binding"),
        0
    );
    assert_eq!(
        database
            .cleanup_expired_chat_restrictions(expires_at)
            .await
            .expect("delete restriction at its exact i64 expiry"),
        1
    );
}

/// Every run of a job is a row, and some jobs run every second.
#[tokio::test]
async fn only_tasks_done_long_ago_are_forgotten() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO scheduled_tasks (task_type, payload, status, run_at, task_key)
             SELECT 'job', '{}', status, now() - age, status || age
             FROM UNNEST(ARRAY['completed', 'failed', 'queued', 'retry', 'running']) AS status,
                  UNNEST(ARRAY[INTERVAL '23 hours', INTERVAL '25 hours', INTERVAL '3 days']) AS age",
        )
        .await
        .unwrap();
    let database = db.database();
    assert_eq!(database.delete_old_scheduled_tasks(1).await, Ok(1));
    assert_eq!(database.delete_old_scheduled_tasks(100).await, Ok(1));
    assert_eq!(database.delete_old_scheduled_tasks(100).await, Ok(0));
    let left = "SELECT COUNT(*) FROM scheduled_tasks";
    assert_eq!(
        client.query_one(left, &[]).await.unwrap().get::<_, i64>(0),
        13
    );
}
