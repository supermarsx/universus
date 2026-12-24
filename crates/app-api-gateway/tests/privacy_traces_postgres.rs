//! What the real gateway leaves of a person outside PostgreSQL: the cache, the
//! broker and the log (PRV-010).

#[path = "../../app-analytics-worker/tests/support/broker.rs"]
mod broker;
#[path = "../../platform-db/tests/privacy_support/mod.rs"]
mod privacy_support;
#[path = "support/signed_in.rs"]
mod signed_in;

use std::fs::File;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use broker::TestBroker;
use lapin::options::BasicGetOptions;
use platform_db::{ConsentStatus, ConsentUpdate, ANALYTICS_CONSENT_PURPOSE};
use platform_testkit::{TestCache, TestDatabase};
use privacy_support::{erase, search, ADMINS};
use serde_json::{json, Value};
use signed_in::sign_in;

const QUEUE: &str = "analytics_events";
const NAME: &str = "Quillfeather";
const TELEPHONE: &str = "+15550109999";
const ADDRESS: &str = "203.0.113.77";
const TRACES: [&str; 3] = ["quillfeather", "15550109999", ADDRESS];

struct Gateway {
    process: Child,
    url: String,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Gateway {
    async fn start(db: &TestDatabase, cache: &TestCache, broker: &TestBroker, log: &File) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut gateway = Self {
            process: Command::new(env!("CARGO_BIN_EXE_app-api-gateway"))
                .env("DATABASE_URL", db.connection_url())
                .env("CACHE_URL", cache.url())
                .env("MESSAGE_BROKER_URL", broker.url())
                // More than the "info" of a deployment. The PostgreSQL library
                // writes the values of every query at "debug", names included.
                .env("RUST_LOG", "debug,tokio_postgres=info")
                .env("PORT", port.to_string())
                .env("APP_ENV", "test")
                .stdout(Stdio::from(log.try_clone().unwrap()))
                .stderr(Stdio::from(log.try_clone().unwrap()))
                .spawn()
                .unwrap(),
            url: format!("http://127.0.0.1:{port}"),
        };
        let deadline = Instant::now() + Duration::from_secs(60);
        while reqwest::get(format!("{}/ready", gateway.url))
            .await
            .map_or(true, |response| !response.status().is_success())
        {
            assert!(Instant::now() < deadline, "the gateway did not start");
            assert!(gateway.process.try_wait().unwrap().is_none(), "it ended");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        gateway
    }

    async fn call(&self, method: reqwest::Method, path: &str, token: &str, body: Value) -> u16 {
        let request = reqwest::Client::new()
            .request(method, format!("{}{path}", self.url))
            .header("x-forwarded-for", ADDRESS)
            .bearer_auth(token);
        let request = if body.is_null() {
            request
        } else {
            request.json(&body)
        };
        request.send().await.unwrap().status().as_u16()
    }
}

/// Names and values of all keys as they are stored.
async fn everything_in_the_cache(cache: &TestCache) -> Vec<(String, Vec<u8>)> {
    let mut connection = redis::Client::open(cache.url())
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let keys: Vec<Vec<u8>> = redis::cmd("KEYS")
        .arg("*")
        .query_async(&mut connection)
        .await
        .unwrap();
    let mut found = Vec::new();
    for key in keys {
        let value: Option<Vec<u8>> = redis::cmd("DUMP")
            .arg(&key)
            .query_async(&mut connection)
            .await
            .unwrap();
        found.push((
            String::from_utf8_lossy(&key).into_owned(),
            value.unwrap_or_default(),
        ));
    }
    found
}

fn traces_in(text: &[u8]) -> Vec<&'static str> {
    let text = String::from_utf8_lossy(text).to_lowercase();
    TRACES
        .into_iter()
        .filter(|trace| text.contains(trace))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_names_an_erased_person_in_the_cache_the_broker_or_the_log() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let cache = TestCache::start();
    let broker = TestBroker::start().await;
    let folder = std::env::temp_dir().join(format!("universus-traces-{}", std::process::id()));
    let log = File::create(&folder).unwrap();
    let gateway = Gateway::start(&db, &cache, &broker, &log).await;

