//! RET-006 on two shards: staff approve and set periods on the first one only.

use std::process::{Child, Command};
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use platform_db::{ShardConnection, ShardRouter};
use platform_testkit::{TestDatabase, TestServer};
use tokio::time::{sleep, Instant};

struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(dbs: &[TestDatabase; 2]) -> Program {
    let second = format!("shard-2={}", dbs[1].connection_url());
    Program(
        Command::new(env!("CARGO_BIN_EXE_app-privacy-worker"))
            .env("DATABASE_URL", dbs[0].connection_url())
            .env("DIRECTORY_DATABASE_URL", dbs[0].connection_url())
            .env("SHARD_DATABASES", second)
            .env(
                "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
                STANDARD.encode([7; 32]),
            )
            .env("PRIVACY_WORKER_ID", "two-shards")
            .env("PRIVACY_EXPORT_KEY_ID", "v1:two-shards")
            .env("PRIVACY_EXPORT_KEY_BASE64", STANDARD.encode([8; 32]))
            .env("PRIVACY_WORKER_HEALTH_ADDR", "127.0.0.1:0")
            .env("PRIVACY_WORKER_POLL_INTERVAL_MS", "200")
            .env("RUST_LOG", "info")
            .env_remove("PRIVACY_EXPORT_KEYRING_JSON")
            .env_remove("PRIVACY_WORKER_RUN_ONCE")
            .env_remove("PRIVACY_WORKER_UNIVERSE_ID")
            .env_remove("REALTIME_GATEWAY_URL")
            .spawn()
            .unwrap(),
    )
}

async fn titles(db: &TestDatabase) -> Vec<String> {
    db.client()
        .await
        .query("SELECT title FROM notifications ORDER BY title", &[])
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_approval_and_the_periods_of_the_first_shard_hold_for_all() {
    let dbs = [
        TestDatabase::create().await,
        TestServer::start().await.create_database().await,
    ];
    // A gateway sets up the directory; the workers wait for that.
    let connection = |shard_id: &str, db: &TestDatabase| ShardConnection {
        shard_id: shard_id.to_string(),
        database_url: db.connection_url(),
    };
    let router = ShardRouter::connect(
        Some(&dbs[0].connection_url()),
        &[
            connection("shard-1", &dbs[0]),
            connection("shard-2", &dbs[1]),
        ],
        vec![7; 32],
    )
    .unwrap();
    router.start().await.unwrap();
    for shard in router.shards() {
        router.maintain_shard(shard).await.unwrap();
    }
    for (db, name) in dbs.iter().zip(["Dora", "Emil"]) {
        // 7, 4 and 2 months old.
        db.client()
            .await
            .batch_execute(&format!(
                "WITH person AS (
                    INSERT INTO users (username, email, password_hash, universe_id)
                    SELECT '{name}', '{name}@example.test', '!', min(id) FROM universes WHERE id > 0 RETURNING id
                 )
                 INSERT INTO notifications (user_id, notification_type_id, title, message, created_at)
                 SELECT person.id, (SELECT min(id) FROM notification_types), age || ' months', 'x',
                        now() - make_interval(months => age)
                 FROM person, unnest(ARRAY[7, 4, 2]) AS age",
            ))
            .await
            .unwrap();
    }
    let all = ["2 months", "4 months", "7 months"];

    // Without an approval nothing goes, on neither shard.
    let program = start(&dbs);
    sleep(Duration::from_secs(8)).await;
    for db in &dbs {
        assert_eq!(titles(db).await, all);
    }
    drop(program);

    dbs[0]
        .client()
        .await
        .batch_execute(
            "INSERT INTO retention_settings (category, months, reason)
             VALUES ('notifications', 3, 'shorter');
             INSERT INTO retention_approvals (reason, counted) VALUES ('approved', '{}')",
        )
        .await
        .unwrap();
    let _program = start(&dbs);
    let deadline = Instant::now() + Duration::from_secs(60);
    for db in &dbs {
        while titles(db).await != ["2 months"] {
            assert!(Instant::now() < deadline, "left: {:?}", titles(db).await);
            sleep(Duration::from_millis(200)).await;
        }
    }
}
