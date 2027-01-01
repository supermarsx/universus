//! Bot workers wake on new work, not their own ordinary turn completion.

mod bot_support;

use std::time::Duration;

use bot_support::Yard;
use tokio::sync::watch;
use tokio::time::timeout;

async fn wake(events: &mut watch::Receiver<bool>) {
    timeout(Duration::from_secs(10), events.changed())
        .await
        .expect("bot listener timed out")
        .expect("bot listener closed");
    assert!(*events.borrow_and_update());
}

#[tokio::test]
async fn bot_wakes_follow_committed_work_and_ignore_later_turns() {
    let yard = Yard::create().await;
    yard.bots(1, None, 5).await;
    yard.run("UPDATE bots SET state='paused', next_turn_at=now()+interval '1 hour';
              UPDATE config_parameters SET current_value='false' WHERE parameter_key='bots.enabled'")
        .await;
    let mut events = yard.database.watch_bots();
    assert!(!*events.borrow());
    wake(&mut events).await;
    yard.run(
        "UPDATE config_parameters SET current_value='true' WHERE parameter_key='bots.enabled'",
    )
    .await;
    wake(&mut events).await;
    yard.run("UPDATE bots SET state='active'").await;
    wake(&mut events).await;
    yard.run("UPDATE bots SET next_turn_at=now()").await;
    wake(&mut events).await;

    yard.run(
        "UPDATE bots SET turns=turns+1, last_turn_at=now(), next_turn_at=now()+interval '1 hour'",
    )
    .await;
    yard.run(
        "BEGIN; UPDATE bots SET next_turn_at=now();
         UPDATE config_parameters SET current_value='false' WHERE parameter_key='bots.enabled';
         ROLLBACK",
    )
    .await;
    assert!(timeout(Duration::from_millis(300), events.changed())
        .await
        .is_err());
    yard.run("UPDATE bots SET next_turn_at=now()").await;
    wake(&mut events).await;
}

#[tokio::test]
async fn leaderboard_visibility_changes_share_one_invalidation_per_transaction() {
    let yard = Yard::create().await;
    let first = yard.person("Ada").await.id;
    let second = yard.person("Beryl").await.id;
    yard.run(&format!(
        "BEGIN;
         UPDATE users SET leaderboard_hidden=TRUE WHERE id={first};
         UPDATE users SET leaderboard_hidden=TRUE WHERE id={second};"
    ))
    .await;
    let changes = yard
        .number("SELECT count(*) FROM ranking_changes WHERE transaction_id=pg_current_xact_id()")
        .await;
    yard.run("COMMIT").await;
    assert_eq!(changes, 1);
}