    let person = sign_in(&db, NAME, "player").await;
    let other = sign_in(&db, "Ravenscroft", "player").await;
    client
        .batch_execute(&format!(
            "SET session_replication_role = replica;
             UPDATE users SET phone_number = '{TELEPHONE}' WHERE id = {};
             SET session_replication_role = origin;
             INSERT INTO users (id, universe_id, username, email, password_hash)
             VALUES (901, 1, 'AdminOne', 'one@example.test', '!test!'),
                    (902, 1, 'AdminTwo', 'two@example.test', '!test!');",
            person.id
        ))
        .await
        .unwrap();
    for admin in ADMINS {
        db.grant_staff_role(admin, "superadmin").await;
    }
    let database = db.database();
    database
        .set_privacy_consent(ConsentUpdate {
            universe_id: 1,
            user_id: person.id,
            purpose: ANALYTICS_CONSENT_PURPOSE.to_string(),
            channel: "all".to_string(),
            status: ConsentStatus::Granted,
            lawful_basis: "consent".to_string(),
            policy_version: "privacy-v1".to_string(),
            proof_digest: Some([7; 32]),
            expires_at_unix: None,
            changed_by_user_id: person.id,
            actor_type: "user".to_string(),
        })
        .await
        .unwrap();

    // Signs in wrongly by name and by address, reads the ranking, is counted,
    // writes and is written to.
    for login in [NAME.to_string(), format!("{NAME}@example.com")] {
        let body = json!({"username": login, "email": login, "password": "wrong-Password-1"});
        let status = gateway
            .call(reqwest::Method::POST, "/api/auth/login", "", body)
            .await;
        assert!((400..500).contains(&status), "{status}");
    }
    let get = reqwest::Method::GET;
    for reader in [&person, &other] {
        let status = gateway
            .call(
                get.clone(),
                "/api/leaderboard/players",
                &reader.token,
                Value::Null,
            )
            .await;
        assert_eq!(status, 200);
    }
    for _ in 0..3 {
        let event = json!({"eventType": "page_view", "properties": {"path": "/overview"}});
        let status = gateway
            .call(
                reqwest::Method::POST,
                "/api/analytics/events",
                &person.token,
                event,
            )
            .await;
        assert!((200..300).contains(&status), "{status}");
    }
    let kept = everything_in_the_cache(&cache).await;
    assert!(
        kept.iter()
            .any(|(key, _)| key.starts_with("universus:limit:")),
        "the limits are in the cache: {kept:?}"
    );

    erase(&database, &client, person.id).await;
    // The gateway keeps the directory up to date some moments later.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let left = search(&client, &[NAME, "quillfeather", "15550109999", ADDRESS]).await;
        if left.is_empty() {
            break;
        }
        assert!(Instant::now() < deadline, "{left:?}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    // The events still wait, because no worker runs.
    let (connection, channel) = broker.channel().await;
    let mut waiting = 0;
    while let Some(message) = channel
        .basic_get(QUEUE.into(), BasicGetOptions { no_ack: true })
        .await
        .unwrap()
    {
        waiting += 1;
        let found = traces_in(&message.data);
        assert!(found.is_empty(), "{found:?} in the broker");
        // Delivered now, it is refused: there is no consent any more.
        let event = platform_db::AnalyticsEvent::from_message(&message.data).unwrap();
        let stored = database.store_analytics_events(&[event]).await.unwrap();
        assert_eq!((stored.stored, stored.refused), (0, 1));
    }
    connection.close(200, "".into()).await.unwrap();
    assert_eq!(waiting, 3);

    for (key, value) in everything_in_the_cache(&cache).await {
        let found = traces_in(key.as_bytes());
        assert!(found.is_empty(), "{found:?} in the name of {key}");
        let found = traces_in(&value);
        assert!(found.is_empty(), "{found:?} in {key}");
    }

    drop(gateway);
    drop(log);
    let written = std::fs::read(&folder).unwrap();
    std::fs::remove_file(&folder).unwrap();
    assert!(!written.is_empty(), "the gateway wrote no log");
    let lines: Vec<_> = written
        .split(|byte| *byte == b'\n')
        .filter(|line| !traces_in(line).is_empty())
        .map(String::from_utf8_lossy)
        .collect();
    assert!(lines.is_empty(), "in the log:\n{}", lines.join("\n"));
}
