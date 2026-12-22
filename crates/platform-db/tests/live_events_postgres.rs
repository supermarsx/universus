//! The journal of hints for open windows (RTM-001 to RTM-010, step 226).

mod fleet_support;

use std::time::{Duration, Instant};

use fleet_support::{Player, World};
use platform_db::{
    CargoShips, Database, GameplayQueueInput, LiveAudience, LiveContent, LiveCursor, LiveEvent,
    MarketAcceptInput, MarketListingInput, MissileLaunchInput,
};
use platform_testkit::TestDatabase;
use serde_json::json;
use tokio_postgres::Client;

const SHIPS: CargoShips = CargoShips {
    small_cargo: 0,
    large_cargo: 5,
};

struct Reader {
    database: Database,
    cursor: LiveCursor,
}

impl Reader {
    async fn new(database: &Database) -> Self {
        Self {
            cursor: database.live_cursor().await.unwrap(),
            database: database.clone(),
        }
    }

    async fn read(&mut self) -> Vec<LiveEvent> {
        let (events, cursor) = self.database.read_live_events(&self.cursor).await.unwrap();
        self.cursor = cursor;
        events
    }

    /// Event types and states for one player.
    async fn seen_by(&mut self, player: &Player) -> Vec<String> {
        for_player(&self.read().await, player.user_id)
    }
}

fn for_player(events: &[LiveEvent], wanted: i32) -> Vec<String> {
    events
        .iter()
        .filter(|event| {
            matches!(event.audience, LiveAudience::Player { user_id, .. } if user_id == wanted)
        })
        .map(|event| match &event.content {
            LiveContent::Hint(payload) => match payload["status"].as_str() {
                Some(status) => format!("{} {status}", event.event_type),
                None => event.event_type.clone(),
            },
            LiveContent::ChatLine(_) => panic!("a chat line for one player"),
        })
        .collect()
}

fn count(events: &[String], wanted: &str) -> usize {
    events.iter().filter(|event| *event == wanted).count()
}

async fn notice(client: &Client, player: &Player) {
    client
        .execute(
            "INSERT INTO notifications (user_id, notification_type_id, title, message)
             VALUES ($1, (SELECT MIN(id) FROM notification_types), 'Secret title', 'Secret text')",
            &[&player.user_id],
        )
        .await
        .unwrap();
}

