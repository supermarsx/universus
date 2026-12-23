//! A merge of universes while the rest of the shard plays on.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use game_universe::{LocalizedText, UniverseState};
use platform_db::{
    Database, FleetLaunchInput, FleetSourceKind, FleetWriteError, LiveAudience, MissileLaunchInput,
    UniverseActor, UniverseChange, UniverseCreateInput, UniverseLandingInput, UniverseMergeError,
    UniverseMergePhase, UniverseWriteError,
};
use platform_testkit::TestDatabase;
use tokio_postgres::Client;

const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};

async fn universe(database: &Database, name: &str) -> i64 {
    let id = database
        .create_universe(
            UniverseCreateInput {
                name: name.to_string(),
                speed: 3,
                registration_open: true,
                seed: Some(42),
            },
            ADMIN,
        )
        .await
        .expect("create universe")
        .id;
    set_state(database, id, UniverseState::Online).await;
    id
}

async fn set_state(database: &Database, id: i64, next: UniverseState) {
    let notice = LocalizedText::new();
    database
        .change_universe(id, UniverseChange::State { next, notice }, ADMIN)
        .await
        .expect("change state");
}

/// `players` with two planets each. Universes seeded alike collide everywhere.
async fn seed(client: &Client, universe: i64, players: i32) {
    client
        .batch_execute(&format!(
            "INSERT INTO users (username, email, password_hash, universe_id)
             SELECT 'u{universe}_' || i, 'u{universe}_' || i || '@example.test', 'x', {universe}
             FROM generate_series(1, {players}) AS i;
             INSERT INTO planets (user_id, universe_id, name, galaxy, system, position, metal,
                                  crystal, deuterium, metal_mine, solar_plant, small_cargo,
                                  last_resource_update)
             SELECT id, universe_id, 'P' || k, 1, (rn * 2 + k) / 4 + 1, (rn * 2 + k) % 4 + 5,
                    1000 + rn, 2000 + rn, 3000 + rn, 5, 10, rn, now() - INTERVAL '2 hours'
             FROM (SELECT id, universe_id, row_number() OVER (ORDER BY id) AS rn
                   FROM users WHERE universe_id = {universe}) AS player,
                  generate_series(0, 1) AS k;
             INSERT INTO research (user_id)
             SELECT id FROM users WHERE universe_id = {universe} ON CONFLICT DO NOTHING;
             INSERT INTO moons (universe_id, planet_id, user_id, name, diameter, total_fields,
                                used_fields, metal)
             SELECT universe_id, id, user_id, 'M', 5000, 20, 0, 77
             FROM planets WHERE universe_id = {universe} AND id % 5 = 0;
             INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy,
                                         planet_system, planet_position, rounds, winner,
                                         attacker_losses, defender_losses)
             SELECT universe_id, id, id, 1, 1, 1, '[]', 'attacker', '{{}}', '{{}}'
             FROM users, generate_series(1, 3) WHERE universe_id = {universe};"
        ))
        .await
        .expect("seed");
}

