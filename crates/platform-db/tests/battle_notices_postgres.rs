//! What a battle sets off besides its result: the hint for open windows, the
//! notification and the email, once each, and never at the cost of the battle.

mod fleet_support;

use std::collections::BTreeSet;
use std::time::Duration;

use fleet_support::{Player, World};
use platform_db::{FleetProcessResult, NotificationPreferenceChange};

/// Raider and Settler want an email for every battle report.
async fn scene() -> World {
    let mut world = World::create().await;
    world.move_next_to_attacker(2).await;
    world
        .client
        .batch_execute("UPDATE users SET email_verified = TRUE")
        .await
        .unwrap();
    for player in [&world.attacker, &world.defender] {
        world
            .stock(player.planet_id, "battleship = 1000, large_cargo = 100")
            .await;
        world
            .database
            .update_notification_preference(
                player.user_id,
                "combat_report",
                NotificationPreferenceChange {
                    email: Some(true),
                    ..NotificationPreferenceChange::default()
                },
            )
            .await
            .unwrap();
    }
    world
}

/// An attack that Raider wins, so that a fleet comes home.
async fn raid(world: &World) {
    world
        .stock(world.defender.planet_id, "battleship = 10")
        .await;
    let raid = world.mission("raid", "attack", "planet", &[("battleship", 500)]);
    world.launch(raid).await.unwrap();
}

async fn due(world: &World) {
    world
        .client
        .batch_execute("UPDATE fleets SET retry_at = NULL")
        .await
        .unwrap();
    world.make_due().await;
}

/// Hints, notifications and emails about battles for this player.
async fn told(world: &World, player: &Player) -> [i64; 3] {
    let id = player.user_id;
    [
        world
            .number(&format!(
                "SELECT COUNT(*) FROM live_events
                 WHERE user_id = {id} AND event_type = 'battle.fought'"
            ))
            .await,
        world
            .number(&format!(
                "SELECT COUNT(*) FROM notifications AS notice
                 JOIN notification_types AS kind ON kind.id = notice.notification_type_id
                 WHERE notice.user_id = {id} AND kind.type_name = 'combat_report'"
            ))
            .await,
        world
            .number(&format!(
                "SELECT COUNT(*) FROM communication_outbox
                 WHERE user_id = {id} AND notice_type = 'combat_report' AND channel = 'email'"
            ))
            .await,
    ]
}

async fn battles(world: &World) -> i64 {
    world.number("SELECT COUNT(*) FROM combat_reports").await
}

/// Every new row of this table that matches fails, until [`mend`].
async fn break_table(world: &World, table: &str, when: &str) {
    world
        .client
        .batch_execute(&format!(
            "CREATE FUNCTION broken() RETURNS trigger LANGUAGE plpgsql AS
                 $$ BEGIN RAISE EXCEPTION 'broken on purpose'; END $$;
             CREATE TRIGGER broken BEFORE INSERT ON {table}
                 FOR EACH ROW WHEN ({when}) EXECUTE FUNCTION broken();"
        ))
        .await
        .unwrap();
}

async fn mend(world: &World) {
    world
        .client
        .batch_execute("DROP FUNCTION broken() CASCADE")
        .await
        .unwrap();
}

#[tokio::test]
async fn a_battle_tells_each_side_once_in_every_way() {
    let world = scene().await;
    raid(&world).await;
    due(&world).await;
    // Two schedulers look at the same moment.
    let second = world.db.database();
    let (first, second) = tokio::join!(
        world.tick(),
        second.process_due_fleet_missions("other", 100, 30)
    );
    assert_eq!(first.arrivals + second.unwrap().arrivals, 1);
    assert_eq!(battles(&world).await, 1);
    // The way home adds nothing.
    due(&world).await;
    assert_eq!(world.tick().await.returns, 1);
    for player in [&world.attacker, &world.defender] {
        assert_eq!(told(&world, player).await, [1, 1, 1], "{}", player.user_id);
    }
    assert_eq!(told(&world, &world.outsider).await, [0, 0, 0]);
}

