//! Step 303 on a game that already has players: nobody loses what they chose,
//! and a program of the version before still writes its own choice (UIX-027).

use platform_testkit::{migrations::steps_on_disk, TestDatabase};
use tokio_postgres::Client;

const STEP: u32 = 303;

/// As the version before writes it. It knows only `reduce_motion`.
const WRITTEN_BEFORE: &str =
    "INSERT INTO theme_preferences (user_id, theme_key, reduce_motion, high_contrast)
     SELECT id, 'command', $2, FALSE FROM users WHERE username = $1
     ON CONFLICT (user_id) DO UPDATE SET reduce_motion = EXCLUDED.reduce_motion";

async fn looks(client: &Client) -> Vec<String> {
    client
        .query(
            "SELECT concat_ws(' ', username, reduce_motion, motion, motion_asked, page_header,
                 backdrop)
             FROM theme_preferences JOIN users ON users.id = user_id ORDER BY username",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wish_for_less_motion_outlives_the_step() {
    let db = TestDatabase::create_empty().await;
    db.migrate_without(&[STEP]).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (username, email, password_hash, universe_id)
             SELECT name, name || '@example.test', 'x', 1
             FROM unnest(ARRAY['calm', 'lively', 'new']) AS name",
        )
        .await
        .unwrap();
    for (name, reduced) in [("calm", true), ("lively", false)] {
        client
            .execute(WRITTEN_BEFORE, &[&name, &reduced])
            .await
            .unwrap();
    }

    db.migrate().await;
    let expected = ["calm t reduced t large auto", "lively f auto f large auto"];
    assert_eq!(looks(&client).await, expected);

    // Once more changes nothing.
    let (_, file) = steps_on_disk()
        .into_iter()
        .find(|(version, _)| *version == STEP)
        .unwrap();
    let path = format!(
        "{}/../../database/sql/steps/{file}",
        env!("CARGO_MANIFEST_DIR")
    );
    let step = std::fs::read_to_string(path).unwrap();
    client.batch_execute(&step).await.unwrap();
    assert_eq!(looks(&client).await, expected);

    // While services are exchanged one by one, the old program still writes.
    client
        .execute(WRITTEN_BEFORE, &[&"new", &false])
        .await
        .unwrap();
    assert_eq!(looks(&client).await[2], "new f auto f large auto");

    for (column, value) in [
        ("motion", "never"),
        ("page_header", "huge"),
        ("backdrop", "strong"),
    ] {
        let refused = client
            .execute(
                &format!("UPDATE theme_preferences SET {column} = '{value}'"),
                &[],
            )
            .await;
        assert!(refused.is_err(), "{column} took {value}");
    }
}