/// A transaction of a third universe is open when the merge starts, as one
/// always is on a busy shard, and others keep coming.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_merge_neither_waits_for_nor_stops_another_universe() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, target) = (
        universe(&database, "Source").await,
        universe(&database, "Target").await,
    );
    for id in [1, source, target] {
        seed(&client, id, 60).await;
    }
    for id in [source, target] {
        set_state(&database, id, UniverseState::Maintenance).await;
    }
    let plan = database.plan_universe_merge(source, target).await.unwrap();

    let mut other = db.client().await;
    let open = other.transaction().await.unwrap();
    open.execute(
        "UPDATE planets SET metal = metal + 1 WHERE universe_id = 1 AND name = 'P1'",
        &[],
    )
    .await
    .unwrap();

    let reader = database.clone();
    let player = client
        .query_one("SELECT MIN(id) FROM users WHERE universe_id = 1", &[])
        .await
        .unwrap()
        .get::<_, i32>(0)
        .to_string();
    let events_before = database.live_cursor().await.unwrap();
    let (stop, mut stopped) = tokio::sync::watch::channel(false);
    let writer = db.client().await;
    let play = tokio::spawn(async move {
        let mut longest = Duration::ZERO;
        let mut told = 0;
        while !*stopped.borrow_and_update() {
            let start = Instant::now();
            reader.universe_stats(1).await.unwrap();
            reader
                .process_due_fleet_missions("tick", 10, 30)
                .await
                .unwrap();
            reader.update_account_last_login(&player).await.unwrap();
            writer
                .execute(
                    "INSERT INTO notifications (user_id, notification_type_id, title, message)
                     SELECT $1, MIN(id), 'a', 'b' FROM notification_types",
                    &[&player.parse::<i32>().unwrap()],
                )
                .await
                .unwrap();
            told += 1;
            longest = longest.max(start.elapsed());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        (longest, told)
    });
    let merged = database
        .merge_universes(source, target, &plan.digest, ADMIN)
        .await;
    stop.send(true).unwrap();
    let (longest, told) = play.await.unwrap();
    open.rollback().await.unwrap();
    merged.expect("the merge does not need the tables for itself");
    assert!(longest < Duration::from_secs(2), "waited {longest:?}");

    // RTM: the two universes hear of it once each, however late somebody looks,
    // and the third keeps getting all of its own.
    let (events, _) = database.read_live_events(&events_before).await.unwrap();
    let mut universes = Vec::new();
    let mut players = 0;
    for event in &events {
        match &event.audience {
            LiveAudience::Universe { universe_id } => universes.push(*universe_id),
            LiveAudience::Player { universe_id: 1, .. } => players += 1,
            other => panic!("{other:?} got {}", event.event_type),
        }
    }
    assert_eq!(universes, [source, target]);
    assert!(told > 3, "{told}");
    assert_eq!(players, told);
}

/// Everything a universe pair holds, however far a merge has come.
async fn held(client: &Client) -> String {
    client
        .query_one(
            "SELECT concat_ws(' ',
                 (SELECT COUNT(*) FROM users), (SELECT COUNT(*) FROM planets),
                 (SELECT SUM(small_cargo) FROM planets), (SELECT COUNT(*) FROM moons),
                 (SELECT SUM(metal) FROM moons), (SELECT COUNT(*) FROM combat_reports),
                 (SELECT SUM(crystal) FROM planets))",
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

async fn two_seeded(database: &Database, client: &Client, players: i32) -> (i64, i64) {
    let pair = (
        universe(database, "Source").await,
        universe(database, "Target").await,
    );
    for id in [pair.0, pair.1] {
        seed(client, id, players).await;
        set_state(database, id, UniverseState::Maintenance).await;
    }
    pair
}

/// Whether players, planets and moons are all on one side.
async fn sides(client: &Client, source: i64) -> Vec<i64> {
    let row = client
        .query_one(
            "SELECT (SELECT COUNT(*) FROM users WHERE universe_id = $1),
                    (SELECT COUNT(*) FROM planets WHERE universe_id = $1),
                    (SELECT COUNT(*) FROM moons WHERE universe_id = $1)",
            &[&source],
        )
        .await
        .unwrap();
    (0..3).map(|index| row.get(index)).collect()
}

/// The connection is lost at any point of any step: the server ends it as it
/// does when a process is killed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_worker_may_die_at_any_step() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, target) = two_seeded(&database, &client, 150).await;
    // Mines stand still, so that the sums do not depend on the time.
    client
        .batch_execute("UPDATE planets SET metal_mine = 0; UPDATE universes SET speed = 1")
        .await
        .unwrap();
    let before = held(&client).await;
    let whole = sides(&client, source).await;
    let plan = database.plan_universe_merge(source, target).await.unwrap();
    let started = database
        .start_universe_merge(source, target, &plan.digest, ADMIN)
        .await
        .unwrap();
    assert_eq!(started.planets_total, 300);

    let mut kills = BTreeMap::<String, u64>::new();
    let mut phases = vec![started.phase];
    for round in 0.. {
        assert!(round < 2_000, "the merge does not end: {phases:?}");
        // The first tries in each phase die, each a little later than the last.
        let phase = format!("{:?}", phases.last().unwrap());
        let killed = kills.entry(phase).or_default();
        let worker = db.database();
        let step = tokio::spawn(async move { worker.advance_universe_merge().await });
        let mut seen = false;
        while *killed < 4 && !step.is_finished() {
            let working = "FROM pg_stat_activity
                 WHERE datname = current_database() AND pid <> pg_backend_pid()
                   AND state <> 'idle' AND backend_type = 'client backend'";
            if !seen {
                let sql = format!("SELECT COUNT(*) {working}");
                seen = client.query_one(&sql, &[]).await.unwrap().get::<_, i64>(0) > 0;
                continue;
            }
            tokio::time::sleep(Duration::from_millis(*killed * 3)).await;
            let sql = format!("SELECT pg_terminate_backend(pid) {working}");
            if !client.query(&sql, &[]).await.unwrap().is_empty() {
                *killed += 1;
                break;
            }
        }
        let _ = step.await.unwrap();
        let left = sides(&client, source).await;
        assert!(left == whole || left == [0, 0, 0], "half merged: {left:?}");
        assert_eq!(
            held(&client).await.rsplit_once(' ').unwrap().0,
            before.rsplit_once(' ').unwrap().0
        );
        let known = database
            .universe_merge_progress(source)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(known.phase, UniverseMergePhase::Cancelled, "{known:?}");
        if phases.last() != Some(&known.phase) {
            phases.push(known.phase);
        }
        if known.phase == UniverseMergePhase::Done {
            assert_eq!(known.planets_settled, 300);
            assert_eq!(known.notices_sent, 150);
            break;
        }
    }
    for phase in ["Settling", "Switching", "Moving", "Telling"] {
        assert!(kills.get(phase) > Some(&0), "{phase} was never interrupted");
    }
    let sent = client
        .query_one(
            "SELECT COUNT(*), COUNT(DISTINCT user_id) FROM notifications
             WHERE metadata->>'event' = 'planets_relocated'",
            &[],
        )
        .await
        .unwrap();
    assert_eq!((sent.get::<_, i64>(0), sent.get::<_, i64>(1)), (150, 150));
    let closed = database.get_universe(source).await.unwrap().unwrap();
    assert_eq!(closed.merged_into, Some(target));
}

