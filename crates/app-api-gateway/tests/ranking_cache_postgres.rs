//! The same rankings with Redis, without it, and on two shards (RNK-006).

#[path = "support/signed_in.rs"]
mod signed_in;

use std::process::Command;
use std::time::Duration;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::http::StatusCode;
use axum::Router;
use platform_db::{ShardConnection, ShardRouter};
use platform_testkit::{TestDatabase, TestServer};
use serde_json::Value;
use signed_in::{call, sign_in, Actor};

async fn read(app: &Router, uri: &str, actor: &Actor) -> Value {
    let (status, body) = call(app, "GET", uri, actor, None).await;
    assert_eq!(status, StatusCode::OK, "{uri}: {body}");
    body
}

async fn run(db: &TestDatabase, sql: &str) {
    db.client().await.batch_execute(sql).await.unwrap();
}

async fn give_scores(db: &TestDatabase, scores: &[(i32, i64)]) {
    for (user_id, score) in scores {
        run(
            db,
            &format!(
                "INSERT INTO player_scores (user_id, total_score, economy_score)
                 VALUES ({user_id}, {score}, {score})
                 ON CONFLICT (user_id) DO UPDATE SET total_score = {score}, economy_score = {score}"
            ),
        )
        .await;
    }
}

/// A Redis of this test only. It ends with the test, also after a panic.
struct Redis(String);

impl Redis {
    fn start() -> (Self, String) {
        let id = docker(&[
            "run",
            "-d",
            "--rm",
            "--label",
            "universus.testkit=cache",
            "-p",
            "127.0.0.1::6379",
            // The image that Compose uses.
            &docker(&[
                "build",
                "-q",
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../cache"),
            ]),
        ]);
        let redis = Self(id);
        let address = docker(&["port", &redis.0, "6379/tcp"]);
        let address = address.lines().next().unwrap().to_string();
        (redis, format!("redis://{address}"))
    }

    fn cli(&self, arguments: &[&str]) -> String {
        docker(&[&["exec", &self.0, "valkey-cli"], arguments].concat())
    }

    fn transactions(&self) -> u64 {
        self.cli(&["INFO", "commandstats"])
            .lines()
            .find_map(|line| line.strip_prefix("cmdstat_exec:calls="))
            .and_then(|values| values.split(',').next()?.parse().ok())
            .expect("ranking transactions after cache fill")
    }
}

impl Drop for Redis {
    fn drop(&mut self) {
        // Without -v the volume of the image stays behind, also with --rm.
        let _ = Command::new("docker")
            .args(["rm", "-f", "-v", &self.0])
            .output();
    }
}

