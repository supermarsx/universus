//! What a player got in the time that a restore loses may still be out there: a
//! session, a link in a mail, a token, a payment that arrives late (BKP-005). None
//! of it may ever meet somebody else. The real recovery program, gateway and MCP
//! server run on two shards with a directory of its own.

#[path = "../../app-mcp-gateway/tests/support/mod.rs"]
mod mcp;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adapter_provider_payments::fake::{FakeStripe, SignedWebhook};
use adapter_provider_payments::Gateways;
use app_api_gateway::accounts::{AccountRepository, IdentityKeys};
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::{Extension, Router};
use platform_auth::{ACCESS_TOKEN_HEADER, REFRESH_TOKEN_HEADER};
use platform_db::{ShardConnection, ShardRouter};
use platform_messages::unsubscribe_token;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio::runtime::Runtime;
use tower::ServiceExt;

const PASSWORD: &str = "CorrectHorse1";
const SECRET: &str = "whsec_current";
const EVIDENCE_KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
/// The databases, by their place in [`World::dbs`].
const DIRECTORY: usize = 0;
const SHARDS: [(usize, &str, i64); 2] = [(1, "shard-1", 1), (2, "shard-2", 1_000_001)];

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Answer {
    fn token(&self, name: &str) -> String {
        assert_eq!(self.status, StatusCode::OK, "{}", self.body);
        self.headers[name].to_str().unwrap().to_string()
    }
}

struct World {
    dbs: [TestDatabase; 3],
    fake: FakeStripe,
}

/// The services, until they are stopped with everything they do.
struct Game {
    runtime: Runtime,
    app: Router,
    keeper: ShardRouter,
    tools: mcp::Servers,
}

/// What somebody has in her hands.
struct Holder {
    name: String,
    id: i32,
    shard: usize,
    session: String,
    refresh: String,
    tool: String,
    reset: String,
    unsubscribe: String,
    notice: SignedWebhook,
}

impl World {
    async fn open() -> Self {
        let world = Self {
            dbs: [
                TestDatabase::create().await,
                TestDatabase::create().await,
                TestDatabase::create().await,
            ],
            fake: FakeStripe::run().await,
        };
        for db in &world.dbs {
            db.client()
                .await
                .batch_execute(
                    "UPDATE config_parameters SET max_value = 100000, current_value = '100000'
                     WHERE parameter_key IN ('limits.requests_per_minute',
                                             'limits.changes_per_minute')",
                )
                .await
                .unwrap();
        }
        world
    }

    async fn server(&self) -> tokio_postgres::Client {
        let url = self.dbs[0]
            .owner_url()
            .replace(self.dbs[0].name(), "postgres");
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        client
    }

    async fn disconnect(&self, name: &str) {
        self.server()
            .await
            .query(
                "SELECT pg_terminate_backend(pid, 5000) FROM pg_stat_activity WHERE datname = $1",
                &[&name],
            )
            .await
            .unwrap();
    }

    /// The backup. A copy inside of the server has the counters exactly as they are.
    async fn back_up(&self) -> String {
        for db in &self.dbs {
            let name = db.name();
            self.disconnect(name).await;
            let copy = format!("CREATE DATABASE {name}_backup TEMPLATE {name}");
            self.server().await.batch_execute(&copy).await.unwrap();
        }
        let now = "SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')";
        self.server()
            .await
            .query_one(now, &[])
            .await
            .unwrap()
            .get(0)
    }

    /// Puts the backup in the place of the database, which stays as `_lost`.
    async fn restore(&self, at: usize, to: &str) {
        let db = &self.dbs[at];
        let name = db.name();
        self.disconnect(name).await;
        let server = self.server().await;
        let comment: String = server
            .query_one(
                "SELECT shobj_description(oid, 'pg_database') FROM pg_database WHERE datname = $1",
                &[&name],
            )
            .await
            .unwrap()
            .get(0);
        for statement in [
            format!("ALTER DATABASE {name} RENAME TO {name}_lost"),
            format!("ALTER DATABASE {name}_backup RENAME TO {name}"),
            // The test may only remove what carries this.
            format!("COMMENT ON DATABASE {name} IS '{comment}'"),
        ] {
            server.batch_execute(&statement).await.unwrap();
        }
        let script = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../database/scripts/backup/mark-restored.sql");
        let container = db.server().container_name();
        docker(&[
            "cp",
            script.to_str().unwrap(),
            &format!("{container}:/tmp/mark-{name}.sql"),
        ]);
        let until = "now() AT TIME ZONE 'UTC'";
        let until: String = server
            .query_one(&format!("SELECT ({until})::TEXT || 'Z'"), &[])
            .await
            .unwrap()
            .get(0);
        docker(&[
            "exec",
            container,
            "psql",
            "-X",
            "-q",
            "-U",
            "postgres",
            "-d",
            name,
            "-v",
            &format!("to={to}"),
            "-v",
            &format!("until={until}"),
            "-f",
            &format!("/tmp/mark-{name}.sql"),
        ]);
    }

