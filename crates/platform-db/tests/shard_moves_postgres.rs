//! Moving a universe between two databases while others play (SHD-016 to
//! SHD-018).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use platform_db::{
    Database, DirectoryError, MoveError, MoveStop, ShardConnection, ShardMovePhase, ShardRouter,
    UniverseActor, UniverseCreateInput, UniverseMover,
};
use platform_testkit::{TestDatabase, TestServer};
use tokio_postgres::Client;

const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};

struct Pair {
    dbs: [TestDatabase; 2],
    clients: [Client; 2],
    router: ShardRouter,
    moved: i64,
    other: i64,
}

fn connection(shard_id: &str, database_url: String) -> ShardConnection {
    ShardConnection {
        shard_id: shard_id.to_string(),
        database_url,
    }
}

async fn universe(database: &Database, name: &str) -> i64 {
    database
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
        .id
}

async fn seed(client: &Client, universe: i64, players: i32) {
    client
        .batch_execute(&format!(
            "UPDATE universes SET state = 'online', maintenance_started_at = NULL
             WHERE id = {universe};
             INSERT INTO users (username, email, password_hash, universe_id)
             SELECT 'u{universe}_' || i, 'u{universe}_' || i || '@example.test', 'x', {universe}
             FROM generate_series(1, {players}) AS i;
             INSERT INTO planets (user_id, universe_id, name, galaxy, system, position, metal,
                                  small_cargo)
             SELECT id, universe_id, 'P' || k, (rn * 2 + k) / 1600 % 9 + 1,
                    (rn * 2 + k) / 4 % 400 + 1, (rn * 2 + k) % 4 + 5 + (rn / 7200) * 4,
                    1000 + rn, rn
             FROM (SELECT id, universe_id, row_number() OVER (ORDER BY id) AS rn
                   FROM users WHERE universe_id = {universe}) AS player,
                  generate_series(0, 1) AS k;
             INSERT INTO research (user_id)
             SELECT id FROM users WHERE universe_id = {universe} ON CONFLICT DO NOTHING;
             INSERT INTO moons (universe_id, planet_id, user_id, name, diameter, total_fields,
                                used_fields, metal)
             SELECT universe_id, id, user_id, 'M', 5000, 20, 0, 77
             FROM planets WHERE universe_id = {universe} AND id % 5 = 0;
             INSERT INTO notifications (user_id, notification_type_id, title, message)
             SELECT id, (SELECT MIN(id) FROM notification_types), 'a', 'b'
             FROM users WHERE universe_id = {universe};
             INSERT INTO combat_reports (universe_id, attacker_id, defender_id, planet_galaxy,
                                         planet_system, planet_position, rounds, winner,
                                         attacker_losses, defender_losses)
             SELECT universe_id, id, id, 1, 1, 1, '[]', 'attacker', '{{}}', '{{}}'
             FROM users, generate_series(1, 3) WHERE universe_id = {universe};"
        ))
        .await
        .expect("seed");
}

impl Pair {
    async fn open(players: i32) -> Self {
        let dbs = [TestDatabase::create().await, TestDatabase::create().await];
        Self::on(dbs, players).await
    }

    async fn on(dbs: [TestDatabase; 2], players: i32) -> Self {
        let router = ShardRouter::connect(
            Some(&dbs[0].connection_url()),
            &[
                connection("shard-1", dbs[0].connection_url()),
                connection("shard-2", dbs[1].connection_url()),
            ],
            vec![7; 32],
        )
        .unwrap();
        router.start().await.unwrap();
        for shard in router.shards() {
            router.maintain_shard(shard).await.unwrap();
        }
        let clients = [dbs[0].client().await, dbs[1].client().await];
        let database = dbs[0].database();
        let moved = universe(&database, "Moved").await;
        let other = universe(&database, "Other").await;
        for id in [moved, other] {
            seed(&clients[0], id, players).await;
        }
        for shard in router.shards() {
            router.maintain_shard(shard).await.unwrap();
        }
        Self {
            dbs,
            clients,
            router,
            moved,
            other,
        }
    }

