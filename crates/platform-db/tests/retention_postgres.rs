//! The daily deletion of old records (RET-001 to RET-009).
//!
//! Production reads the clock of the database, so the tests move the rows into
//! the past instead.

mod fleet_support;
mod privacy_support;

use std::collections::BTreeMap;
use std::time::Duration;

use platform_db::{retention_rules, Database, RetentionProgress, DATA_INVENTORY};
use platform_testkit::TestDatabase;
use privacy_support::{fill_the_operators, fill_with, in_the_past};
use tokio_postgres::Client;

const OLD: i32 = 601;
const HELD: i32 = 701;
const FRESH: i32 = 801;

async fn site() -> (TestDatabase, Database, Client) {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    client
        .batch_execute(
            "INSERT INTO users (id, universe_id, username, email, password_hash)
             SELECT id, 1, 'Person' || id, id || '@example.test', '!test!'
             FROM unnest(ARRAY[600, 601, 602, 700, 701, 702, 800, 801, 802]) AS id;
             UPDATE payment_settings SET financial_retention_months = 6;",
        )
        .await
        .unwrap();
    let database = db.database();
    (db, database, client)
}

async fn approve(client: &Client) {
    client
        .execute(
            "INSERT INTO retention_approvals (reason, counted) VALUES ('test', '{}')",
            &[],
        )
        .await
        .unwrap();
}

async fn hold(client: &Client, person: i32) {
    client
        .execute(
            "INSERT INTO privacy_legal_holds (universe_id, user_id, reason, review_on)
             VALUES (1, $1, 'A court asked for it', CURRENT_DATE + 30)",
            &[&person],
        )
        .await
        .unwrap();
}

async fn rows(client: &Client) -> BTreeMap<&'static str, i64> {
    let mut rows = BTreeMap::new();
    for table in DATA_INVENTORY {
        let count = client
            .query_one(&format!("SELECT count(*) FROM {}", table.name), &[])
            .await
            .unwrap();
        rows.insert(table.name, count.get(0));
    }
    rows
}

async fn run(database: &Database, worker: &str) -> u64 {
    let mut total = 0;
    for _ in 0..500 {
        match database
            .run_retention_slice(worker, Duration::from_secs(5))
            .await
            .unwrap()
        {
            RetentionProgress::Working { removed } => total += removed,
            RetentionProgress::Done => return total,
            other => panic!("{other:?}"),
        }
    }
    panic!("the deletion does not end");
}

async fn failures(client: &Client) -> Vec<String> {
    client
        .query(
            "SELECT rule || ': ' || last_error FROM retention_run_counts
             WHERE last_error IS NOT NULL ORDER BY 1",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

/// Goes only after what depends on it, so the dry run cannot count all of it
/// yet. With the number of rows that go.
const LATER: [(&str, i64); 5] = [
    // After the events of the delivery.
    ("communication_outbox", 1),
    // After the refund.
    ("shop_purchases_enhanced", 1),
    // After the events of the fleet.
    ("fleets", 2),
    // After the messages in it.
    ("private_conversations", 2),
    // After its battles, and one of those is held.
    ("alliance_wars", 0),
];

fn later(table: &str) -> Option<i64> {
    LATER
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, gone)| *gone)
}