/// Replaces the scheduler's test of its own publishing: each kind of completion
/// reaches its player once, and nobody else.
#[tokio::test(flavor = "multi_thread")]
async fn every_completion_reaches_its_player_once() {
    let world = World::create().await;
    let owner = &world.attacker;
    world
        .stock(
            owner.planet_id,
            "metal_mine = 1, shipyard = 5, research_lab = 5",
        )
        .await;
    world
        .research(owner, "energy_technology = 1, combustion_drive = 6")
        .await;
    let order = |item: &str, level: Option<i32>, quantity: Option<i64>| GameplayQueueInput {
        user_id: owner.id.clone(),
        planet_id: owner.planet_id.to_string(),
        item_type: item.to_string(),
        target_level: level,
        quantity,
        metal_cost: 0,
        crystal_cost: 0,
        deuterium_cost: 0,
        energy_required: 0,
        duration_seconds: 0,
    };
    let mut reader = Reader::new(&world.database).await;
    world
        .database
        .gameplay_enqueue_building(&order("metal_mine", Some(2), None))
        .await
        .unwrap();
    world
        .database
        .gameplay_enqueue_research(&order("energy_technology", Some(2), None))
        .await
        .unwrap();
    world
        .database
        .gameplay_enqueue_ships(&order("rocket_launcher", None, Some(2)))
        .await
        .unwrap();
    let queued = reader.seen_by(owner).await;
    for kind in ["building", "research", "shipyard"] {
        assert_eq!(
            count(&queued, &format!("{kind}.changed queued")),
            1,
            "{queued:?}"
        );
    }
    let done = world
        .database
        .process_due_gameplay_queues(10)
        .await
        .unwrap();
    assert_eq!(
        (done.buildings, done.research, done.ships),
        (1, 1, 1),
        "{done:?}"
    );
    let events = reader.read().await;
    let seen = for_player(&events, owner.user_id);
    for kind in ["building", "research", "shipyard"] {
        assert_eq!(
            count(&seen, &format!("{kind}.changed completed")),
            1,
            "{seen:?}"
        );
    }
    assert_eq!(count(&seen, "notification.created"), 3, "{seen:?}");
    assert!(for_player(&events, world.defender.user_id).is_empty());
    assert!(reader.read().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn fleets_and_battles_reach_those_who_may_know() {
    let world = World::create().await;
    world
        .stock(world.attacker.planet_id, "battleship = 200")
        .await;
    world
        .stock(world.defender.planet_id, "rocket_launcher = 3")
        .await;
    let mut reader = Reader::new(&world.database).await;
    world
        .launch(world.mission("attack", "attack", "planet", &[("battleship", 200)]))
        .await
        .unwrap();
    let events = reader.read().await;
    let attacker = for_player(&events, world.attacker.user_id);
    assert!(
        attacker
            .iter()
            .any(|event| event.starts_with("fleet.changed")),
        "{attacker:?}"
    );
    // The target learns of it by the notification, which says what it may know.
    assert_eq!(
        for_player(&events, world.defender.user_id),
        ["notification.created"]
    );
    world.make_due().await;
    world.tick().await;
    let events = reader.read().await;
    for player in [&world.attacker, &world.defender] {
        assert_eq!(
            count(&for_player(&events, player.user_id), "battle.fought"),
            1
        );
    }
    assert_eq!(
        count(
            &for_player(&events, world.attacker.user_id),
            "fleet.changed returning"
        ),
        1
    );
    assert!(!for_player(&events, world.defender.user_id)
        .iter()
        .any(|event| event.starts_with("fleet.")));
    assert!(for_player(&events, world.outsider.user_id).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn missiles_moons_trades_and_messages() {
    let mut world = World::create().await;
    world.move_next_to_attacker(1).await;
    let (attacker, defender) = (&world.attacker, &world.defender);
    for player in [attacker, defender] {
        world
            .stock(
                player.planet_id,
                "missile_silo = 5, interplanetary_missile = 20, small_cargo = 10, large_cargo = 100",
            )
            .await;
    }
    world.research(attacker, "impulse_drive = 1").await;
    world
        .client
        .batch_execute(
            "INSERT INTO player_scores (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE player_scores SET total_score = 1000000, military_score = 1000000,
                    military_remainder = 0",
        )
        .await
        .unwrap();
    let mut reader = Reader::new(&world.database).await;

    let (galaxy, system, position) = defender.coordinates;
    world
        .database
        .launch_missiles(MissileLaunchInput {
            user_id: attacker.id.clone(),
            universe_id: world.universe_id,
            command_id: "missiles".to_string(),
            origin_planet_id: attacker.planet_id.to_string(),
            target_galaxy: galaxy,
            target_system: system,
            target_position: position,
            missiles: 1,
            primary_target: None,
        })
        .await
        .unwrap();
    let events = reader.read().await;
    assert_eq!(
        count(
            &for_player(&events, attacker.user_id),
            "missiles.changed in_flight"
        ),
        1
    );
    assert!(!for_player(&events, defender.user_id)
        .iter()
        .any(|event| event.starts_with("missiles.")));

    world.moon_for(defender, 8_000).await;
    assert_eq!(reader.seen_by(defender).await, ["moon.changed"]);

    let listing = world
        .database
        .create_market_listing(
            attacker.user_id,
            &MarketListingInput {
                command_id: "sell".to_string(),
                planet_id: attacker.planet_id,
                offered_resource: "metal".to_string(),
                offered_amount: 3_000,
                wanted_resource: "crystal".to_string(),
                wanted_amount: 2_000,
                ships: SHIPS,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        count(&reader.seen_by(attacker).await, "trade.changed open"),
        1
    );
    world
        .database
        .accept_market_listing(
            defender.user_id,
            &MarketAcceptInput {
                command_id: "buy".to_string(),
                listing_id: listing.id,
                planet_id: defender.planet_id,
                ships: SHIPS,
            },
        )
        .await
        .unwrap();
    let events = reader.read().await;
    for player in [attacker, defender] {
        let seen = for_player(&events, player.user_id);
        assert_eq!(
            seen.iter()
                .filter(|event| event.starts_with("trade.changed"))
                .count(),
            1,
            "{seen:?}"
        );
    }

    world
        .client
        .execute(
            "INSERT INTO messages (from_user_id, to_user_id, subject, content)
             VALUES ($1, $2, 'Secret title', 'Secret text')",
            &[&attacker.user_id, &defender.user_id],
        )
        .await
        .unwrap();
    let events = reader.read().await;
    assert_eq!(for_player(&events, defender.user_id), ["message.received"]);
    assert!(for_player(&events, attacker.user_id).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_told_before_the_commit_or_after_a_rollback() {
    let world = World::create().await;
    let mut reader = Reader::new(&world.database).await;
    let mut writer = world.db.client().await;
    let transaction = writer.transaction().await.unwrap();
    transaction
        .execute(
            "INSERT INTO notifications (user_id, notification_type_id, title, message)
             VALUES ($1, (SELECT MIN(id) FROM notification_types), 'a', 'b')",
            &[&world.attacker.user_id],
        )
        .await
        .unwrap();
    assert!(reader.read().await.is_empty());
    transaction.commit().await.unwrap();
    assert_eq!(
        reader.seen_by(&world.attacker).await,
        ["notification.created"]
    );

    let transaction = writer.transaction().await.unwrap();
    transaction
        .execute("UPDATE notifications SET is_read = TRUE", &[])
        .await
        .unwrap();
    transaction.rollback().await.unwrap();
    assert!(reader.read().await.is_empty());

    // Many rows at once are one event for the player; archived ones are none.
    for _ in 0..3 {
        notice(&world.client, &world.attacker).await;
    }
    world
        .client
        .execute(
            "INSERT INTO notifications (user_id, notification_type_id, title, message, is_read, is_archived)
             VALUES ($1, (SELECT MIN(id) FROM notification_types), 'a', 'b', TRUE, TRUE)",
            &[&world.attacker.user_id],
        )
        .await
        .unwrap();
    assert_eq!(reader.seen_by(&world.attacker).await.len(), 3);
    world
        .client
        .execute("UPDATE notifications SET is_read = TRUE", &[])
        .await
        .unwrap();
    assert_eq!(reader.seen_by(&world.attacker).await, ["notification.read"]);
}

/// A universe merge or a dump may stay open for long. It delays nobody, its own
/// events arrive when it commits, and the clean-up waits for that moment.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_transaction_delays_nobody_and_loses_nothing() {
    let world = World::create().await;
    let mut reader = Reader::new(&world.database).await;
    let mut other_reader = Reader::new(&world.db.database()).await;
    let mut long = world.db.client().await;
    let transaction = long.transaction().await.unwrap();
    let insert = "INSERT INTO notifications (user_id, notification_type_id, title, message)
                  VALUES ($1, (SELECT MIN(id) FROM notification_types), 'a', 'b')";
    transaction
        .execute(insert, &[&world.defender.user_id])
        .await
        .unwrap();

    // Later transactions, with higher numbers, are read at once.
    for _ in 0..3 {
        notice(&world.client, &world.attacker).await;
        assert_eq!(reader.seen_by(&world.attacker).await.len(), 1);
    }

    // Time passes: everything stored so far is older than the retention period.
    let age = "UPDATE live_event_horizons SET taken_at = taken_at - interval '11 minutes'";
    let old = "UPDATE live_events SET created_at = created_at - interval '1 hour'
               WHERE transaction_id = pg_current_xact_id()";
    assert_eq!(world.database.purge_live_events().await, Ok(0));
    transaction.execute(old, &[]).await.unwrap();
    world.client.execute(age, &[]).await.unwrap();
    // The three that everybody could see at that time go; the open one is not
    // even known here.
    assert_eq!(world.database.purge_live_events().await, Ok(3));

    transaction.commit().await.unwrap();
    // It appears now, already an hour old, and stays for the whole period.
    assert_eq!(world.database.purge_live_events().await, Ok(0));
    assert_eq!(
        reader.seen_by(&world.defender).await,
        ["notification.created"]
    );
    assert_eq!(
        other_reader.seen_by(&world.defender).await,
        ["notification.created"]
    );
    assert!(reader.read().await.is_empty());
    world.client.execute(age, &[]).await.unwrap();
    assert_eq!(world.database.purge_live_events().await, Ok(1));
    let left = world
        .number("SELECT COUNT(*) FROM live_event_horizons")
        .await;
    assert!(left <= 3, "{left}");
}

/// Readers under load see each event once, whatever the order of the commits,
/// and a reader that has stopped is in nobody's way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writers_are_read_completely_and_once() {
    let world = World::create().await;
    let _stopped = Reader::new(&world.database).await;
    let mut readers = [
        Reader::new(&world.database).await,
        Reader::new(&world.db.database()).await,
    ];
    let mut writers = Vec::new();
    for number in 0..8_u64 {
        let mut client = world.db.client().await;
        let user = world.attacker.user_id;
        writers.push(tokio::spawn(async move {
            for round in 0..30_u64 {
                let transaction = client.transaction().await.unwrap();
                transaction
                    .execute(
                        "INSERT INTO notifications (user_id, notification_type_id, title, message)
                         VALUES ($1, (SELECT MIN(id) FROM notification_types), 'a', 'b')",
                        &[&user],
                    )
                    .await
                    .unwrap();
                tokio::time::sleep(Duration::from_millis((number * 7 + round * 3) % 11)).await;
                transaction.commit().await.unwrap();
            }
        }));
    }
    let mut seen = [Vec::new(), Vec::new()];
    let mut finished = false;
    loop {
        for (reader, seen) in readers.iter_mut().zip(&mut seen) {
            seen.extend(reader.read().await.into_iter().map(|event| event.id));
        }
        if finished {
            break;
        }
        finished = writers.iter().all(tokio::task::JoinHandle::is_finished);
    }
    for mut ids in seen {
        assert_eq!(ids.len(), 240);
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 240);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_hold_no_text_and_chat_goes_to_the_members_of_the_moment() {
    let world = World::create().await;
    notice(&world.client, &world.attacker).await;
    let (author, member) = (world.attacker.user_id, world.defender.user_id);
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO alliances (id, name, tag, founder_id) VALUES (7, 'Test', 'TST', {author});
             INSERT INTO alliance_members (alliance_id, user_id)
             VALUES (7, {author}), (7, {member}) ON CONFLICT DO NOTHING;
             UPDATE users SET email_verified = TRUE;"
        ))
        .await
        .unwrap();
    let channel = i32::try_from(
        world
            .number("SELECT id::BIGINT FROM chat_channels WHERE alliance_id = 7")
            .await,
    )
    .unwrap();
    let mut reader = Reader::new(&world.database).await;
    let sent = world
        .database
        .send_chat_line(author, channel, "one", "Secret text")
        .await
        .unwrap();
    // Thrown out after the line was sent, before it was delivered.
    world
        .client
        .execute(
            "DELETE FROM alliance_members WHERE user_id = $1",
            &[&member],
        )
        .await
        .unwrap();
    let events = reader.read().await;
    let line = events
        .iter()
        .find(|event| event.event_type == "chat.line")
        .unwrap();
    assert_eq!(
        line.audience,
        LiveAudience::ChatChannel {
            universe_id: world.universe_id,
            channel_id: channel,
            members: Some(vec![author]),
            hidden_from: Vec::new(),
        }
    );
    assert_eq!(line.content, LiveContent::ChatLine(sent.line));
    assert_eq!(for_player(&events, member), ["alliance.membership_changed"]);
    let texts = world
        .number("SELECT COUNT(*) FROM live_events WHERE payload::TEXT ILIKE '%secret%'")
        .await;
    assert_eq!(texts, 0);
}

/// RTM-003: whatever ends a session or changes a role asks for a new check.
#[tokio::test(flavor = "multi_thread")]
async fn accounts_and_sessions_ask_for_a_check() {
    let world = World::create().await;
    let user = world.attacker.user_id;
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO auth_sessions
                (session_id, family_id, user_id, universe_id, auth_epoch_at_issue, expires_at)
             SELECT name || repeat('x', 40), name || repeat('y', 40), {user}, 1, 0,
                    now() + interval '1 hour'
             FROM (VALUES ('one'), ('two')) AS session (name)"
        ))
        .await
        .unwrap();
    let mut reader = Reader::new(&world.database).await;
    for change in [
        "UPDATE auth_sessions SET revoked_at = now(), revoke_reason = 'logout' WHERE session_id LIKE 'one%'".to_string(),
        "UPDATE auth_sessions SET expires_at = expires_at - interval '59 minutes' WHERE session_id LIKE 'two%'".to_string(),
        "DELETE FROM auth_sessions WHERE session_id LIKE 'two%'".to_string(),
        format!("UPDATE users SET is_banned = TRUE WHERE id = {user}"),
        format!("UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = {user}"),
    ] {
        world.client.batch_execute(&change).await.unwrap();
        assert_eq!(
            reader.seen_by(&world.attacker).await,
            ["session.check"],
            "{change}"
        );
    }
    world
        .db
        .grant_staff_role(world.defender.user_id, "superadmin")
        .await;
    let seen = reader.seen_by(&world.defender).await;
    assert!(count(&seen, "session.check") > 0, "{seen:?}");
    // A merge ends the sessions first and moves the account in the same
    // transaction: the event still tells where the connections are.
    world
        .client
        .batch_execute(&format!(
            "INSERT INTO universes (id, name, speed) VALUES (2, 'Other', 1);
             BEGIN;
             UPDATE users SET auth_epoch = auth_epoch + 1 WHERE id = {user};
             SET LOCAL session_replication_role = replica;
             UPDATE users SET universe_id = 2 WHERE id = {user};
             COMMIT;"
        ))
        .await
        .unwrap();
    let events = reader.read().await;
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].audience,
        LiveAudience::Player {
            universe_id: 2,
            user_id: user
        }
    );
    assert_eq!(
        events[0].content,
        LiveContent::Hint(json!({ "universeId": 1 }))
    );
    world
        .client
        .execute("UPDATE users SET last_login = now()", &[])
        .await
        .unwrap();
    assert!(reader.read().await.is_empty());
}

