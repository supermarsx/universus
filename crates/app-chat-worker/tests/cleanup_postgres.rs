//! One cycle of the worker on the migrated schema.

use app_chat_worker::{run_cleanup_cycle, CleanupResult};
use platform_testkit::TestDatabase;

#[tokio::test]
async fn a_cycle_removes_ended_mutes_and_read_events_and_reports_failures() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let database = db.database();
    client
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash, universe_id) VALUES
                (101, 'Ended', 'a@example.test', '!', 1),
                (102, 'Muted', 'b@example.test', '!', 1);
             INSERT INTO chat_restrictions (user_id, restriction_type, reason, expires_at) VALUES
                (101, 'mute', 'over', now() - interval '1 minute'),
                (102, 'mute', 'going on', now() + interval '1 hour');",
        )
        .await
        .unwrap();
    let now = client
        .query_one("SELECT EXTRACT(EPOCH FROM now())::BIGINT", &[])
        .await
        .unwrap()
        .get::<_, i64>(0);
    assert_eq!(
        run_cleanup_cycle(&database, now).await,
        Ok(CleanupResult {
            expired_mutes_removed: 1,
            live_events_removed: 0,
        })
    );
    client
        .execute(
            "UPDATE live_event_horizons SET taken_at = taken_at - interval '11 minutes'",
            &[],
        )
        .await
        .unwrap();
    let second = run_cleanup_cycle(&database, now).await.unwrap();
    assert_eq!(second.expired_mutes_removed, 0);
    // The two mutes and the end of the first: each told its player once.
    assert_eq!(second.live_events_removed, 3);

    // One part fails: the other is done all the same, and the cycle has failed.
    client
        .batch_execute(
            "UPDATE chat_restrictions SET expires_at = now() - interval '1 minute';
             ALTER TABLE live_event_horizons RENAME TO away;",
        )
        .await
        .unwrap();
    let error = run_cleanup_cycle(&database, now).await.unwrap_err();
    assert!(error.starts_with("live events: "), "{error}");
    assert_eq!(
        client
            .query_one("SELECT COUNT(*) FROM chat_restrictions", &[])
            .await
            .unwrap()
            .get::<_, i64>(0),
        0
    );
}
