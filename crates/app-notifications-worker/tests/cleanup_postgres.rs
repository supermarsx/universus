use app_notifications_worker::{run_cleanup_cycle, CleanupResult};
use platform_db::Database;
use platform_testkit::TestDatabase;

#[tokio::test]
async fn a_cycle_removes_everything_that_is_due_in_several_batches() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash)
             VALUES ('Player', 'player@example.com', 'x');
             INSERT INTO notifications
                (user_id, notification_type_id, title, message, is_archived, archived_at, expires_at)
             SELECT users.id, types.id, 'Title', 'Message', n <= 7,
                    CASE WHEN n <= 7 THEN now() - INTERVAL '40 days' END,
                    CASE WHEN n BETWEEN 8 AND 12 THEN now() - INTERVAL '1 hour' END
             FROM users, notification_types AS types, generate_series(1, 15) AS n
             WHERE types.type_name = 'fleet_arrived';",
        )
        .await
        .unwrap();
    let database = db.database();
    assert_eq!(
        run_cleanup_cycle(&database, 30, 3).await,
        Ok(CleanupResult {
            expired_removed: 5,
            archived_removed: 7
        })
    );
    assert_eq!(
        run_cleanup_cycle(&database, 30, 3).await,
        Ok(CleanupResult::default())
    );
    let left: i64 = client
        .query_one("SELECT COUNT(*) FROM notifications", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 3);
}

#[tokio::test]
async fn a_failed_cycle_is_an_error() {
    let database = Database::from_database_url("postgres://nobody:none@127.0.0.1:1/none").unwrap();
    assert!(run_cleanup_cycle(&database, 30, 100).await.is_err());
}
