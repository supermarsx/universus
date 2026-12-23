//! Real scheduler programs on two shards (SHD-012, SHD-013, RT-2): fleets are on
//! time while a shard is dead, a job hangs and a scan runs; every task is done
//! once; and when a program is killed, another one takes over.

#[path = "../../platform-db/tests/fleet_support/mod.rs"]
mod fleet_support;

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use fleet_support::World;
use platform_db::{ScheduledTaskCreateInput, ShardConnection, ShardRouter};
use platform_testkit::{TestDatabase, TestServer};

/// The real program, killed when the test ends however it ends.
struct Program(Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Shards {
    worlds: [World; 2],
    /// Takes connections and never answers.
    dead: std::net::TcpListener,
}

impl Shards {
    async fn open() -> Self {
        let dbs = [
            TestDatabase::create().await,
            TestServer::start().await.create_database().await,
        ];
        let connection = |name: &str, database_url: String| ShardConnection {
            shard_id: name.to_string(),
            database_url,
        };
        let router = ShardRouter::connect(
            Some(&dbs[0].connection_url()),
            &[
                connection("shard-1", dbs[0].connection_url()),
                connection("shard-2", dbs[1].connection_url()),
                connection("shard-3", "postgres://nobody@127.0.0.1:1/none".to_string()),
            ],
            vec![7; 32],
        )
        .unwrap();
        router.start().await.unwrap();
        let [first, second] = dbs;
        Self {
            worlds: [
                World::create_on(first).await,
                World::create_on(second).await,
            ],
            dead: std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
        }
    }

    fn scheduler(&self, settings: &[(&str, &str)]) -> Program {
        let url = |shard: usize| self.worlds[shard].db.connection_url();
        Program(
            Command::new(env!("CARGO_BIN_EXE_app-scheduler-worker"))
                .env("DATABASE_URL", url(0))
                .env("DIRECTORY_DATABASE_URL", url(0))
                .env(
                    "SHARD_DATABASES",
                    format!(
                        "shard-2={};shard-3=postgres://nobody@{}/none",
                        url(1),
                        self.dead.local_addr().unwrap()
                    ),
                )
                .env("FLEET_SCHEDULER_INTERVAL_SECS", "1")
                .env("ANTICHEAT_INTERVAL_SECS", "1")
                .env("RUST_LOG", "warn")
                .env_remove("SCHEDULER_RUN_ONCE")
                .env_remove("REALTIME_GATEWAY_URL")
                .envs(settings.iter().copied())
                .stdout(Stdio::inherit())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        )
    }
}

async fn until(world: &World, what: &str, limit: Duration, sql: &str) -> Duration {
    let start = Instant::now();
    while world.number(sql).await == 0 {
        assert!(start.elapsed() < limit, "{what}: not within {limit:?}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    start.elapsed()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleets_are_on_time_beside_a_dead_shard_a_hanging_job_and_a_scan() {
    const FLEETS: i64 = 40;
    let shards = Shards::open().await;
    for world in &shards.worlds {
        world
            .stock(world.attacker.planet_id, "small_cargo = 1000")
            .await;
        for number in 0..FLEETS {
            let command = format!("flight-{number:04}");
            let flight = world.mission(&command, "transport", "planet", &[("small_cargo", 1)]);
            world.launch(flight).await.unwrap();
        }
    }
    // The job for the market of the first shard waits for this for ever.
    let mut blocker = shards.worlds[0].db.client().await;
    let block = blocker.transaction().await.unwrap();
    block
        .batch_execute("LOCK TABLE market_listings IN ACCESS EXCLUSIVE MODE")
        .await
        .unwrap();
    let settings = [
        ("MARKET_INTERVAL_SECS", "1"),
        ("SCHED_JOB_TIME_LIMIT_SECS", "4"),
    ];
    let programs = [shards.scheduler(&settings), shards.scheduler(&settings)];
    for world in &shards.worlds {
        until(
            world,
            "the schedulers work",
            Duration::from_secs(30),
            "SELECT COUNT(*) FROM scheduled_tasks
             WHERE task_type = 'scheduler.fleet' AND status = 'completed'",
        )
        .await;
        // Four a second, from now on.
        world
            .client
            .batch_execute(
                "ALTER TABLE fleets DISABLE TRIGGER USER;
                 WITH moment AS (
                    SELECT id, now() + INTERVAL '1 second'
                               + row_number() OVER (ORDER BY id) * INTERVAL '250 ms' AS at
                    FROM fleets)
                 UPDATE fleets SET arrives_at = at, unadjusted_arrives_at = at, phase_due_at = at
                 FROM moment WHERE moment.id = fleets.id;
                 ALTER TABLE fleets ENABLE TRIGGER USER",
            )
            .await
            .unwrap();
    }
    for (index, world) in shards.worlds.iter().enumerate() {
        until(
            world,
            "all fleets arrive",
            Duration::from_secs(30),
            "SELECT (COUNT(*) = 0)::INT::BIGINT FROM fleets WHERE arrival_resolved_at IS NULL",
        )
        .await;
        let late: f64 = world
            .client
            .query_one(
                "SELECT MAX(EXTRACT(EPOCH FROM arrival_resolved_at - arrives_at))::FLOAT8
                 FROM fleets",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        println!(
            "shard {}: {FLEETS} fleets, late at most {late:.2} s",
            index + 1
        );
        assert!(late < 2.0, "{late}");
        // Three jobs read the locked table. Only those are repeated, and only
        // because they were stopped.
        let twice = "SELECT COUNT(*) FROM scheduled_tasks
                     WHERE (fence > 1 OR attempt_count > 1)
                       AND NOT (task_type IN ('scheduler.market', 'scheduler.rankings',
                                              'scheduler.anticheat')
                                AND COALESCE(last_error, '') LIKE '%was stopped after 4 seconds%')";
        assert_eq!(world.number(twice).await, 0, "every task is done once");
        let scans = "SELECT COUNT(*) FROM scheduled_tasks
                     WHERE task_type = 'scheduler.anticheat' AND status = 'completed'";
        assert!(world.number(scans).await > 0);
    }
    until(
        &shards.worlds[0],
        "the hanging job is stopped",
        Duration::from_secs(20),
        "SELECT COUNT(*) FROM scheduled_tasks
         WHERE task_type = 'scheduler.market' AND last_error LIKE '%was stopped after 4 seconds%'",
    )
    .await;
    // Its query ends with it. Otherwise it would keep a connection of the pool
    // busy, and the next job that gets this one would hang as well.
    let abandoned = "SELECT COUNT(*) FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'
                       AND query_start < now() - INTERVAL '7 seconds'";
    for _ in 0..50 {
        assert_eq!(shards.worlds[0].number(abandoned).await, 0);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    block.rollback().await.unwrap();
    until(
        &shards.worlds[0],
        "the market goes on",
        Duration::from_secs(20),
        "SELECT COUNT(*) FROM scheduled_tasks
         WHERE task_type = 'scheduler.market' AND status = 'completed'",
    )
    .await;
    drop(programs);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_program_finishes_the_task_of_a_killed_one() {
    let shards = Shards::open().await;
    let world = &shards.worlds[1];
    let mut blocker = world.db.client().await;
    let block = blocker.transaction().await.unwrap();
    block
        .batch_execute("LOCK TABLE market_listings IN ACCESS EXCLUSIVE MODE")
        .await
        .unwrap();
    let settings = [
        ("MARKET_INTERVAL_SECS", "3600"),
        ("SCHED_TASK_LEASE_SECS", "5"),
    ];
    let killed = shards.scheduler(&settings);
    let running = "SELECT COUNT(*) FROM scheduled_tasks
                   WHERE task_type = 'scheduler.market' AND lease_owner IS NOT NULL
                     AND lease_until > now()";
    until(world, "a claim", Duration::from_secs(30), running).await;
    // Longer than the lease: it is renewed for as long as the work goes on.
    let _next = shards.scheduler(&settings);
    tokio::time::sleep(Duration::from_secs(8)).await;
    let owner = "SELECT lease_owner || fence FROM scheduled_tasks
                 WHERE task_type = 'scheduler.market'";
    let owners = world.client.query(owner, &[]).await.unwrap();
    assert_eq!(owners.len(), 1);
    assert!(
        owners[0].get::<_, String>(0).ends_with("1"),
        "still the first claim"
    );
    drop(killed);
    block.rollback().await.unwrap();
    let taken = until(
        world,
        "the other one finishes it",
        Duration::from_secs(12),
        "SELECT COUNT(*) FROM scheduled_tasks
         WHERE task_type = 'scheduler.market' AND status = 'completed' AND fence = 2",
    )
    .await;
    println!("finished {taken:?} after the kill, with a lease of 5 s");
}

/// A program that stood still for longer than its lease.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stale_worker_records_nothing() {
    let db = TestDatabase::create().await;
    let database = db.database();
    let client = db.client().await;
    database
        .enqueue_scheduled_task(ScheduledTaskCreateInput {
            task_type: "scheduler.fleet".to_string(),
            payload: serde_json::json!({}),
            run_at_unix: 0,
            task_key: Some("one".to_string()),
        })
        .await
        .unwrap();
    let claim = |worker: &'static str| {
        let database = database.clone();
        async move {
            database
                .claim_due_scheduled_tasks_of(worker, &["scheduler.fleet"], 1, 30)
                .await
                .unwrap()
        }
    };
    let stale = claim("stale").await.remove(0);
    assert!(claim("other").await.is_empty(), "a claim is for one");
    client
        .execute("UPDATE scheduled_tasks SET lease_until = now()", &[])
        .await
        .unwrap();
    // Even under the same name, as when a program restarts.
    let current = claim("stale").await.remove(0);
    assert!(current.fence > stale.fence);
    assert!(!database.renew_claimed_task(&stale, 30).await.unwrap());
    assert!(!database.complete_claimed_task(&stale).await.unwrap());
    assert!(!database.fail_claimed_task(&stale, "x", 1, 3).await.unwrap());
    assert!(database.renew_claimed_task(&current, 30).await.unwrap());
    assert!(database.complete_claimed_task(&current).await.unwrap());
}