    async fn clean(&self) {
        let server = self.server().await;
        for db in &self.dbs {
            for rest in ["lost", "backup"] {
                let drop = format!("DROP DATABASE IF EXISTS {}_{rest} WITH (FORCE)", db.name());
                server.batch_execute(&drop).await.unwrap();
            }
        }
    }

    fn recovery(&self, command: &str, with_copy: bool) -> String {
        let owner = |at: usize| self.dbs[at].owner_url();
        let mut program = Command::new(env!("CARGO_BIN_EXE_app-admin-api"));
        program
            .args(["recovery", command])
            .env("UNIVERSUS_ENV", "test")
            .env("DIRECTORY_OWNER_DATABASE_URL", owner(DIRECTORY))
            .env(
                "SHARD_OWNER_DATABASES",
                format!("shard-1={};shard-2={}", owner(1), owner(2)),
            )
            .env("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64", EVIDENCE_KEY)
            .envs(self.fake.settings());
        if with_copy {
            program.env("LOST_DATABASE_FORMAT", "{}_lost");
        }
        let output = program.output().unwrap();
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{command}: {text}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        text
    }

    async fn text(&self, at: usize, sql: &str) -> Option<String> {
        let client = self.dbs[at].client().await;
        let row = client.query_opt(sql, &[]).await.unwrap();
        row.and_then(|row| row.get(0))
    }

    /// Where the block of every table ends.
    async fn blocks(&self, at: usize) -> BTreeMap<String, i64> {
        self.dbs[at]
            .client()
            .await
            .query("SELECT table_name, upper FROM shard_id_counters()", &[])
            .await
            .unwrap()
            .iter()
            .map(|row| (row.get(0), row.get(1)))
            .collect()
    }

    /// As if the rest of every block had been used. The next start takes new ones.
    /// The blocks of BIGINT tables are so large that a second is only enough for
    /// some millions of rows.
    async fn use_up_the_blocks(&self, also_of_bigint: bool) {
        for (at, ..) in SHARDS {
            self.dbs[at]
                .client()
                .await
                .execute(
                    "SELECT setval(pg_get_serial_sequence(format('public.%I', table_name), 'id'),
                                   CASE WHEN wide AND NOT $1
                                        THEN GREATEST(last, upper - 999999999999) + 5000000
                                        ELSE upper - 3 END)
                     FROM shard_id_counters() WHERE last < upper - 3",
                    &[&also_of_bigint],
                )
                .await
                .unwrap();
        }
    }
}