#[tokio::test]
async fn a_message_that_cannot_be_stored_does_not_undo_the_battle() {
    for (table, when, expected) in [
        ("communication_outbox", "TRUE", [1, 1, 0]),
        // The email is written from the notification.
        (
            "notifications",
            "NEW.reference_type = 'combat_report'",
            [1, 0, 0],
        ),
    ] {
        let world = scene().await;
        raid(&world).await;
        due(&world).await;
        break_table(&world, table, when).await;
        let result = world.tick().await;
        assert_eq!(
            (result.arrivals, result.failed),
            (1, 0),
            "{table}: {result:?}"
        );
        assert_eq!(battles(&world).await, 1, "{table}");
        for player in [&world.attacker, &world.defender] {
            assert_eq!(told(&world, player).await, expected, "{table}");
        }
        mend(&world).await;
        due(&world).await;
        assert_eq!(world.tick().await.returns, 1, "{table}");
        assert_eq!(battles(&world).await, 1, "{table}");
    }
}

/// The hint is written by a trigger and exists exactly if the change does.
/// Without it nothing has happened yet, and the battle is fought once later.
#[tokio::test]
async fn a_battle_waits_for_the_journal_and_is_then_fought_once() {
    let world = scene().await;
    raid(&world).await;
    let before = (
        world.holdings(&world.attacker).await.ships,
        world.holdings(&world.defender).await.ships,
    );
    due(&world).await;
    break_table(&world, "live_events", "NEW.event_type = 'battle.fought'").await;
    let result = world.tick().await;
    assert_eq!((result.arrivals, result.failed), (0, 1), "{result:?}");
    assert_eq!(battles(&world).await, 0);
    let after = (
        world.holdings(&world.attacker).await.ships,
        world.holdings(&world.defender).await.ships,
    );
    assert_eq!(after, before);
    for player in [&world.attacker, &world.defender] {
        assert_eq!(told(&world, player).await, [0, 0, 0]);
    }
    mend(&world).await;
    due(&world).await;
    assert_eq!(world.tick().await.arrivals, 1);
    assert_eq!(battles(&world).await, 1);
    for player in [&world.attacker, &world.defender] {
        assert_eq!(told(&world, player).await, [1, 1, 1]);
    }
}

/// Raider and Settler attack each other many times at the same moment, while
/// both read their notifications. Every battle locks both players, their
/// planets and scores, and writes to all of the lists above.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn battles_between_the_same_players_do_not_block_each_other() {
    const EACH_WAY: i64 = 12;
    let world = scene().await;
    for number in 0..EACH_WAY {
        let out = world.mission(
            &format!("out-{number}"),
            "attack",
            "planet",
            &[("battleship", 20)],
        );
        let mut back = out.clone();
        back.user_id = world.defender.id.clone();
        back.origin_planet_id = world.defender.planet_id.to_string();
        let place = world.attacker.coordinates;
        (back.target_galaxy, back.target_system, back.target_position) = place;
        world.launch(out).await.unwrap();
        world.launch(back).await.unwrap();
    }
    due(&world).await;
    let mut workers = tokio::task::JoinSet::new();
    for worker in 0..8 {
        let database = world.db.database();
        workers.spawn(async move {
            let mut results = Vec::new();
            for _ in 0..6 {
                let name = format!("worker-{worker}");
                results.push(
                    database
                        .process_due_fleet_missions(&name, 4, 30)
                        .await
                        .unwrap(),
                );
            }
            results
        });
    }
    let mut readers = tokio::task::JoinSet::new();
    for player in [world.attacker.user_id, world.defender.user_id] {
        let client = world.db.client().await;
        readers.spawn(async move {
            for _ in 0..40 {
                client
                    .execute(
                        "UPDATE notifications SET is_read = TRUE, read_at = now()
                         WHERE user_id = $1 AND NOT is_read",
                        &[&player],
                    )
                    .await
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
    }
    let mut results: Vec<FleetProcessResult> = Vec::new();
    while let Some(done) = workers.join_next().await {
        results.extend(done.unwrap());
    }
    while let Some(done) = readers.join_next().await {
        done.unwrap();
    }
    let errors: BTreeSet<_> = results.iter().flat_map(|result| &result.errors).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(battles(&world).await, 2 * EACH_WAY);
    for player in [&world.attacker, &world.defender] {
        assert_eq!(told(&world, player).await, [2 * EACH_WAY; 3]);
    }
    assert_eq!(
        world
            .number("SELECT deadlocks FROM pg_stat_database WHERE datname = current_database()")
            .await,
        0
    );
}