fn docker(arguments: &[&str]) -> String {
    let output = Command::new("docker").args(arguments).output().unwrap();
    assert!(output.status.success(), "docker {arguments:?}: {output:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn connection(shard_id: &str, db: &TestDatabase) -> ShardConnection {
    ShardConnection {
        shard_id: shard_id.to_string(),
        database_url: db.connection_url(),
    }
}

/// RNK-006 with two shards whose players have the same numbers. In a file of
/// its own, because the address of Redis is read once in a process.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redis_changes_nothing_and_shards_do_not_mix() {
    let (redis, url) = Redis::start();
    std::env::set_var("CACHE_URL", &url);
    let first = TestDatabase::create().await;
    let second = TestServer::start().await.create_database().await;
    let shards = ShardRouter::connect(
        Some(&first.connection_url()),
        &[
            connection("shard-1", &first),
            connection("shard-2", &second),
        ],
        vec![7; 32],
    )
    .unwrap();
    shards.start().await.unwrap();
    for shard in shards.shards() {
        shards.maintain_shard(shard).await.unwrap();
    }
    second.number_like(&first).await;
    let app = build_router_with_dependencies(
        "rankings-test",
        Some(first.database()),
        AccountRepository::sharded(shards.clone()),
    );
    let mut players = Vec::new();
    for (db, names) in [(&first, ["Anna", "Aron"]), (&second, ["Bela", "Boris"])] {
        for name in names {
            players.push(sign_in(db, name, "player").await);
        }
    }
    let [anna, aron, bela, boris] = &players[..] else {
        unreachable!()
    };
    assert_eq!((anna.id, aron.id), (bela.id, boris.id), "the same numbers");
    give_scores(&first, &[(anna.id, 10), (aron.id, 20)]).await;
    give_scores(&second, &[(bela.id, 400), (boris.id, 300)]).await;
    for shard in shards.shards() {
        shards.maintain_shard(shard).await.unwrap();
    }

    let names = |body: &Value| {
        body["data"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let uri = "/api/leaderboard/players?page=own";
    let calculated = [read(&app, uri, anna).await, read(&app, uri, bela).await];
    assert_eq!(names(&calculated[0]), ["Aron", "Anna"]);
    assert_eq!(names(&calculated[1]), ["Bela", "Boris"]);
    assert_eq!(calculated[0]["data"]["ownRank"], 2);
    assert_eq!(calculated[1]["data"]["ownRank"], 1);

    let keys = [
        "ranking:v1:shard-1:1:players:total",
        "ranking:v1:shard-2:1000001:players:total",
    ];
    for (key, player) in keys.into_iter().zip([anna, bela]) {
        for attempt in 0.. {
            if redis.cli(&["ZCARD", key]) == "2" {
                break;
            }
            assert!(attempt < 100, "{key} was not filled");
            tokio::time::sleep(Duration::from_millis(100)).await;
            read(&app, uri, player).await;
        }
    }
    // That the order is really read from there: another one, still marked as
    // current, is what comes back. Names and scores do not come from it.
    assert_eq!(read(&app, uri, anna).await, calculated[0]);
    redis.cli(&[
        "ZADD",
        keys[0],
        "2",
        &aron.id.to_string(),
        "1",
        &anna.id.to_string(),
    ]);
    let swapped = read(&app, uri, anna).await;
    assert_eq!(names(&swapped), ["Anna", "Aron"], "Redis was not used");
    assert_eq!(swapped["data"]["entries"][0]["points"], 10);
    assert_eq!(read(&app, uri, bela).await, calculated[1]);

    // Both explicit and default page one must use the cached order, still
    // report the viewer's rank and need only one atomic read each.
    let numbered = "/api/leaderboard/players?page=1";
    let before = redis.transactions();
    assert_eq!(read(&app, numbered, anna).await, swapped);
    assert_eq!(read(&app, "/api/leaderboard/players", anna).await, swapped);
    let beyond = read(&app, "/api/leaderboard/players?page=2", anna).await;
    assert!(names(&beyond).is_empty());
    assert_eq!(beyond["data"]["page"], 2);
    assert_eq!(beyond["data"]["total"], 2);
    assert_eq!(beyond["data"]["ownRank"], 1);
    assert_eq!(redis.transactions() - before, 3);

    // Neither player has an alliance. Even page=own has a known first page
    // here. Seed the empty board with the same shard's current snapshot.
    let snapshot = redis.cli(&["GET", &format!("{}:snapshot", keys[0])]);
    assert!(!snapshot.is_empty());
    redis.cli(&[
        "SET",
        "ranking:v1:shard-1:1:alliances:total:snapshot",
        &snapshot,
        "EX",
        "300",
    ]);
    let before = redis.transactions();
    let empty = read(&app, "/api/leaderboard/alliances?page=own", anna).await;
    assert_eq!(empty["data"]["page"], 1);
    assert_eq!(empty["data"]["total"], 0);
    assert!(empty["data"]["ownRank"].is_null());
    assert!(names(&empty).is_empty());
    assert_eq!(redis.transactions() - before, 1);

    // A new score counts at once, whatever Redis holds.
    give_scores(&first, &[(anna.id, 15)]).await;
    let after = read(&app, uri, anna).await;
    assert_eq!(names(&after), ["Aron", "Anna"]);
    assert_eq!(after["data"]["entries"][1]["points"], 15);
    assert_eq!(read(&app, numbered, anna).await, after);

    drop(redis);
    for (player, expected) in [(anna, &after), (bela, &calculated[1])] {
        let started = std::time::Instant::now();
        assert_eq!(read(&app, uri, player).await, *expected, "without Redis");
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