#[tokio::test]
async fn the_universes_stay_as_they_are_while_they_merge() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, target) = two_seeded(&database, &client, 5).await;
    let third = universe(&database, "Third").await;
    let plan = database.plan_universe_merge(source, target).await.unwrap();
    database
        .start_universe_merge(source, target, &plan.digest, ADMIN)
        .await
        .unwrap();
    for id in [source, target] {
        for change in [
            UniverseChange::State {
                next: UniverseState::Online,
                notice: LocalizedText::new(),
            },
            UniverseChange::Speed {
                speed: Some(9),
                fleet_speed_multiplier_milli: None,
            },
        ] {
            let refused = database.change_universe(id, change, ADMIN).await;
            assert!(matches!(refused, Err(UniverseWriteError::Conflict(_))));
        }
    }
    // Only one merge at a time.
    let other = database
        .start_universe_merge(third, target, "any", ADMIN)
        .await;
    assert!(
        matches!(other, Err(UniverseMergeError::Running(_))),
        "{other:?}"
    );

    // Something changed that the reviewed plan does not contain: the merge ends
    // before the switch, and staff can read why.
    client
        .execute(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT MIN(user_id), universe_id, 'New', 5, 5, 5 FROM planets
             WHERE universe_id = $1 GROUP BY universe_id",
            &[&source],
        )
        .await
        .unwrap();
    while database
        .advance_universe_merge()
        .await
        .is_ok_and(|step| step.is_some())
    {}
    let known = database
        .universe_merge_progress(source)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(known.phase, UniverseMergePhase::Cancelled);
    assert!(known.cancel_reason.unwrap().contains("changed since"));
    set_state(&database, source, UniverseState::Online).await;
}

