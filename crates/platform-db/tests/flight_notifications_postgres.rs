//! Flight wakeups must reflect committed scheduling changes only.

use std::future::poll_fn;
use std::time::Duration;

mod fleet_support;

use fleet_support::World;
use platform_db::MissileLaunchInput;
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
        .batch_execute("NOTIFY flight_test_barrier")
        .await
        .unwrap();
    let mut received = 0;
    loop {
        let message = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("notification barrier timed out")
            .expect("listener disconnected");
        if message.channel() == "flight_test_barrier" {
            break;
        }
        assert_eq!(message.channel(), "universus_flight_changed");
        assert_eq!(message.payload(), "");
        received += 1;
    }
    assert_eq!(received, count);
}

#[tokio::test]
async fn flight_changed_notifies_only_committed_schedule_changes() {
    let mut world = World::create().await;
    world.move_next_to_attacker(1).await;
    world
        .stock(
            world.attacker.planet_id,
            "small_cargo = 1, missile_silo = 5, interplanetary_missile = 20",
        )
        .await;
    world.research(&world.attacker, "impulse_drive = 1").await;
    let sql = &world.client;
    sql.batch_execute(include_str!(
        "../../../database/sql/steps/468_flight_changed.sql"
    ))
    .await
    .expect("reapply flight notification triggers");
    sql.batch_execute(
        "INSERT INTO player_scores (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
         UPDATE player_scores SET total_score = 1000000, military_score = 1000000, military_remainder = 0"
    ).await.unwrap();

    let (listener, mut connection) = tokio_postgres::connect(&world.db.connection_url(), NoTls)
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
        .batch_execute("LISTEN universus_flight_changed; LISTEN flight_test_barrier")
        .await
        .unwrap();

    // The production subscription reports readiness, then both types of launch.
    let mut worker = world.database.watch_flights();
    async fn next(events: &mut tokio::sync::watch::Receiver<bool>) {
        tokio::time::timeout(Duration::from_secs(10), events.changed())
            .await
            .unwrap()
            .unwrap();
        assert!(*events.borrow_and_update());
    }
    next(&mut worker).await;
    let cargo = world.mission("gift", "transport", "planet", &[("small_cargo", 1)]);
    world.launch(cargo).await.unwrap();
    next(&mut worker).await;
    expect_wakeups(&listener, &mut events, 1).await;

    let (galaxy, system, position) = world.defender.coordinates;
    world
        .database
        .launch_missiles(MissileLaunchInput {
            user_id: world.attacker.id.clone(),
            universe_id: world.universe_id,
            command_id: "missile".to_owned(),
            origin_planet_id: world.attacker.planet_id.to_string(),
            target_galaxy: galaxy,
            target_system: system,
            target_position: position,
            missiles: 1,
            primary_target: None,
        })
        .await
        .unwrap();
    next(&mut worker).await;
    expect_wakeups(&listener, &mut events, 1).await;
    drop(worker);

    sql.batch_execute(
        "BEGIN; UPDATE fleets SET phase_due_at = departed_at;
         UPDATE missile_attacks SET arrives_at = arrives_at + interval '1 minute'",
    )
    .await
    .unwrap();
    expect_wakeups(&listener, &mut events, 0).await;
    sql.batch_execute(
        "ROLLBACK;
         UPDATE fleets SET retry_at = retry_at, failed_attempts = failed_attempts + 1;
         UPDATE missile_attacks SET arrives_at = arrives_at, failed_attempts = failed_attempts + 1;
         DELETE FROM missile_attacks WHERE FALSE",
    )
    .await
    .unwrap();
    expect_wakeups(&listener, &mut events, 0).await;

    for change in [
        "UPDATE fleets SET phase_due_at = departed_at",
        "UPDATE fleets SET retry_at = now() + interval '5 minutes'",
        "UPDATE fleets SET resolution_owner = 'test', resolution_expires_at = now() + interval '1 minute'",
        "UPDATE missile_attacks SET arrives_at = arrives_at + interval '1 minute'",
        "UPDATE missile_attacks SET retry_at = arrives_at + interval '1 hour'",
        "UPDATE missile_attacks SET status='resolved', outcome='intercepted', intercepted=1,
            destroyed='{}', resolved_at=now()",
    ] {
        sql.batch_execute(change).await.unwrap();
        expect_wakeups(&listener, &mut events, 1).await;
    }
    sql.batch_execute(
        "UPDATE missile_attacks SET retry_at=NULL;
         DELETE FROM missile_attacks WHERE status='resolved'",
    )
    .await
    .unwrap();
    expect_wakeups(&listener, &mut events, 0).await;
    drop(listener);
    task.await.unwrap();
}