/// For a merge: thousands of rows change, and the universe is told once.
#[tokio::test(flavor = "multi_thread")]
async fn bulk_work_is_quiet_and_tells_the_universe_once() {
    let world = World::create().await;
    let mut reader = Reader::new(&world.database).await;
    world
        .client
        .batch_execute(
            "BEGIN;
             SET LOCAL universus.live_events = 'off';
             UPDATE users SET auth_epoch = auth_epoch + 1;
             INSERT INTO notifications (user_id, notification_type_id, title, message)
             SELECT users.id, (SELECT MIN(id) FROM notification_types), 'a', 'b' FROM users;
             SELECT live_universe_changed(1);
             COMMIT;",
        )
        .await
        .unwrap();
    let events = reader.read().await;
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].event_type, "universe.changed");
    assert_eq!(
        events[0].audience,
        LiveAudience::Universe { universe_id: 1 }
    );
    // The next user of the same connection is not affected, however the
    // transaction ended: committed, rolled back, or failed.
    for end in ["COMMIT", "ROLLBACK", "SELECT 1/0"] {
        let ended = world
            .client
            .batch_execute(&format!(
                "BEGIN; SET LOCAL universus.live_events = 'off'; {end};"
            ))
            .await;
        assert_eq!(ended.is_err(), end.starts_with("SELECT"));
        if ended.is_err() {
            world.client.batch_execute("ROLLBACK").await.unwrap();
        }
        notice(&world.client, &world.attacker).await;
        assert_eq!(
            reader.seen_by(&world.attacker).await,
            ["notification.created"],
            "after {end}"
        );
    }
}