    fn mover(&self, holder: &str) -> UniverseMover {
        UniverseMover::new(
            self.router.clone(),
            &[
                connection("shard-1", self.dbs[0].owner_url()),
                connection("shard-2", self.dbs[1].owner_url()),
            ],
        )
        .unwrap()
        .alone(holder)
    }

    async fn ask(&self) -> i64 {
        self.clients[0]
            .query_one(
                "INSERT INTO shard_moves (universe_id, source_shard_id, target_shard_id)
                 VALUES ($1, 'shard-1', 'shard-2') RETURNING id",
                &[&self.moved],
            )
            .await
            .unwrap()
            .get(0)
    }

    /// Everything of the universe that was seeded, wherever it is.
    async fn held(&self, shard: usize, universe: i64) -> String {
        self.clients[shard]
            .query_one(
                "SELECT concat_ws(' ',
                    (SELECT COUNT(*) FROM universes WHERE id = $1),
                    (SELECT state FROM universes WHERE id = $1),
                    (SELECT COUNT(*) || md5(string_agg(users::TEXT, '' ORDER BY id))
                     FROM users WHERE universe_id = $1),
                    (SELECT COUNT(*) || md5(string_agg(planets::TEXT, '' ORDER BY id))
                     FROM planets WHERE universe_id = $1),
                    (SELECT COUNT(*) || md5(string_agg(moons::TEXT, '' ORDER BY id))
                     FROM moons WHERE universe_id = $1),
                    (SELECT COUNT(*) FROM combat_reports WHERE universe_id = $1),
                    (SELECT COUNT(*) FROM research JOIN users ON users.id = user_id
                     WHERE universe_id = $1),
                    (SELECT COUNT(*) FROM notifications JOIN users ON users.id = user_id
                     WHERE universe_id = $1))",
                &[&universe],
            )
            .await
            .unwrap()
            .get(0)
    }

    async fn number(&self, shard: usize, query: &str) -> i64 {
        self.clients[shard]
            .query_one(query, &[])
            .await
            .unwrap()
            .get(0)
    }
}