/// Seven months against five, for every rule of the inventory.
#[tokio::test(flavor = "multi_thread")]
async fn records_go_after_six_months_and_held_ones_stay() {
    let (_db, database, client) = site().await;
    let mut faults = fill_with(&client, OLD, OLD + 1, 700_000, false).await;
    faults.extend(fill_the_operators(&client).await);
    faults.extend(fill_with(&client, HELD, HELD + 1, 800_000, true).await);
    in_the_past(&client, 2).await;
    faults.extend(fill_with(&client, FRESH, FRESH + 1, 900_000, false).await);
    in_the_past(&client, 5).await;
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    hold(&client, HELD).await;
    // The settings in force stay, however old they are; an earlier one goes.
    client
        .execute(
            "INSERT INTO privacy_retention_settings
                (universe_id, evidence_retention_months, reason_code, changed_by_admin_id)
             VALUES (1, 6, 'policy', 601)",
            &[],
        )
        .await
        .unwrap();

    let before = rows(&client).await;
    let due: BTreeMap<_, _> = database
        .retention_preview()
        .await
        .unwrap()
        .into_iter()
        .map(|count| (count.table, (count.due, count.held)))
        .collect();
    assert_eq!(due.len(), retention_rules().count());
    let idle: Vec<_> = due
        .iter()
        .filter(|(table, (due, _))| *due == 0 && later(table).is_none())
        .collect();
    assert!(idle.is_empty(), "nothing is due in {idle:?}");
    let unheld: Vec<_> = due.iter().filter(|(_, (_, held))| *held == 0).collect();
    // These belong to nobody, or wait for something else.
    for (table, _) in unheld {
        let entry = platform_db::data_table(table).unwrap();
        assert!(
            (entry.people.is_empty() && entry.held.is_empty()) || later(table).is_some(),
            "a hold does not protect {table}"
        );
    }

    // Nobody has allowed it yet, and the dry run changed nothing.
    assert_eq!(
        database
            .run_retention_slice("one", Duration::from_secs(5))
            .await
            .unwrap(),
        RetentionProgress::WaitsForApproval
    );
    assert_eq!(rows(&client).await, before);

    approve(&client).await;
    let removed = run(&database, "one").await;
    assert_eq!(failures(&client).await, Vec::<String>::new());
    let after = rows(&client).await;
    let mut wrong = Vec::new();
    for (table, (due, held)) in &due {
        let cleared = retention_rules().any(|rule| rule.table == *table && rule.clears());
        let gone = later(table).unwrap_or(*due);
        // The run itself is on record.
        let new = i64::from(*table == "retention_runs");
        let expected = before[table] + new - if cleared { 0 } else { gone };
        if after[table] != expected {
            wrong.push(format!(
                "{table}: {} rows, {due} due, {held} held, {} left",
                before[table], after[table]
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    for count in database.retention_preview().await.unwrap() {
        assert_eq!(count.due, 0, "{} still has old rows", count.table);
        if later(count.table).is_none() {
            assert_eq!(count.held, due[count.table].1, "{}", count.table);
        }
    }
    let counted: i64 = client
        .query_one("SELECT SUM(removed)::BIGINT FROM retention_run_counts", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(counted as u64, removed);
    assert_eq!(
        removed as i64,
        due.iter()
            .map(|(table, (due, _))| later(table).unwrap_or(*due))
            .sum::<i64>()
    );
}

/// Old notices of one person, as many as asked for.
async fn old_notices(client: &Client, person: i32, count: i32) {
    client
        .batch_execute(&format!(
            "INSERT INTO notifications (user_id, notification_type_id, title, message, created_at)
             SELECT {person}, (SELECT min(id) FROM notification_types), 'Old', 'Notice ' || number,
                    now() - INTERVAL '7 months'
             FROM generate_series(1, {count}) AS number"
        ))
        .await
        .unwrap();
}

async fn number(client: &Client, sql: &str) -> i64 {
    client.query_one(sql, &[]).await.unwrap().get(0)
}

/// RET-006: only one worker at a time, and nothing counts twice.
#[tokio::test(flavor = "multi_thread")]
async fn two_workers_share_one_run() {
    let (_db, database, client) = site().await;
    old_notices(&client, OLD, 12_000).await;
    approve(&client).await;
    let work = |worker: &'static str| {
        let database = database.clone();
        tokio::spawn(async move {
            let mut removed = 0;
            loop {
                match database
                    .run_retention_slice(worker, Duration::from_millis(100))
                    .await
                    .unwrap()
                {
                    RetentionProgress::Working { removed: rows } => removed += rows,
                    RetentionProgress::Elsewhere => {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    RetentionProgress::Done => return removed,
                    RetentionProgress::WaitsForApproval => panic!("it is approved"),
                }
            }
        })
    };
    let (one, two) = tokio::join!(work("one"), work("two"));
    assert_eq!(one.unwrap() + two.unwrap(), 12_000);
    assert_eq!(
        number(&client, "SELECT count(*) FROM notifications").await,
        0
    );
    assert_eq!(
        number(
            &client,
            "SELECT removed FROM retention_run_counts WHERE rule = 'notifications'"
        )
        .await,
        12_000
    );
    assert_eq!(
        number(&client, "SELECT count(*) FROM retention_runs").await,
        1
    );
}

/// RET-006: a worker that dies leaves whole batches behind, and another one
/// goes on where it stopped.
#[tokio::test(flavor = "multi_thread")]
async fn another_worker_finishes_after_a_crash() {
    let (_db, database, client) = site().await;
    old_notices(&client, OLD, 5_000).await;
    approve(&client).await;
    // The first is stopped in the middle of its work, wherever that is.
    let first = tokio::spawn({
        let database = database.clone();
        async move {
            loop {
                database
                    .run_retention_slice("first", Duration::from_secs(5))
                    .await
                    .unwrap();
            }
        }
    });
    while number(&client, "SELECT count(*) FROM notifications").await == 5_000 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    first.abort();
    let _ = first.await;
    let left = number(&client, "SELECT count(*) FROM notifications").await;
    assert!(left > 0, "the first worker was too fast for this test");
    assert_eq!(
        database
            .run_retention_slice("second", Duration::from_secs(5))
            .await
            .unwrap(),
        RetentionProgress::Elsewhere,
        "the lease of the first still counts"
    );
    client
        .execute(
            "UPDATE retention_runs SET worker_until = now() - INTERVAL '1 second'",
            &[],
        )
        .await
        .unwrap();
    run(&database, "second").await;
    assert_eq!(
        number(&client, "SELECT count(*) FROM notifications").await,
        0
    );
    assert_eq!(
        number(
            &client,
            "SELECT removed FROM retention_run_counts WHERE rule = 'notifications'"
        )
        .await,
        5_000,
        "each row counts once"
    );
}

/// RET-006: 1,000,000 old rows, and no fleet waits a second for them.
#[tokio::test(flavor = "multi_thread")]
async fn a_million_old_rows_do_not_hold_up_a_fleet() {
    let world = fleet_support::World::create().await;
    let (client, database) = (&world.client, &world.database);
    let person = world.defender.user_id;
    let sender = world.outsider.user_id;
    world
        .stock(world.attacker.planet_id, "small_cargo = 1000")
        .await;
    client
        .batch_execute("SET session_replication_role = replica")
        .await
        .unwrap();
    old_notices(client, person, 400_000).await;
    client
        .batch_execute(&format!(
            "INSERT INTO messages (from_user_id, to_user_id, subject, content, sent_at)
             SELECT {sender}, {person}, 'Old', 'Message ' || number, now() - INTERVAL '7 months'
             FROM generate_series(1, 300000) AS number;
             INSERT INTO player_events (user_id, stat, source, amount, created_at, processed_at)
             SELECT {person}, 'logins', 'old-' || number, 1,
                    now() - INTERVAL '7 months', now() - INTERVAL '7 months'
             FROM generate_series(1, 300000) AS number;
             SET session_replication_role = origin;
             ANALYZE;"
        ))
        .await
        .unwrap();
    approve(client).await;
    let deletion = tokio::spawn({
        let database = database.clone();
        async move { run(&database, "one").await }
    });

    // How many steps fit in depends on how fast the rows go. Each is measured.
    let mut steps = Vec::new();
    let mut flights = 0;
    while !deletion.is_finished() {
        let command = format!("flight-{flights:06}");
        let started = std::time::Instant::now();
        let fleet = world
            .launch(world.mission(&command, "transport", "planet", &[("small_cargo", 1)]))
            .await
            .unwrap();
        steps.push(started.elapsed());
        assert_eq!(fleet.status, "outbound");
        world.make_due().await;
        // From the moment at which it is due until its arrival is on record,
        // which also writes a notice and a message.
        let due = std::time::Instant::now();
        let result = database
            .process_due_fleet_missions("fleets", 10, 30)
            .await
            .unwrap();
        assert_eq!(result.arrivals, 1, "{result:?}");
        steps.push(due.elapsed());
        flights += 1;
        world.make_due().await;
        let home = std::time::Instant::now();
        let result = database
            .process_due_fleet_missions("fleets", 10, 30)
            .await
            .unwrap();
        assert_eq!(result.returns, 1, "{result:?}");
        steps.push(home.elapsed());
    }
    let removed = deletion.await.unwrap();
    let slowest = steps.iter().max().copied().unwrap_or_default();
    println!(
        "{removed} rows went during {} steps of {flights} flights; the slowest took {slowest:?}",
        steps.len()
    );
    assert!(removed >= 1_000_000, "{removed}");
    assert!(steps.len() >= 20, "too few to judge: {}", steps.len());
    assert!(slowest < Duration::from_secs(1), "{slowest:?}");
}

/// A service can say that it is the deletion job, so the guards of the evidence
/// look at every row themselves.
#[tokio::test(flavor = "multi_thread")]
async fn no_service_rewrites_or_removes_new_evidence() {
    let (_db, database, client) = site().await;
    drop(database);
    let faults = fill_with(&client, FRESH, FRESH + 1, 900_000, false).await;
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    client
        .batch_execute(
            "SET session_replication_role = DEFAULT; SET app.retention = 'on';
             SET app.communication_retention_cleanup = 'enabled'; SET ROLE universus_app",
        )
        .await
        .unwrap();
    for (table, column) in [
        ("privacy_admin_decisions", "decision"),
        ("privacy_request_events", "event_type"),
        ("privacy_execution_events", "action"),
        ("privacy_correction_executions", "user_id"),
        ("privacy_erasure_executions", "user_id"),
        ("privacy_restriction_events", "action"),
        ("privacy_consent_events", "user_id"),
        ("privacy_communication_preference_events", "user_id"),
        ("communication_outbox_events", "event_type"),
        ("communication_control_events", "action"),
        ("staff_audit_log", "action"),
        ("dark_matter_ledger", "amount"),
    ] {
        assert!(
            number(&client, &format!("SELECT count(*) FROM {table}")).await > 0,
            "{table} is empty"
        );
        for statement in [
            format!("UPDATE {table} SET {column} = {column}"),
            format!("DELETE FROM {table}"),
        ] {
            client
                .batch_execute(&statement)
                .await
                .expect_err(&statement);
        }
    }
}