/// Players change over some time after their planets were credited, and read
/// them later still. Each stretch counts at the rate of its own universe.
#[tokio::test]
async fn the_time_between_settling_and_the_switch_is_paid_at_the_old_rate() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, target) = two_seeded(&database, &client, 1).await;
    client
        .batch_execute(&format!(
            "UPDATE universes SET speed = 6 WHERE id = {source};
             UPDATE universes SET speed = 1 WHERE id = {target};
             UPDATE production_rate_changes SET changed_at = now() - INTERVAL '90 days';
             INSERT INTO production_rate_changes
                 (rate, universe_id, value_before, value_after, changed_at)
             VALUES ('universe.speed', {target}, 50, 1, now() - INTERVAL '3 hours');
             INSERT INTO gameplay_modifiers (universe_id, effect, bonus_percent, source, starts_at)
             VALUES ({source}, 'metal', 100, 'event', now() - INTERVAL '9 days'),
                    ({target}, 'metal', 900, 'event', now() - INTERVAL '9 days');
             UPDATE planets SET metal_mine = 0;"
        ))
        .await
        .unwrap();
    let plan = database.plan_universe_merge(source, target).await.unwrap();
    database
        .merge_universes(source, target, &plan.digest, ADMIN)
        .await
        .unwrap();
    // As if settled five hours ago and switched one hour ago.
    client
        .batch_execute(
            "UPDATE universe_merges SET switched_at = now() - INTERVAL '1 hour';
             UPDATE planets SET metal = 0, last_resource_update = now() - INTERVAL '5 hours'
             WHERE merge_id IS NOT NULL",
        )
        .await
        .unwrap();
    let player = client
        .query_one(
            "SELECT MIN(user_id) FROM planets WHERE merge_id IS NOT NULL",
            &[],
        )
        .await
        .unwrap()
        .get::<_, i32>(0);
    let metal = database
        .gameplay_planets_for_user(&player.to_string())
        .await
        .unwrap()[0]
        .metal;
    // 4 h at speed 6 and 1 h at speed 1; the base income knows no bonus of mines.
    assert!(
        (750..=752).contains(&metal),
        "4 h at 180, 1 h at 30: {metal}"
    );
}

/// What a later step of the schema has to do for a table with a universe_id.
#[tokio::test]
async fn every_table_of_a_universe_is_ready_to_merge() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let faults = client
        .query(
            "SELECT format('%s: key %s must be DEFERRABLE INITIALLY IMMEDIATE',
                           key.conrelid::REGCLASS, key.conname)
             FROM pg_constraint AS key
             WHERE key.contype = 'f' AND NOT (key.condeferrable AND NOT key.condeferred)
               AND key.conrelid IN (SELECT universe_member_tables())
               AND key.confrelid IN (SELECT universe_member_tables())
               AND EXISTS (SELECT 1 FROM pg_attribute
                           WHERE attrelid = key.conrelid AND attnum = ANY (key.conkey)
                             AND attname = 'universe_id')
             UNION ALL
             SELECT format('%s: call universe_merge_exempt_trigger for %s',
                           tgrelid::REGCLASS, tgname)
             FROM pg_trigger
             WHERE tgrelid IN (SELECT universe_member_tables()) AND NOT tgisinternal
               AND tgtype & 17 = 17 AND tgattr::TEXT = ''
               AND pg_get_triggerdef(oid) NOT LIKE '%universe_merge_moves%'",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<_, String>(0))
        .collect::<Vec<_>>();
    assert!(faults.is_empty(), "{faults:#?}");
    // History grows with time and must not make the switch longer.
    let together = client
        .query(
            "SELECT name::TEXT FROM universe_switch_tables() AS name",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<_, String>(0))
        .collect::<Vec<_>>();
    for table in [
        "fleets",
        "fleet_mission_events",
        "combat_reports",
        "espionage_reports",
        "market_listings",
        "communication_outbox",
        "staff_audit_log",
    ] {
        assert!(!together.iter().any(|name| name == table), "{table}");
    }
}