fn docker(arguments: &[&str]) {
    let output = Command::new("docker").args(arguments).output().unwrap();
    assert!(
        output.status.success(),
        "docker {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

impl Game {
    fn start(world: &World) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let connections: Vec<ShardConnection> = SHARDS
            .iter()
            .map(|(at, name, _)| ShardConnection {
                shard_id: name.to_string(),
                database_url: world.dbs[*at].connection_url(),
            })
            .collect();
        let directory = world.dbs[DIRECTORY].connection_url();
        let first = world.dbs[1].database();
        let settings = world.fake.settings();
        let (keeper, app, tools) = runtime.block_on(async move {
            let keeper = ShardRouter::connect(Some(&directory), &connections, vec![7; 32]).unwrap();
            keeper.start().await.unwrap();
            for shard in keeper.shards() {
                keeper.maintain_shard(shard).await.unwrap();
            }
            let find = |name: &str| {
                let found = settings.iter().find(|(key, _)| *key == name);
                Ok(found.map(|(_, value)| value.clone()))
            };
            let accounts = AccountRepository::sharded(keeper.clone());
            let app = build_router_with_dependencies(
                "numbers-after-restore",
                Some(first.clone()),
                accounts.clone(),
            )
            .layer(Extension(Arc::new(Gateways::from_settings(find, "test"))));
            let tools = mcp::Servers::start(first, accounts).await;
            (keeper, app, tools)
        });
        Self {
            runtime,
            app,
            keeper,
            tools,
        }
    }

    fn stop(self) {
        let Self {
            runtime,
            app,
            keeper,
            ..
        } = self;
        drop((app, keeper));
        runtime.shutdown_timeout(Duration::from_secs(5));
    }

    /// All tests here share the four password checks that one gateway does at a time.
    /// Whoever comes fifth is asked to come again, and does.
    fn send(&self, method: &str, path: &str, token: Option<&str>, body: Value) -> Answer {
        let mut answer = self.send_once(method, path, token, body.clone());
        for _ in 0..100 {
            if answer.body["error"] != "Authentication service is busy; retry shortly" {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
            answer = self.send_once(method, path, token, body.clone());
        }
        answer
    }

    fn send_once(&self, method: &str, path: &str, token: Option<&str>, body: Value) -> Answer {
        let app = self.app.clone();
        let ((status, headers), body) =
            self.runtime
                .block_on(platform_testkit::solving_challenges(body, move |body| {
                    let mut request = Request::builder()
                        .method(method)
                        .uri(path)
                        .header(header::CONTENT_TYPE, "application/json");
                    if let Some(token) = token {
                        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
                    }
                    let mut request = request.body(Body::from(body.to_string())).unwrap();
                    // Everybody has a line of her own, or the limit for one network ends it.
                    static LINES: AtomicU16 = AtomicU16::new(0);
                    let line = LINES.fetch_add(1, Ordering::SeqCst).to_be_bytes();
                    let address = SocketAddr::from(([198, 18 + line[0], line[1], 1], 40_000));
                    request.extensions_mut().insert(ConnectInfo(address));
                    let app = app.clone();
                    async move {
                        let response = app.oneshot(request).await.unwrap();
                        let head = (response.status(), response.headers().clone());
                        let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
                        (head, serde_json::from_slice(&bytes).unwrap_or_default())
                    }
                }));
        Answer {
            status,
            headers,
            body,
        }
    }

    fn login(&self, name: &str) -> Answer {
        let form = json!({"email": format!("{name}@example.test"), "password": PASSWORD});
        self.send("POST", "/api/auth/login", None, form)
    }

    fn balance(&self, session: &str) -> i64 {
        let shop = self.send("GET", "/api/shop", Some(session), json!({}));
        assert_eq!(shop.status, StatusCode::OK, "{}", shop.body);
        shop.body["data"]["balance"].as_i64().unwrap()
    }

    fn deliver(&self, webhook: &SignedWebhook) -> StatusCode {
        let mut request = Request::post("/api/webhooks/payments/stripe");
        for (name, value) in webhook.request().headers {
            request = request.header(name, value);
        }
        let body = Body::from(webhook.request().body.to_vec());
        let sent = self.app.clone().oneshot(request.body(body).unwrap());
        self.runtime.block_on(sent).unwrap().status()
    }

    fn register(&self, name: &str, universe: i64) -> (i32, Answer) {
        let email = format!("{name}@example.test");
        let mut body = platform_testkit::sign_up_body(name, &email, PASSWORD);
        body["universeId"] = json!(universe);
        let answer = self.send("POST", "/api/auth/register", None, body);
        answer.token(ACCESS_TOKEN_HEADER);
        let id = answer.body["data"]["user"]["id"].as_str().unwrap();
        (id.parse().unwrap(), answer)
    }

    /// Somebody new, with one of everything that names her or what is hers.
    fn holder(&self, outer: &Runtime, world: &World, name: &str, shard: usize) -> Holder {
        let (at, shard_id, universe) = SHARDS[shard];
        let (id, answer) = self.register(name, universe);
        let session = answer.token(ACCESS_TOKEN_HEADER);
        let client = outer.block_on(world.dbs[at].client());
        outer
            .block_on(client.execute(
                "UPDATE users SET email_verified = TRUE WHERE id = $1",
                &[&id],
            ))
            .unwrap();
        let database = world.dbs[at].database();
        let tool = self
            .runtime
            .block_on(mcp::player_token(&database, id, universe));
        let order = json!({
            "commandId": "command-1", "pack": "dm-500", "currency": "USD", "provider": "stripe",
            "country": "PT", "acceptTerms": true, "acceptImmediateDelivery": true,
            "confirmAge": true, "locale": "pt-PT",
        });
        let order = self.send("POST", "/api/payments/orders", Some(&session), order);
        assert_eq!(order.status, StatusCode::OK, "{}", order.body);
        let payment: String = outer
            .block_on(client.query_one(
                "SELECT to_jsonb(payment_orders)::TEXT FROM payment_orders WHERE user_id = $1",
                &[&id],
            ))
            .unwrap()
            .get(0);
        let start = payment.find("cs_test_").expect("an open payment");
        let checkout: String = payment[start..]
            .chars()
            .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '_')
            .collect();
        world.fake.finish(&checkout, "paid", "succeeded");
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let now = i64::try_from(now.as_secs()).unwrap();
        let notice = world
            .fake
            .session_event("checkout.session.completed", &checkout, SECRET, now);

        let forgot = json!({"email": format!("{name}@example.test")});
        let forgot = self.send("POST", "/api/auth/password/forgot", None, forgot);
        assert_eq!(forgot.status, StatusCode::ACCEPTED);
        let keys = IdentityKeys::from_environment().unwrap().action_tokens;
        let event: String = outer
            .block_on(client.query_one(
                "SELECT event_id FROM auth_action_tokens
                 WHERE purpose = 'password_reset' AND user_id = $1",
                &[&id],
            ))
            .unwrap()
            .get(0);
        let mail: i64 = outer
            .block_on(client.query_one(
                "INSERT INTO communication_outbox (universe_id, user_id, channel, category,
                        template_key, payload_identity, idempotency_key)
                 VALUES ($1, $2, 'email', 'gameplay_digest', 'notice', 'game_event:1', $3)
                 RETURNING id",
                &[&universe, &id, &format!("notice.{id}")],
            ))
            .unwrap()
            .get(0);
        outer
            .block_on(client.execute(
                "INSERT INTO privacy_communication_preferences
                        (universe_id, user_id, channel, category, enabled)
                 VALUES ($1, $2, 'email', 'gameplay_digest', TRUE)
                 ON CONFLICT (universe_id, user_id, channel, category) DO UPDATE SET enabled = TRUE",
                &[&universe, &id],
            ))
            .unwrap();
        Holder {
            name: name.to_string(),
            id,
            shard,
            refresh: answer.token(REFRESH_TOKEN_HEADER),
            session,
            tool,
            reset: keys.token("password_reset", &event).to_string(),
            unsubscribe: format!(
                "/api/communications/unsubscribe?token={}",
                unsubscribe_token(&keys, shard_id, mail)
            ),
            notice,
        }
    }

    /// Everything from before the restore, as its owner or a thief would try it.
    fn try_everything_of(&self, old: &Holder) {
        let name = &old.name;
        let me = self.send("GET", "/api/auth/me", Some(&old.session), json!({}));
        assert_eq!(me.status, StatusCode::UNAUTHORIZED, "{name}: {}", me.body);
        let refresh = json!({"refreshToken": old.refresh});
        let refresh = self.send("POST", "/api/auth/refresh", None, refresh);
        assert_eq!(
            refresh.status,
            StatusCode::UNAUTHORIZED,
            "{name}: {}",
            refresh.body
        );
        let tool = self
            .runtime
            .block_on(mcp::try_connect(&self.tools.player, &old.tool));
        assert!(
            tool.is_err(),
            "{name}: the token for assistants still works"
        );
        let reset = json!({"token": old.reset, "password": "StolenHorse3"});
        let reset = self.send("POST", "/api/auth/password/reset", None, reset);
        assert!(
            reset.status.is_client_error(),
            "{name}: {} {}",
            reset.status,
            reset.body
        );
        let mail = self.send("POST", &old.unsubscribe, None, json!({}));
        assert!(!mail.status.is_server_error(), "{name}: {}", mail.body);
        let notice = self.deliver(&old.notice);
        println!(
            "{name} ({}): mail link {}, notice {notice}",
            old.id, mail.status
        );
    }
}

