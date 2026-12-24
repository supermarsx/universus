//! The real program on two shards: measuring, common tables, migrations and the
//! messages that nobody handles (SHD-015, SHD-019).

mod support;

use std::time::Duration;

use platform_db::CrossServerMessageCreateInput;
use support::{free_port, Shards};

const SOON: Duration = Duration::from_secs(40);

async fn ready(port: u16) -> (u16, serde_json::Value) {
    let answer = reqwest::get(format!("http://127.0.0.1:{port}/ready"))
        .await
        .unwrap();
    (answer.status().as_u16(), answer.json().await.unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_migration_on_one_shard_leaves_the_other_serving() {
    let shards = Shards::open().await;
    shards.write_step(
        1,
        "9001_broken.sql",
        "CREATE TABLE half_done (id INT);\nSELECT 1 / 0;\n",
    );
    let port = free_port();
    let _workers = [shards.worker(port), shards.worker(free_port())];
    let answering = "SELECT string_agg(shard_id || ' ' || answering || ' '
                                       || jsonb_array_length(report->'pending'), ', ' ORDER BY shard_id)
                     FROM shard_status";
    shards
        .until(0, SOON, answering, "shard-1 true 1, shard-2 true 1")
        .await;
    let order = "INSERT INTO shard_migration_runs (shard_id) VALUES ('shard-2')";
    let directory = shards.dbs[0].client().await;
    directory.execute(order, &[]).await.unwrap();
    let state = "SELECT state FROM shard_migration_runs ORDER BY id DESC LIMIT 1";
    shards.until(0, SOON, state, "failed").await;
    let error = shards
        .text(0, "SELECT error FROM shard_migration_runs")
        .await
        .unwrap();
    assert!(error.contains("division by zero"), "{error}");
    // Nothing of the broken step stays, and both shards go on.
    let half = "SELECT to_regclass('half_done')::TEXT";
    assert_eq!(shards.text(1, half).await, None);
    for shard in shards.keeper.shards() {
        shard.database().list_universes().await.unwrap();
    }
    let (status, report) = ready(port).await;
    assert_eq!((status, &report["status"]), (200, &"ok".into()), "{report}");

    // The corrected step runs when staff ask again, on that shard only.
    shards.write_step(1, "9001_broken.sql", "SELECT 1;\n");
    directory.execute(order, &[]).await.unwrap();
    shards.until(0, SOON, state, "done").await;
    shards
        .until(0, SOON, answering, "shard-1 true 1, shard-2 true 0")
        .await;

    // A step with a lower number may come later, and is the last one then.
    shards.write_step(1, "9000_late.sql", "SELECT 1;\n");
    directory.execute(order, &[]).await.unwrap();
    let last = "SELECT state || ' ' || COALESCE(last_applied, '')
                FROM shard_migration_runs ORDER BY id DESC LIMIT 1";
    shards.until(0, SOON, last, "done 9000_late.sql").await;
    let runs = "SELECT COUNT(*)::TEXT FROM universus_schema_migration_runs WHERE host <> ''";
    let on_first = shards.text(0, runs).await;
    let on_second = shards.text(1, runs).await;
    println!("runs on record: first {on_first:?}, second {on_second:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn common_settings_spread_and_unknown_messages_are_refused() {
    let shards = Shards::open().await;
    let port = free_port();
    let _worker = shards.worker(port);
    let setting = "SELECT description FROM badges ORDER BY id LIMIT 1";
    let owner = shards.dbs[0].client().await;
    owner
        .batch_execute("UPDATE badges SET description = 'changed by staff'")
        .await
        .unwrap();
    shards.until(1, SOON, setting, "changed by staff").await;

    let directory = shards.keeper.directory();
    let message = directory
        .enqueue_cross_server_message(CrossServerMessageCreateInput {
            source_server_id: "shard-1".to_string(),
            target_server_id: "shard-2".to_string(),
            message_type: "player_migration".to_string(),
            payload: serde_json::json!({"player": 5}),
        })
        .await
        .unwrap();
    let state = format!(
        "SELECT status || ': ' || last_error FROM cross_server_messages WHERE id = {}",
        message.id
    );
    shards
        .until(
            0,
            SOON,
            &state,
            "failed: no service handles messages of type player_migration",
        )
        .await;
    // Every shard has an entry, and this program is on record on both.
    let servers = "SELECT string_agg(server_id || ' ' || status, ', ' ORDER BY server_id)
                   FROM shard_servers";
    shards
        .until(0, SOON, servers, "shard-1 online, shard-2 online")
        .await;
    for shard in 0..2 {
        let seen = "SELECT DISTINCT service FROM worker_heartbeats";
        shards.until(shard, SOON, seen, "app-sharding-worker").await;
    }
}

/// What the alerts ServiceDown, LoopStopped, ShardMoveStuck and ShardMigrationFailed
/// read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn prometheus_learns_of_a_stuck_move_and_a_failed_migration() {
    let shards = Shards::open().await;
    let metrics = free_port();
    let _worker = shards.measured_worker(free_port(), metrics);
    let expect = |lines: Vec<String>| async move {
        let mut text = String::new();
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let Ok(answer) = reqwest::get(format!("http://127.0.0.1:{metrics}/metrics")).await
            else {
                continue;
            };
            text = answer.text().await.unwrap();
            if lines.iter().all(|line| text.contains(line)) {
                return text;
            }
        }
        panic!("{lines:?} is not all in\n{text}");
    };
    let loops = [
        "measure shard-1",
        "measure shard-2",
        "common tables of shard-2",
        "moves",
        "migrations",
        "registry",
    ];
    let mut lines = vec![
        "universus_ready 1\n".to_string(),
        "universus_dependency_up{dependency=\"database\"} 1\n".to_string(),
        "universus_shard_moves_open 0\n".to_string(),
        "universus_shard_migration_failed{shard=\"shard-2\"} 0\n".to_string(),
    ];
    lines.extend(
        loops.map(|name| format!("universus_loop_last_seen_timestamp_seconds{{loop=\"{name}\"}} ")),
    );
    let text = expect(lines).await;
    assert!(!text.contains("universus_shard_move_phase_seconds{"));

    // Another process has the lease of the moves and does not go on.
    let directory = shards.dbs[0].client().await;
    let held =
        shards
            .keeper
            .directory()
            .acquire_lease("shard-moves", "hangs", Duration::from_secs(300));
    held.await
        .unwrap()
        .expect("the lease is free between rounds");
    directory
        .batch_execute(
            "INSERT INTO shard_moves (universe_id, source_shard_id, target_shard_id, phase,
                                      phase_since, failures)
             VALUES (1, 'shard-1', 'shard-2', 'verifying', now() - INTERVAL '10 minutes', 2);
             INSERT INTO shard_migration_runs (shard_id, state, finished_at)
             VALUES ('shard-2', 'failed', now())",
        )
        .await
        .unwrap();
    let text = expect(vec![
        "universus_shard_moves_open 1\n".to_string(),
        "universus_shard_move_failures{phase=\"verifying\"} 2\n".to_string(),
        "universus_shard_migration_failed{shard=\"shard-2\"} 1\n".to_string(),
        "universus_shard_migration_failed{shard=\"shard-1\"} 0\n".to_string(),
    ])
    .await;
    let seconds: f64 = text
        .lines()
        .find_map(|line| {
            line.strip_prefix("universus_shard_move_phase_seconds{phase=\"verifying\"} ")
        })
        .and_then(|value| value.parse().ok())
        .unwrap();
    assert!((600.0..700.0).contains(&seconds), "{seconds}");
}