/// Rows keep to their universe although their keys no longer contain it.
#[tokio::test]
async fn history_cannot_refer_to_another_universe() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let (source, target) = two_seeded(&database, &client, 2).await;
    for sql in [
        format!(
            "UPDATE combat_reports SET defender_id =
                 (SELECT MIN(id) FROM users WHERE universe_id = {target})
             WHERE universe_id = {source}"
        ),
        format!("UPDATE combat_reports SET universe_id = {target} WHERE universe_id = {source}"),
        format!("UPDATE users SET universe_id = {target} WHERE universe_id = {source}"),
        format!(
            "UPDATE combat_reports SET target_planet_id =
                 (SELECT MIN(id) FROM planets WHERE universe_id = {target})
             WHERE universe_id = {source}"
        ),
    ] {
        let refused = client.batch_execute(&sql).await.expect_err(&sql);
        assert_eq!(
            refused.code().map(|code| code.code()),
            Some("23503"),
            "{sql}"
        );
    }
}

/// How many statements wait for a lock now.
async fn waiting(client: &Client) -> i64 {
    let waiting = "SELECT COUNT(*) FROM pg_stat_activity
                   WHERE datname = current_database() AND wait_event_type = 'Lock'";
    client.query_one(waiting, &[]).await.unwrap().get(0)
}

/// Waits until this many statements wait for a lock.
async fn queue_of(client: &Client, wanted: i64) {
    let limit = Instant::now() + Duration::from_secs(20);
    while waiting(client).await < wanted {
        assert!(Instant::now() < limit, "nobody waits for the lock");
    }
}

/// Two universes in play whose announced merge is about to switch.
async fn at_the_switch(database: &Database, client: &Client) -> (i64, i64) {
    let pair = (
        universe(database, "Source").await,
        universe(database, "Target").await,
    );
    for id in [pair.0, pair.1] {
        seed(client, id, 5).await;
    }
    client
        .batch_execute("UPDATE planets SET metal_mine = 0")
        .await
        .unwrap();
    let input = UniverseLandingInput {
        landing_hours: 1,
        starts_automatically: true,
        text: LocalizedText::new(),
    };
    database
        .announce_universe_merge(pair.0, pair.1, &input, ADMIN)
        .await
        .unwrap();
    database.advance_universe_landing().await.unwrap();
    loop {
        let step = database.advance_universe_merge().await.unwrap().unwrap();
        if step.phase == UniverseMergePhase::Switching {
            return pair;
        }
    }
}

/// UNI-010: a cancel and the switch both wait for the universes, the cancel
/// first. It wins, nothing has moved, and the late switch does not cancel again
/// with a reason of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_that_gets_the_universes_first_wins() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let mut holder = db.client().await;
    let (source, target) = at_the_switch(&database, &client).await;
    let (before, whole) = (held(&client).await, sides(&client, source).await);
    let late = {
        let lock = holder.transaction().await.unwrap();
        lock.query("SELECT id FROM universes ORDER BY id FOR UPDATE", &[])
            .await
            .unwrap();
        let staff = database.clone();
        let cancel =
            tokio::spawn(async move { staff.cancel_universe_merge(source, "by staff").await });
        queue_of(&client, 1).await;
        let worker = database.clone();
        let switch = tokio::spawn(async move { worker.advance_universe_merge().await });
        queue_of(&client, 2).await;
        lock.commit().await.unwrap();
        let (cancelled, switched) = (cancel.await.unwrap(), switch.await.unwrap());
        match cancelled {
            Ok(merge) => {
                assert_eq!(merge.phase, UniverseMergePhase::Cancelled);
                switched
            }
            Err(other) => panic!("{other:?}"),
        }
    };
    assert!(
        matches!(late, Err(UniverseMergeError::Busy) | Ok(None)),
        "{late:?}"
    );
    let known = database
        .universe_merge_progress(source)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(known.phase, UniverseMergePhase::Cancelled);
    assert_eq!(known.cancel_reason.as_deref(), Some("by staff"));
    assert_eq!(sides(&client, source).await, whole, "nothing has moved");
    assert_eq!(held(&client).await, before);
    for id in [source, target] {
        let universe = database.get_universe(id).await.unwrap().unwrap();
        assert_eq!(universe.state, UniverseState::Online);
    }
    assert!(database.advance_universe_merge().await.unwrap().is_none());
}