fn once_at(place: &'static str) -> MoveStop {
    let used = AtomicBool::new(false);
    Arc::new(move |here| here == place && !used.swap(true, Ordering::SeqCst))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_table_has_a_rule_for_moves() {
    let db = TestDatabase::create().await;
    let unknown: Vec<String> = db
        .client()
        .await
        .query(
            "SELECT table_name FROM universe_move_rules() WHERE kind IS NULL ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    assert!(
        unknown.is_empty(),
        "say in universe_move_exceptions what a move does with {unknown:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_universe_moves_whole_and_leaves_nothing() {
    let pair = Pair::open(40).await;
    // Rights for all universes belong to the person as well.
    pair.clients[0]
        .batch_execute(&format!(
            "INSERT INTO staff_role_grants (user_id, role_id, reason)
             SELECT (SELECT MIN(id) FROM users WHERE universe_id = {}), id, 'test'
             FROM roles WHERE name = 'mod'",
            pair.moved
        ))
        .await
        .unwrap();
    // What an assistant asked for goes with the person who asked, also when it is
    // about a universe that stays, or was decided by somebody who stays. So does
    // what the anti-cheat rules have noted.
    pair.clients[0]
        .batch_execute(&format!(
            "INSERT INTO mcp_approvals (universe_id, user_id, tool, permission, command_id,
                                        arguments, status, decided_by, decided_at)
             SELECT about.id, asked.id, 'warn_player', 'users.warn', 'command-' || about.id, '{{}}',
                    about.status, decided.id, CASE WHEN about.status = 'done' THEN now() END
             FROM (VALUES ({other}, 'waiting'), ({moved}, 'done')) AS about (id, status)
             CROSS JOIN (SELECT MIN(id) AS id FROM users WHERE universe_id = {moved}) AS asked
             LEFT JOIN (SELECT MIN(id) AS id FROM users WHERE universe_id = {other}) AS decided
               ON about.status = 'done';
             INSERT INTO antiabuse_passages (from_id, to_id, way, at, value)
             SELECT MIN(id), MAX(id), 'trade', now(), 5 FROM users WHERE universe_id = {moved};
             INSERT INTO antiabuse_request_days (user_id, day, orders)
             SELECT MIN(id), CURRENT_DATE, 3 FROM users WHERE universe_id = {moved}",
            moved = pair.moved,
            other = pair.other,
        ))
        .await
        .unwrap();
    let before = pair.held(0, pair.moved).await;
    let other = pair.held(0, pair.other).await;
    let plan = pair
        .router
        .plan_universe_move(pair.moved, "shard-2")
        .await
        .unwrap();
    assert_eq!((plan.players, plan.blockers.as_slice()), (40, &[][..]));

    let move_id = pair.ask().await;
    let done = pair.mover("one").work().await.unwrap().unwrap();
    assert_eq!((done.id, done.phase), (move_id, ShardMovePhase::Done));
    assert_eq!((done.rows_total, done.rows_copied), (plan.rows, plan.rows));
    assert!(done.maintenance_seconds.is_some());

    assert_eq!(pair.held(1, pair.moved).await, before);
    assert_eq!(pair.held(0, pair.other).await, other);
    for table in ["universes", "users", "planets", "moons", "combat_reports"] {
        let column = if table == "universes" {
            "id"
        } else {
            "universe_id"
        };
        let query = format!(
            "SELECT COUNT(*) FROM {table} WHERE {column} = {}",
            pair.moved
        );
        assert_eq!(pair.number(0, &query).await, 0, "{table}");
    }
    let shard = pair
        .router
        .shard_of_universe(pair.moved)
        .await
        .unwrap()
        .unwrap();
    // A router may remember the old place for a while, but not one that was
    // told of the move beforehand.
    let fresh = ShardRouter::connect(
        Some(&pair.dbs[0].connection_url()),
        &[
            connection("shard-1", pair.dbs[0].connection_url()),
            connection("shard-2", pair.dbs[1].connection_url()),
        ],
        vec![7; 32],
    )
    .unwrap();
    let place = fresh.shard_of_universe(pair.moved).await.unwrap().unwrap();
    assert_eq!(place.shard_id(), "shard-2", "{}", shard.shard_id());
    let rights = "SELECT COUNT(*) FROM staff_role_grants";
    assert_eq!(
        (pair.number(0, rights).await, pair.number(1, rights).await),
        (0, 1)
    );
    for (table, rows) in [
        ("mcp_approvals", 2),
        ("antiabuse_passages", 1),
        ("antiabuse_request_days", 1),
    ] {
        let query = format!("SELECT COUNT(*) FROM {table}");
        assert_eq!(
            (pair.number(0, &query).await, pair.number(1, &query).await),
            (0, rows),
            "{table}"
        );
    }
    let copies = "SELECT COUNT(*) FROM pg_namespace WHERE nspname LIKE 'arriving%'";
    assert_eq!(pair.number(1, copies).await, 0);

    // And back again, over the entries that stand for its players.
    pair.clients[0]
        .execute(
            "INSERT INTO shard_moves (universe_id, source_shard_id, target_shard_id)
             VALUES ($1, 'shard-2', 'shard-1')",
            &[&pair.moved],
        )
        .await
        .unwrap();
    let back = pair.mover("two").work().await.unwrap().unwrap();
    assert_eq!(back.phase, ShardMovePhase::Done, "{:?}", back.last_error);
    assert_eq!(pair.held(0, pair.moved).await, before);
}

/// The process ends at each step, and another one takes over.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_kill_at_any_step_loses_nothing() {
    for place in [
        "copy begun",
        "copying",
        "freezing",
        "maintenance",
        "closed",
        "before the locks",
        "compared",
        "arrived but not committed",
        "left but not committed",
        "only on the target",
        "committed",
        "not in the directory yet",
    ] {
        let pair = Pair::open(12).await;
        let before = pair.held(0, pair.moved).await;
        pair.ask().await;
        let stopped = pair.mover("dead").work_until(Some(once_at(place))).await;
        assert_eq!(stopped, Err(MoveError::LeaseLost), "{place}");
        // The dead one never gives its lease back.
        pair.clients[0]
            .execute("UPDATE service_leases SET expires_at = now()", &[])
            .await
            .unwrap();
        let mover = pair.mover("next");
        let mut done = None;
        for _ in 0..4 {
            match mover.work().await {
                Ok(ended) => {
                    done = ended;
                    break;
                }
                Err(error) => eprintln!("{place}: {error}"),
            }
        }
        let done = done.unwrap_or_else(|| panic!("{place}: not finished"));
        assert_eq!(done.phase, ShardMovePhase::Done, "{place}");
        assert_eq!(pair.held(1, pair.moved).await, before, "{place}");
        let left = format!(
            "SELECT COUNT(*) FROM users WHERE universe_id = {}",
            pair.moved
        );
        assert_eq!(pair.number(0, &left).await, 0, "{place}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn staff_can_cancel_until_the_universe_has_left() {
    for (place, returns) in [
        ("copying", true),
        ("closed", true),
        ("only on the target", false),
    ] {
        let pair = Pair::open(5).await;
        let before = pair.held(0, pair.moved).await;
        let move_id = pair.ask().await;
        pair.mover("dead")
            .work_until(Some(once_at(place)))
            .await
            .unwrap_err();
        pair.clients[0]
            .batch_execute(
                "UPDATE service_leases SET expires_at = now();
                 UPDATE shard_moves SET cancel_requested = TRUE",
            )
            .await
            .unwrap();
        let mover = pair.mover("next");
        while mover.work().await.is_err() {}
        let ended = pair.router.universe_move(move_id).await.unwrap().unwrap();
        let (phase, shard) = if returns {
            (ShardMovePhase::Cancelled, 0)
        } else {
            (ShardMovePhase::Done, 1)
        };
        assert_eq!(ended.phase, phase, "{place}");
        assert_eq!(pair.held(shard, pair.moved).await, before, "{place}");
        let open = "SELECT COUNT(*) FROM directory_universes
                    WHERE move_id IS NOT NULL OR closed_for_move";
        assert_eq!(pair.number(0, open).await, 0, "{place}");
    }
}

/// A process that stood still while another one took over writes nothing more.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replaced_process_is_refused() {
    let pair = Pair::open(5).await;
    pair.ask().await;
    let clients = pair.dbs[0].client().await;
    let runtime = tokio::runtime::Handle::current();
    let steal: MoveStop = Arc::new(move |place| {
        if place == "arrived but not committed" {
            tokio::task::block_in_place(|| {
                runtime.block_on(async {
                    clients
                        .batch_execute(
                            "UPDATE service_leases SET expires_at = now()
                             WHERE name = 'universe-move';
                             SELECT lease_acquire('universe-move', 'thief', 60)",
                        )
                        .await
                        .unwrap();
                });
            });
        }
        false
    });
    let before = pair.held(0, pair.moved).await;
    let result = pair.mover("slow").work_until(Some(steal)).await;
    // It had both transactions ready. The universe is whole on exactly one side.
    assert_eq!(result, Err(MoveError::LeaseLost));
    let mut whole = 0;
    for shard in 0..2 {
        let here = pair.held(shard, pair.moved).await;
        whole += i32::from(here.split(' ').nth(2) == before.split(' ').nth(2));
    }
    assert_eq!(whole, 1);
    // And while the other one holds the lease, nobody else begins.
    assert_eq!(pair.mover("third").work().await, Ok(None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_is_in_the_way_is_named_and_changes_nothing() {
    let pair = Pair::open(3).await;
    pair.clients[1]
        .batch_execute(&format!(
            "INSERT INTO users (username, email, password_hash, universe_id)
             VALUES ('u{}_1', 'someone@example.test', 'x', 1000001);
             DELETE FROM universus_schema_migrations
             WHERE version = (SELECT MAX(version) FROM universus_schema_migrations)",
            pair.moved
        ))
        .await
        .unwrap();
    // Somebody of the other universe looks after this one.
    pair.clients[0]
        .batch_execute(&format!(
            "UPDATE directory_shards SET state = 'draining' WHERE shard_id = 'shard-2';
             SET app.staff_audited = 'yes';
             INSERT INTO staff_role_grants (user_id, role_id, universe_id, reason)
             SELECT (SELECT MIN(id) FROM users WHERE universe_id = {}),
                    (SELECT id FROM roles WHERE name = 'mod'), {}, 'helps out'",
            pair.other, pair.moved
        ))
        .await
        .unwrap();
    let plan = pair
        .router
        .plan_universe_move(pair.moved, "shard-2")
        .await
        .unwrap();
    let codes: Vec<_> = plan.blockers.iter().map(|blocker| blocker.code).collect();
    assert_eq!(
        codes,
        [
            "target_draining",
            "schema_differs",
            "accounts_taken",
            "rights_across"
        ]
    );
    let before = pair.held(0, pair.moved).await;
    let move_id = pair.ask().await;
    pair.mover("one").work().await.unwrap_err();
    let ended = pair.router.universe_move(move_id).await.unwrap().unwrap();
    assert_eq!(ended.phase, ShardMovePhase::Cancelled);
    assert!(ended.last_error.unwrap().starts_with("target_draining"));
    assert_eq!(pair.held(0, pair.moved).await, before);
}

/// Common settings follow the first shard, also what refers to its staff.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn common_tables_follow_the_first_shard() {
    // Migrated by itself, so at another time.
    let second = TestServer::start().await.create_database().await;
    let pair = Pair::on([TestDatabase::create().await, second], 2).await;
    let mover = pair.mover("one");
    // Without any of them, so that every table is written.
    let tables: Vec<String> = pair.clients[1]
        .query(
            "SELECT table_name FROM universe_move_rules() WHERE kind = 'platform'",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect();
    let empty: String = tables
        .iter()
        .map(|table| format!("DELETE FROM {table}; "))
        .collect();
    pair.clients[1]
        .batch_execute(&format!(
            "SET session_replication_role = replica; {empty}
             SET session_replication_role = origin"
        ))
        .await
        .unwrap();
    mover.copy_common_tables("shard-2").await.unwrap();
    for table in &tables {
        let count = format!("SELECT COUNT(*) FROM {table}");
        assert_eq!(
            pair.number(1, &count).await,
            pair.number(0, &count).await,
            "{table}"
        );
    }
    assert_eq!(mover.copy_common_tables("shard-2").await, Ok(0));
    let guarded = "SELECT COUNT(*) FROM pg_trigger
                   WHERE tgname = 'mcp_policy_versions_stay' AND tgenabled = 'O'";
    assert_eq!(pair.number(1, guarded).await, 1);
    pair.clients[0]
        .batch_execute(&format!(
            "SET app.staff_audited = 'yes';
             UPDATE staff_security_settings SET idle_minutes = 17;
             INSERT INTO roles (name, description, protected) VALUES ('helper', 'x', FALSE);
             UPDATE payment_settings
             SET updated_by = (SELECT MIN(id) FROM users WHERE universe_id = {})",
            pair.moved
        ))
        .await
        .unwrap();
    assert_eq!(mover.copy_common_tables("shard-2").await, Ok(3));
    let same = "SELECT COUNT(*) FROM staff_security_settings, roles, payment_settings
                JOIN users ON users.id = payment_settings.updated_by AND users.universe_id = 0
                WHERE idle_minutes = 17 AND roles.name = 'helper'";
    assert_eq!(pair.number(1, same).await, 1);
    pair.clients[0]
        .batch_execute("SET app.staff_audited = 'yes'; DELETE FROM roles WHERE name = 'helper'")
        .await
        .unwrap();
    assert_eq!(mover.copy_common_tables("shard-2").await, Ok(1));
}

/// 10,000 players move from one server to another. Measures how long it takes
/// and how long a player of another universe waits at most.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_thousand_players_move_while_others_play() {
    let second = TestServer::start().await.create_database().await;
    let pair = Pair::on([TestDatabase::create().await, second], 10_000).await;
    for db in &pair.dbs {
        println!("on {}", db.server().container_name());
    }
    let before = pair.held(0, pair.moved).await;
    let rows = pair
        .router
        .plan_universe_move(pair.moved, "shard-2")
        .await
        .unwrap()
        .rows;
    let stop = Arc::new(AtomicBool::new(false));
    let play = |universe: i64| {
        let (router, stop) = (pair.router.clone(), stop.clone());
        tokio::spawn(async move {
            let (mut longest, mut turns, mut closed) = (Duration::ZERO, 0_i64, 0_i64);
            while !stop.load(Ordering::SeqCst) {
                let start = Instant::now();
                match router.shard_of_universe(universe).await {
                    Ok(Some(shard)) => {
                        let database = shard.database();
                        let _ = database.universe_stats(universe).await;
                        database
                            .process_due_fleet_missions("tick", 10, 30)
                            .await
                            .unwrap();
                        turns += 1;
                    }
                    Err(DirectoryError::Moving) => closed += 1,
                    other => panic!("{:?}", other.err()),
                }
                longest = longest.max(start.elapsed());
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            (longest, turns, closed)
        })
    };
    let (others, own) = (play(pair.other), play(pair.moved));
    // A player of another universe writes all the time as well.
    let writer = {
        let (client, stop, universe) = (pair.dbs[0].client().await, stop.clone(), pair.other);
        tokio::spawn(async move {
            let (mut longest, mut written) = (Duration::ZERO, 0_i64);
            while !stop.load(Ordering::SeqCst) {
                let start = Instant::now();
                client
                    .execute(
                        "UPDATE planets SET metal = metal + 1
                         WHERE id = (SELECT MIN(id) FROM planets WHERE universe_id = $1)",
                        &[&universe],
                    )
                    .await
                    .unwrap();
                written += 1;
                longest = longest.max(start.elapsed());
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            (longest, written)
        })
    };
    pair.ask().await;
    let start = Instant::now();
    let done = pair.mover("one").work().await.unwrap().unwrap();
    let took = start.elapsed();
    stop.store(true, Ordering::SeqCst);
    let (longest, turns, _) = others.await.unwrap();
    let (_, own_turns, closed) = own.await.unwrap();
    let (longest_write, written) = writer.await.unwrap();
    println!(
        "moved {rows} rows of 10000 players in {took:?}, {:.1} s of it in maintenance; \
         others took {turns} turns and wrote {written} times, waiting {longest:?} and \
         {longest_write:?} at most; own players {own_turns} turns, {closed} refused",
        done.maintenance_seconds.unwrap()
    );
    assert_eq!(done.phase, ShardMovePhase::Done);
    assert_eq!(pair.held(1, pair.moved).await, before);
    assert!(longest.max(longest_write) < Duration::from_secs(1));
    let planet = format!(
        "SELECT metal - 1001 FROM planets
         WHERE id = (SELECT MIN(id) FROM planets WHERE universe_id = {})",
        pair.other
    );
    assert_eq!(pair.number(0, &planet).await, written);
}