fn play(restored: &[usize], with_copy: bool) {
    for (name, value) in [
        ("UNIVERSUS_ENV", "test"),
        ("JWT_SECRET", "integration-only-jwt-secret"),
        ("AUTH_ALLOW_LEGACY_HS256", "true"),
    ] {
        std::env::set_var(name, value);
    }
    let outer = Runtime::new().unwrap();
    let world = outer.block_on(World::open());

    // Before the backup.
    let game = Game::start(&world);
    let early: Vec<Holder> = (0..2)
        .map(|shard| game.holder(&outer, &world, &format!("Early{shard}"), shard))
        .collect();
    game.stop();
    let to = outer.block_on(world.back_up());

    // The lost time: so much happens that every table goes on in its next block.
    outer.block_on(world.use_up_the_blocks(with_copy));
    let game = Game::start(&world);
    let late: Vec<Holder> = (0..2)
        .map(|shard| game.holder(&outer, &world, &format!("Late{shard}"), shard))
        .collect();
    game.stop();
    let used: Vec<_> = SHARDS
        .iter()
        .map(|(at, ..)| outer.block_on(world.blocks(*at)))
        .collect();
    let highest = |table: &str| used.iter().map(|shard| shard[table]).max().unwrap();

    for at in restored {
        outer.block_on(world.restore(*at, &to));
    }
    println!("{}", world.recovery("settle", with_copy));
    let given = outer.block_on(world.blocks(1));
    // Somebody repeats it. Numbers are not endless.
    world.recovery("settle", with_copy);
    assert_eq!(outer.block_on(world.blocks(1)), given);
    world.recovery("check", with_copy);
    world.recovery("release", with_copy);

    // New people until numbers would meet: right away, and at the ends of the blocks.
    let mut new = Vec::new();
    for round in 0..3 {
        let game = Game::start(&world);
        for shard in 0..2 {
            let name = format!("New{round}{shard}");
            new.push(game.holder(&outer, &world, &name, shard));
        }
        game.stop();
        // Every number of the lost time belongs to its table alone, on both shards.
        for (shard, (at, name, _)) in SHARDS.iter().enumerate() {
            let now = outer.block_on(world.blocks(*at));
            for (table, end) in &now {
                let goes_on = !restored.contains(at) && used[shard][table] == *end;
                assert!(
                    *end > highest(table) || goes_on,
                    "{name} goes on with {table} up to {end}, but {} may be in use",
                    highest(table)
                );
            }
        }
        outer.block_on(world.use_up_the_blocks(true));
    }
    let numbers: Vec<i32> = new.iter().map(|one| one.id).collect();
    for old in &late {
        assert!(
            !numbers.contains(&old.id),
            "{} has {} again",
            old.name,
            old.id
        );
    }

    let game = Game::start(&world);
    let sessions: Vec<String> = new
        .iter()
        .map(|one| game.login(&one.name).token(ACCESS_TOKEN_HEADER))
        .collect();
    let before: Vec<i64> = sessions.iter().map(|one| game.balance(one)).collect();
    for old in early.iter().chain(&late) {
        game.try_everything_of(old);
    }
    for ((one, session), before) in new.iter().zip(&sessions).zip(before) {
        let me = game.send("GET", "/api/auth/me", Some(session), json!({}));
        assert_eq!(me.body["data"]["username"], one.name, "{}", me.body);
        assert_eq!(
            game.balance(session),
            before,
            "{} was paid for another",
            one.name
        );
        game.login(&one.name).token(ACCESS_TOKEN_HEADER);
        let mail = format!(
            "SELECT enabled::TEXT FROM privacy_communication_preferences
             WHERE user_id = {} AND category = 'gameplay_digest' AND channel = 'email'",
            one.id
        );
        let mail = outer.block_on(world.text(SHARDS[one.shard].0, &mail));
        assert_eq!(mail.as_deref(), Some("true"), "{}", one.name);
    }
    // Who was in the backup, or on a shard that was not lost, is still there and
    // got what was paid.
    for old in early.iter().chain(&late) {
        let was_lost = old.name.starts_with("Late") && restored.contains(&SHARDS[old.shard].0);
        let login = game.login(&old.name);
        if was_lost {
            assert!(
                login.status.is_client_error(),
                "{}: {}",
                old.name,
                login.body
            );
        } else {
            let balance = game.balance(&login.token(ACCESS_TOKEN_HEADER));
            assert_eq!(balance, 1_500 + 500, "{}", old.name);
        }
    }
    game.stop();
    outer.block_on(world.clean());
}

#[test]
fn everything_was_restored() {
    play(&[DIRECTORY, 1, 2], true);
}

#[test]
fn everything_was_restored_and_nothing_tells_about_the_lost_time() {
    play(&[DIRECTORY, 1, 2], false);
}

#[test]
fn only_the_directory_was_restored() {
    play(&[DIRECTORY], true);
}

#[test]
fn only_the_directory_was_restored_and_nothing_tells_about_the_lost_time() {
    play(&[DIRECTORY], false);
}

#[test]
fn only_one_shard_was_restored() {
    play(&[2], true);
}

#[test]
fn only_one_shard_was_restored_and_nothing_tells_about_the_lost_time() {
    play(&[2], false);
}