/// The switch holds the universes and waits for one player when the cancel comes.
/// The cancel is refused, and the merge ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_that_comes_after_the_universes_are_taken_is_refused() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let mut holder = db.client().await;
    let (source, target) = at_the_switch(&database, &client).await;
    let (before, whole) = (held(&client).await, sides(&client, source).await);
    let lock = holder.transaction().await.unwrap();
    // The last lock of the switch: it has the universes, players and planets.
    lock.query(
        "SELECT id FROM moons WHERE universe_id = $1 FOR UPDATE",
        &[&source],
    )
    .await
    .unwrap();
    let worker = database.clone();
    let switch = tokio::spawn(async move { worker.advance_universe_merge().await });
    queue_of(&client, 1).await;
    let staff = database.clone();
    let cancel = tokio::spawn(async move { staff.cancel_universe_merge(source, "too late").await });
    queue_of(&client, 2).await;
    assert_eq!(
        sides(&client, source).await,
        whole,
        "nobody sees half of it"
    );
    lock.commit().await.unwrap();
    let switched = switch.await.unwrap().expect("the switch had the locks");
    assert_eq!(switched.unwrap().phase, UniverseMergePhase::Moving);
    let refused = cancel.await.unwrap();
    assert!(
        matches!(refused, Err(UniverseMergeError::Running(_))),
        "{refused:?}"
    );
    assert_eq!(sides(&client, source).await, [0, 0, 0], "all have moved");
    while database.advance_universe_merge().await.unwrap().is_some() {}
    let known = database
        .universe_merge_progress(source)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(known.phase, UniverseMergePhase::Done);
    assert_eq!(held(&client).await, before);
    let row = database.get_universe(target).await.unwrap().unwrap();
    assert_eq!(row.state, UniverseState::Online);

    // Orders that were let in for the old universe and waited until now: the
    // player and the planet exist, so they are asked to try again.
    let own = client
        .query_one(
            "SELECT user_id::TEXT, id::TEXT FROM planets WHERE name = 'P1' AND universe_id = $1
             ORDER BY id LIMIT 1",
            &[&target],
        )
        .await
        .unwrap();
    let (user_id, origin_planet_id) = (own.get::<_, String>(0), own.get::<_, String>(1));
    let fleet = FleetLaunchInput {
        user_id: user_id.clone(),
        universe_id: source,
        command_id: "late".to_string(),
        mission_type: "transport".to_string(),
        source_kind: FleetSourceKind::Planet,
        origin_planet_id: origin_planet_id.clone(),
        origin_moon_id: None,
        target_kind: "planet".to_string(),
        target_galaxy: 1,
        target_system: 1,
        target_position: 7,
        acs_group_id: None,
        ships: BTreeMap::from([("small_cargo".to_string(), 1)]),
        cargo_metal: 0,
        cargo_crystal: 0,
        cargo_deuterium: 0,
        speed_percent: 100,
        hold_seconds: 0,
    };
    let missiles = MissileLaunchInput {
        user_id,
        universe_id: source,
        command_id: "late".to_string(),
        origin_planet_id,
        target_galaxy: 1,
        target_system: 1,
        target_position: 7,
        missiles: 1,
        primary_target: None,
    };
    for refused in [
        database.launch_fleet(fleet).await.map(|_| ()),
        database.launch_missiles(missiles).await.map(|_| ()),
    ] {
        assert!(
            matches!(refused, Err(FleetWriteError::Retryable(_))),
            "{refused:?}"
        );
    }
}

/// Every column of every fleet, with its ships.
async fn fleets(client: &Client) -> String {
    client
        .query_one(
            "SELECT jsonb_agg(to_jsonb(fleet) || jsonb_build_object('crew',
                        (SELECT jsonb_agg(to_jsonb(ship) ORDER BY ship.ship_type)
                         FROM fleet_mission_ships AS ship WHERE ship.fleet_id = fleet.id))
                    ORDER BY fleet.id)::TEXT
             FROM fleets AS fleet",
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

