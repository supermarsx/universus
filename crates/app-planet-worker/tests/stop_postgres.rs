//! The worker is told to stop while it draws (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use std::time::Duration;

use app_planet_worker::RENDERER_VERSION;
use platform_db::PictureKey;
use platform_testkit::{free_port, Program, TestDatabase};
use tokio::time::{sleep, Instant};
use tokio_postgres::Client;

async fn count(client: &Client, which: &str) -> i64 {
    client
        .query_one(
            &format!("SELECT COUNT(*) FROM planet_images WHERE {which}"),
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_a_picture_in_hand_is_given_back_at_once() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let orders: Vec<_> = (0..200)
        .map(|seed| PictureKey {
            renderer_version: RENDERER_VERSION,
            image: "globe-512".to_string(),
            archetype: "mercury-like".to_string(),
            seed,
            phase: "day".to_string(),
            development: 0,
        })
        .collect();
    db.database()
        .order_planet_pictures(&orders, 0)
        .await
        .unwrap();
    let (url, port) = (db.connection_url(), free_port().to_string());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-planet-worker"),
        &[
            ("DATABASE_URL", &url),
            ("PLANET_WORKER_HEALTH_PORT", &port),
            ("PLANET_WORKER_THREADS", "1"),
        ],
    );
    let in_hand = "content IS NULL AND claim IS NOT NULL";
    let begun = Instant::now();
    while count(&client, in_hand).await == 0 {
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "it draws nothing"
        );
        sleep(Duration::from_millis(5)).await;
    }
    program.tell_to_stop();
    program.ends_within(Duration::from_secs(3)).await;
    assert_eq!(count(&client, in_hand).await, 0);
    let waiting = count(&client, "content IS NULL AND try_after <= now()").await;
    let drawn = count(&client, "content IS NOT NULL").await;
    println!("{drawn} drawn, {waiting} waiting");
    assert!(waiting > 0, "it finished them all before the signal");
    assert_eq!(waiting + drawn, 200);
}
