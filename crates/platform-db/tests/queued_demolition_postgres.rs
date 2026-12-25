//! A demolition occupies the same slot as an upgrade and may remove level one.
use platform_testkit::TestDatabase;
use tokio_postgres::error::SqlState;

#[tokio::test]
async fn upgrade_preserves_history_and_allows_only_demolition_to_target_zero() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(331).await;
    let sql = db.client().await;
    sql.batch_execute(
        "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('Builder', 'builder@example.test', 'hash', 1);
         INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT id, 1, 'Home', 1, 1, 1 FROM users WHERE username = 'Builder';
         INSERT INTO construction_queue (planet_id, building_type, level, status, end_time,
                                         metal_cost, crystal_cost, deuterium_cost)
             SELECT id, 'metal_mine', level, status, now(), 0, 0, 0 FROM planets
             CROSS JOIN (VALUES (0, 'legacy_unclassified'), (2, 'queued')) old(level, status)
             WHERE name = 'Home';",
    )
    .await
    .unwrap();
    db.migrate_through(332).await;
    let old = sql
        .query(
            "SELECT level FROM construction_queue WHERE NOT is_demolition ORDER BY level",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        old.iter().map(|r| r.get::<_, i32>(0)).collect::<Vec<_>>(),
        [0, 2]
    );
    let insert = "INSERT INTO construction_queue (planet_id, building_type, level,
                      is_demolition, status, end_time, metal_cost, crystal_cost, deuterium_cost)
                  SELECT id, 'metal_mine', $1, $2, $3, now(), 0, 0, 0
                  FROM planets WHERE name = 'Home'";
    let conflict = sql
        .execute(insert, &[&0, &true, &"queued"])
        .await
        .unwrap_err();
    assert_eq!(conflict.code(), Some(&SqlState::UNIQUE_VIOLATION));
    sql.execute(
        "UPDATE construction_queue SET status = 'completed' WHERE status = 'queued'",
        &[],
    )
    .await
    .unwrap();
    for status in ["waiting", "queued", "processing"] {
        for (level, demolition) in [(0, false), (-1, true)] {
            let error = sql
                .execute(insert, &[&level, &demolition, &status])
                .await
                .unwrap_err();
            assert_eq!(error.code(), Some(&SqlState::CHECK_VIOLATION));
        }
    }
    for target in [1, 0] {
        assert_eq!(
            sql.execute(insert, &[&target, &true, &"waiting"])
                .await
                .unwrap(),
            1
        );
        for (old, new) in [
            ("waiting", "queued"),
            ("queued", "processing"),
            ("processing", "completed"),
        ] {
            assert_eq!(
                sql.execute(
                    "UPDATE construction_queue SET status = $2 WHERE status = $1",
                    &[&old, &new]
                )
                .await
                .unwrap(),
                1
            );
        }
    }
    // Only the original upgrade should have recorded an achievement.
    let event = sql
        .query_one(
            "SELECT amount FROM player_events WHERE stat = 'highest_building_level'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(event.get::<_, i64>(0), 2);
}