/// UNI-010: the time for landing is over, and the step that brings the fleets
/// home waits for a lock while staff cancel. The cancel wins, and every fleet
/// flies on as it was sent.
async fn cancel_against_the_deadline(outbound: bool) {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let mut holder = db.client().await;
    let source = universe(&database, "Source").await;
    let target = universe(&database, "Target").await;
    for id in [source, target] {
        seed(&client, id, 5).await;
    }
    client
        .batch_execute("UPDATE research SET astrophysics = 1")
        .await
        .unwrap();
    let planets = client
        .query(
            "SELECT user_id::TEXT AS user_id, universe_id, MIN(id)::TEXT AS origin
             FROM planets WHERE universe_id IN ($1, $2)
             GROUP BY user_id, universe_id ORDER BY universe_id, planets.user_id",
            &[&source, &target],
        )
        .await
        .unwrap();
    for planet in &planets {
        let (user_id, universe_id) = (planet.get::<_, String>("user_id"), planet.get(1));
        let input = FleetLaunchInput {
            user_id: user_id.clone(),
            universe_id,
            command_id: "flight".to_string(),
            mission_type: "expedition".to_string(),
            source_kind: FleetSourceKind::Planet,
            origin_planet_id: planet.get("origin"),
            origin_moon_id: None,
            target_kind: "expedition_slot".to_string(),
            target_galaxy: 1,
            target_system: 9,
            target_position: 16,
            acs_group_id: None,
            ships: BTreeMap::from([("small_cargo".to_string(), 1)]),
            cargo_metal: 7,
            cargo_crystal: 5,
            cargo_deuterium: 3,
            speed_percent: 100,
            hold_seconds: 0,
        };
        let sent = database.launch_fleet(input).await.unwrap();
        if !outbound {
            database
                .recall_fleet(&user_id, universe_id, &sent.mission.id)
                .await
                .unwrap();
        }
    }
    let input = UniverseLandingInput {
        landing_hours: 1,
        starts_automatically: true,
        text: LocalizedText::new(),
    };
    database
        .announce_universe_merge(source, target, &input, ADMIN)
        .await
        .unwrap();
    // Tells the players, which the step at the deadline then need not do.
    database.advance_universe_landing().await.unwrap();
    client
        .batch_execute(
            "UPDATE universe_merges SET landing_until = now();
             UPDATE universes SET landing_until = now() WHERE landing_until IS NOT NULL;
             -- A fleet that was recalled at once would be home already.
             UPDATE fleets SET phase_due_at = now() + INTERVAL '1 hour'
             WHERE status = 'returning'",
        )
        .await
        .unwrap();
    let before = fleets(&client).await;
    let status = if outbound { "outbound" } else { "returning" };
    let under_way = client
        .query_one(
            "SELECT COUNT(*) FROM fleets WHERE status = $1 AND phase_due_at > now()",
            &[&status],
        )
        .await
        .unwrap();
    assert_eq!(under_way.get::<_, i64>(0), 10);

    let lock = holder.transaction().await.unwrap();
    let worker = database.clone();
    let step = async move { worker.advance_universe_landing().await };
    let staff = database.clone();
    let cancel = async move { staff.cancel_universe_merge(source, "by staff").await };
    let (step, cancelled) = if outbound {
        lock.query("SELECT id FROM fleets ORDER BY id FOR UPDATE", &[])
            .await
            .unwrap();
        let step = tokio::spawn(step);
        queue_of(&client, 1).await;
        let cancelled = cancel.await;
        assert!(!step.is_finished(), "the step still waits");
        lock.commit().await.unwrap();
        (step, cancelled)
    } else {
        lock.query("SELECT id FROM universes ORDER BY id FOR UPDATE", &[])
            .await
            .unwrap();
        let cancel = tokio::spawn(cancel);
        queue_of(&client, 1).await;
        let step = tokio::spawn(step);
        // A step that does not ask for the universes ends here.
        while !step.is_finished() && waiting(&client).await < 2 {}
        lock.commit().await.unwrap();
        (step, cancel.await.unwrap())
    };
    assert_eq!(cancelled.unwrap().phase, UniverseMergePhase::Cancelled);
    step.await.unwrap().unwrap();
    assert_eq!(fleets(&client).await, before);
}

/// Outbound fleets are turned one by one. The step waits for the first of them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_during_the_deadline_leaves_outbound_fleets_alone() {
    cancel_against_the_deadline(true).await;
}

/// Fleets on their way home are called in together. The step waits for the
/// universes, behind the cancel.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancel_during_the_deadline_leaves_returning_fleets_alone() {
    cancel_against_the_deadline(false).await;
}
