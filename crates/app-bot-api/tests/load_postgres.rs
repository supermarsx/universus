//! What five hundred computer players cost the people beside them. Alone in its
//! file, so that no other test runs at the same time.

use std::sync::Arc;
use std::time::{Duration, Instant};

use app_bot_api::play::{play_due_bots, TURNS_AT_ONCE};
use platform_db::{BotScope, Database};
use tokio::sync::Semaphore;

#[path = "../../platform-db/tests/bot_support/mod.rs"]
mod bot_support;
use bot_support::Yard;

fn percentiles(mut times: Vec<Duration>) -> (Duration, Duration) {
    times.sort();
    (times[times.len() / 2], times[times.len() * 95 / 100])
}

/// What a player waits for, while nobody else is there or while bots play.
async fn wait_times(database: &Database, player: &bot_support::Person) -> Vec<Duration> {
    let (account, planet) = (player.id.to_string(), player.planet_id.to_string());
    let mut times = Vec::new();
    for _ in 0..300 {
        let start = Instant::now();
        database
            .gameplay_order_context(&account, &planet)
            .await
            .unwrap()
            .unwrap();
        database
            .galaxy_system(1, player.id, player.place.0, player.place.1)
            .await
            .unwrap();
        times.push(start.elapsed());
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    times
}

#[tokio::test(flavor = "multi_thread")]
async fn five_hundred_bots_do_not_slow_players() {
    let yard = Yard::create().await;
    let player = yard.person("Impatient").await;
    for _ in 0..10 {
        yard.bots(50, None, 5).await;
    }
    yard.run(
        "UPDATE planets SET metal = 50000, crystal = 50000, deuterium = 20000,
                metal_mine = 12, crystal_mine = 10, deuterium_synthesizer = 8,
                solar_plant = 14, robotics_factory = 3, shipyard = 3, research_lab = 3,
                small_cargo = 10, light_fighter = 20, espionage_probe = 5",
    )
    .await;
    yard.run("UPDATE config_parameters SET current_value = 'false' WHERE parameter_key = 'bots.enabled'; ANALYZE").await;
    let people = yard.db.database();
    let alone = percentiles(wait_times(&people, &player).await);
    yard.pause(BotScope::All, false).await;
    yard.run("UPDATE bots SET next_turn_at = now()").await;
    let bots = yard.db.database();
    let start = Instant::now();
    let playing = tokio::spawn(async move {
        let places = Arc::new(Semaphore::new(TURNS_AT_ONCE));
        let played = play_due_bots(&bots, &places, Duration::from_secs(300))
            .await
            .unwrap();
        (played, start.elapsed())
    });
    let beside = percentiles(wait_times(&people, &player).await);
    let (played, took) = playing.await.unwrap();
    println!("alone (p50, p95): {alone:?}; beside 500 bots: {beside:?}");
    println!("{played:?} in {took:?}");
    assert_eq!((played.processed, played.failed), (500, 0));
    // 500 bots with 6 actions an hour are 50 turns a minute.
    assert!(took < Duration::from_secs(300), "{took:?}");
    assert!(
        beside.1 < alone.1 * 5 + Duration::from_millis(100),
        "{alone:?} {beside:?}"
    );
}