/// What the triggers cost a single write and a whole battle. Prints the numbers
/// and refuses only an order of magnitude, since test machines vary.
#[tokio::test(flavor = "multi_thread")]
async fn triggers_add_little_to_a_write_and_a_battle() {
    let world = World::create().await;
    let tables = world
        .client
        .query(
            "SELECT DISTINCT tgrelid::REGCLASS::TEXT FROM pg_trigger WHERE tgname LIKE 'live\\_%'",
            &[],
        )
        .await
        .unwrap();
    assert!(tables.len() > 10);
    let mut times = [[Duration::ZERO; 2]; 2];
    for round in 0..12 {
        let on = round % 2;
        for table in &tables {
            let table = table.get::<_, String>(0);
            let mode = ["DISABLE", "ENABLE"][on];
            let names = world
                .client
                .query(
                    "SELECT tgname::TEXT FROM pg_trigger
                     WHERE tgrelid = $1::TEXT::REGCLASS AND tgname LIKE 'live\\_%'",
                    &[&table],
                )
                .await
                .unwrap();
            for name in names {
                let name = name.get::<_, String>(0);
                world
                    .client
                    .batch_execute(&format!("ALTER TABLE {table} {mode} TRIGGER {name}"))
                    .await
                    .unwrap();
            }
        }
        let start = Instant::now();
        for _ in 0..100 {
            notice(&world.client, &world.attacker).await;
        }
        times[0][on] += start.elapsed();
        world
            .stock(world.attacker.planet_id, "battleship = 200")
            .await;
        world
            .stock(world.defender.planet_id, "rocket_launcher = 30")
            .await;
        world
            .launch(world.mission(
                &format!("attack{round}"),
                "attack",
                "planet",
                &[("battleship", 200)],
            ))
            .await
            .unwrap();
        world.make_due().await;
        let start = Instant::now();
        assert_eq!(world.tick().await.failed, 0);
        times[1][on] += start.elapsed();
        world.make_due().await;
        world.tick().await;
    }
    for (name, count, [off, on]) in [("insert", 600, times[0]), ("battle", 6, times[1])] {
        println!(
            "COST {name}: triggers off {:?}, on {:?}",
            off / count,
            on / count
        );
        assert!(on < off * 5, "{name}: {off:?} {on:?}");
    }
}

/// Step 226 on a database with rows. Step 149 has such a test in chat_postgres.
#[tokio::test(flavor = "multi_thread")]
async fn the_steps_work_on_a_database_that_is_already_at_225() {
    let db = TestDatabase::create_empty().await;
    db.migrate_through(225).await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash, universe_id)
             VALUES (101, 'Old', 'old@example.test', '!', 1);
             INSERT INTO notifications (user_id, notification_type_id, title, message)
             VALUES (101, (SELECT MIN(id) FROM notification_types), 'a', 'b')",
        )
        .await
        .unwrap();
    db.migrate().await;
    let mut reader = Reader::new(&db.database()).await;
    assert!(reader.read().await.is_empty(), "old rows are no events");
    client
        .execute("UPDATE notifications SET is_read = TRUE", &[])
        .await
        .unwrap();
    let events = reader.read().await;
    assert_eq!(for_player(&events, 101), ["notification.read"]);
    let LiveContent::Hint(payload) = &events[0].content else {
        panic!("{events:?}");
    };
    assert_eq!(payload, &json!({}));
}
