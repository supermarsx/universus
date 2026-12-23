//! The figures for Prometheus and the admin overview, and what readiness says
//! about a database (OPS-002, OPS-003, ADM-018).

use platform_db::{AccountCreateInput, Database, OperationFigures, SCHEMA_STEPS, SCHEMA_VERSION};
use platform_testkit::{migrations::steps_on_disk, TestDatabase};
use tokio_postgres::Client;

#[test]
fn the_schema_version_is_the_newest_step() {
    let steps = steps_on_disk();
    assert_eq!(
        usize::try_from(SCHEMA_STEPS).unwrap(),
        steps.len(),
        "set SCHEMA_STEPS in crates/platform-db/src/monitoring.rs to the number of steps"
    );
    let newest = steps
        .into_iter()
        .map(|(version, _)| version)
        .max()
        .expect("steps");
    assert_eq!(
        u32::try_from(SCHEMA_VERSION).unwrap(),
        newest,
        "set SCHEMA_VERSION in crates/platform-db/src/monitoring.rs to the newest step"
    );
}

#[tokio::test]
async fn ops_002_an_old_schema_and_a_stopped_database_are_not_ready() {
    let db = TestDatabase::create_empty().await;
    let database = db.database();
    assert!(database.schema_ready().await.is_err(), "nothing is applied");
    db.migrate_through(254).await;
    let error = database.schema_ready().await.unwrap_err();
    assert!(error.contains("step 254"), "{error}");
    let readiness = database.monitor().readiness().await;
    assert_eq!(readiness.missing, ["schema"]);

    db.migrate().await;
    assert_eq!(database.schema_ready().await, Ok(()));
    let readiness = database.monitor().readiness().await;
    assert!(readiness.missing.is_empty(), "{readiness:?}");

    let nowhere = Database::from_database_url("postgres://a:b@127.0.0.1:1/x?connect_timeout=1");
    let readiness = nowhere.unwrap().monitor().readiness().await;
    assert_eq!(readiness.missing, ["database", "schema"]);
}

async fn player(database: &Database, name: &str) -> i32 {
    let account = database
        .register_account_with_starting_state(AccountCreateInput {
            username: name.to_string(),
            email: format!("{name}@example.com"),
            password_hash: "hash".to_string(),
        })
        .await
        .expect("account");
    account.id.parse().expect("number")
}

fn work<'a>(figures: &'a OperationFigures, kind: &str) -> &'a platform_db::WaitingWork {
    figures
        .work
        .iter()
        .find(|work| work.kind == kind)
        .unwrap_or_else(|| panic!("no figures for {kind}"))
}

async fn run(client: &Client, statement: &str) {
    client
        .batch_execute(statement)
        .await
        .unwrap_or_else(|error| panic!("{statement}: {error:?}"));
}

/// The daily deletion counts from its approval on, and says what it left behind.
#[tokio::test]
async fn ops_003_the_daily_deletion_shows_its_age_and_its_failures() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let figures = || async {
        let found = database.operation_figures().await.expect("figures");
        (found.deletion_seconds_ago, found.deletion_failures)
    };
    assert_eq!(figures().await, (None, 0), "nobody has approved it");
    run(
        &client,
        "INSERT INTO retention_approvals (approved_at, reason, counted)
         VALUES (now() - INTERVAL '3 hours', 'Looked at', '{}'),
                (now() - INTERVAL '1 hour', 'Again', '{}')",
    )
    .await;
    let (age, failures) = figures().await;
    assert!((10_790..10_900).contains(&age.unwrap()), "{age:?}");
    assert_eq!(failures, 0);
    // Yesterday's failure is over once a newer run has begun.
    run(
        &client,
        "INSERT INTO retention_runs (run_on, finished_at)
         VALUES (CURRENT_DATE - 1, now() - INTERVAL '2 hours'), (CURRENT_DATE, NULL);
         INSERT INTO retention_run_counts (run_on, rule, category, last_error)
         VALUES (CURRENT_DATE - 1, 'chat_messages', 'chat', 'refused'),
                (CURRENT_DATE - 1, 'player_events', 'game', 'too_slow'),
                (CURRENT_DATE, 'chat_messages', 'chat', NULL),
                (CURRENT_DATE, 'player_events', 'game', 'too_slow')",
    )
    .await;
    let (age, failures) = figures().await;
    assert!((7_190..7_300).contains(&age.unwrap()), "{age:?}");
    assert_eq!(failures, 1);
}

#[tokio::test]
async fn ops_003_figures_count_what_is_late_and_stop_when_it_is_done() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let user = player(&database, "monitored").await;
    let figures = database.operation_figures().await.expect("figures");
    assert_eq!(figures.work.len(), 12);
    for work in &figures.work {
        assert_eq!((work.late, work.oldest_seconds), (0, 0), "{work:?}");
        assert_eq!((work.failing, work.dead), (0, 0), "{work:?}");
    }
    assert!(figures.connections > 0 && figures.connections_allowed >= figures.connections);
    assert!(figures.size_bytes > 0);

    run(
        &client,
        &format!(
            "INSERT INTO construction_queue
                (planet_id, building_type, level, start_time, end_time, metal_cost,
                 crystal_cost, deuterium_cost, status)
             SELECT id, 'metal_mine', 2, now() - INTERVAL '2 hours', now() - INTERVAL '1 hour',
                    0, 0, 0, 'queued'
             FROM planets WHERE user_id = {user} LIMIT 1;
             INSERT INTO scheduled_tasks (task_type, payload, status, run_at)
             VALUES ('late_job', '{{}}', 'queued', now() - INTERVAL '10 minutes'),
                    ('dead_job', '{{}}', 'failed', now() - INTERVAL '10 minutes'),
                    ('done_job', '{{}}', 'completed', now() - INTERVAL '10 minutes');"
        ),
    )
    .await;
    let figures = database.operation_figures().await.expect("figures");
    let buildings = work(&figures, "buildings");
    assert_eq!((buildings.waiting, buildings.late), (1, 1));
    assert!((3_590..3_700).contains(&buildings.oldest_seconds));
    let tasks = work(&figures, "tasks");
    assert_eq!((tasks.waiting, tasks.late, tasks.dead), (1, 1, 1));
    assert_eq!(tasks.dead_last_hour, 1);

    let text = platform_observability::metrics::render(&figures.figures("shard-1"));
    assert!(text.contains("universus_work_late{shard=\"shard-1\",kind=\"buildings\"} 1\n"));
    assert!(!text.contains("monitored"), "no names");
    assert_eq!(figures.to_json()["work"][1]["late"], 1);

    // During maintenance orders wait on purpose.
    run(
        &client,
        "UPDATE universes SET state = 'maintenance', maintenance_started_at = now()",
    )
    .await;
    let figures = database.operation_figures().await.expect("figures");
    assert_eq!(work(&figures, "buildings").late, 0);
    run(
        &client,
        "UPDATE universes SET state = 'online', maintenance_started_at = NULL",
    )
    .await;

    run(
        &client,
        "UPDATE construction_queue SET status = 'completed';
         UPDATE scheduled_tasks SET status = 'completed', completed_at = now();",
    )
    .await;
    let figures = database.operation_figures().await.expect("figures");
    assert_eq!(work(&figures, "buildings").oldest_seconds, 0);
    assert_eq!(work(&figures, "tasks").dead, 0);
}
