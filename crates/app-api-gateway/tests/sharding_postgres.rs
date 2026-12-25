//! Two shards on two PostgreSQL servers behind one gateway (SHD-001 to
//! SHD-011, DB-5).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use app_api_gateway::accounts::{validate_runtime_configuration, AccountRepository, IdentityKeys};
use app_api_gateway::authorization::{ActorPolicy, ROUTE_AUTHORIZATION};
use app_api_gateway::providers::SignInProviders;
use app_api_gateway::rate_limit::RateLimits;
use app_api_gateway::request_counts::RequestCounter;
use app_api_gateway::routes::{build_router_with_counter, build_router_with_dependencies};
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use game_universe::{LocalizedText, UniverseState};
use platform_auth::{ACCESS_TOKEN_HEADER, REFRESH_TOKEN_HEADER};
use platform_db::{
    AccountCreateInput, Database, DirectoryError, Shard, ShardConnection, ShardRouter,
    UniverseActor, UniverseChange, UniverseMover,
};
use platform_testkit::{TestDatabase, TestServer};
use serde_json::{json, Value};
use tower::ServiceExt;

const PASSWORD: &str = "CorrectHorse1";
const NEW_PASSWORD: &str = "AnotherHorse2";
/// The universes that new databases come with, on the first and second shard.
const UNIVERSES: [i64; 2] = [1, 1_000_001];
const KEY: [u8; 32] = [7; 32];

struct Shards {
    app: Router,
    counter: RequestCounter,
    router: ShardRouter,
    dbs: [TestDatabase; 2],
    /// Password hashing admits few callers at once, so tests take turns.
    _turn: tokio::sync::MutexGuard<'static, ()>,
}

async fn turn() -> tokio::sync::MutexGuard<'static, ()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    TURN.lock().await
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Answer {
    fn header(&self, name: &str) -> String {
        assert_eq!(self.status, StatusCode::OK, "{}", self.body);
        self.headers[name].to_str().unwrap().to_string()
    }

    fn access(&self) -> String {
        self.header(ACCESS_TOKEN_HEADER)
    }

    fn refresh(&self) -> String {
        self.header(REFRESH_TOKEN_HEADER)
    }

    fn user_id(&self) -> i32 {
        self.body["data"]["user"]["id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    }
}

fn environment() {
    for (name, value) in [
        ("UNIVERSUS_ENV", "test"),
        ("JWT_SECRET", "integration-only-jwt-secret"),
        ("AUTH_ALLOW_LEGACY_HS256", "true"),
    ] {
        std::env::set_var(name, value);
    }
}

fn connection(shard_id: &str, db: &TestDatabase) -> ShardConnection {
    ShardConnection {
        shard_id: shard_id.to_string(),
        database_url: db.connection_url(),
    }
}

fn gateway(router: &ShardRouter, first: &TestDatabase) -> Router {
    counting_gateway(router, first, RequestCounter::default())
}

fn counting_gateway(router: &ShardRouter, first: &TestDatabase, counter: RequestCounter) -> Router {
    build_router_with_counter(
        "sharding-test",
        Some(first.database()),
        AccountRepository::sharded(router.clone()),
        SignInProviders::shared(),
        RateLimits::from_environment(),
        counter,
    )
}

async fn maintain(router: &ShardRouter) {
    for shard in router.shards() {
        router.maintain_shard(shard).await.unwrap();
    }
}

impl Shards {
    /// The directory is in the first shard.
    async fn open() -> Self {
        Self::on(TestDatabase::create().await, second_server().await).await
    }

    async fn on(first: TestDatabase, second: TestDatabase) -> Self {
        let url = first.connection_url();
        Self::with_directory(&url, first, second).await
    }

    async fn with_directory(directory: &str, first: TestDatabase, second: TestDatabase) -> Self {
        let turn = turn().await;
        environment();
        let router = ShardRouter::connect(
            Some(directory),
            &[
                connection("shard-1", &first),
                connection("shard-2", &second),
            ],
            KEY.to_vec(),
        )
        .unwrap();
        router.start().await.unwrap();
        maintain(&router).await;
        second.number_like(&first).await;
        let counter = RequestCounter::default();
        Self {
            app: counting_gateway(&router, &first, counter.clone()),
            counter,
            router,
            dbs: [first, second],
            _turn: turn,
        }
    }

    async fn send(&self, method: &str, path: &str, token: Option<&str>, body: Value) -> Answer {
        self.send_from([198, 51, 100, 1], method, path, token, &[], body)
            .await
    }

    async fn send_from(
        &self,
        ip: [u8; 4],
        method: &str,
        path: &str,
        token: Option<&str>,
        headers: &[(&str, &str)],
        body: Value,
    ) -> Answer {
        send_to(self.app.clone(), ip, method, path, token, headers, body).await
    }

    async fn register(&self, name: &str, universe_id: i64) -> Answer {
        self.register_as(name, &format!("{name}@example.test"), universe_id)
            .await
    }

    async fn register_as(&self, name: &str, email: &str, universe_id: i64) -> Answer {
        // Every registration from its own address, because of the limit.
        let ip = rand_ip();
        let mut body = platform_testkit::sign_up_body(name, email, PASSWORD);
        body["universeId"] = json!(universe_id);
        self.send_from(ip, "POST", "/api/auth/register", None, &[], body)
            .await
    }

    async fn login(&self, email: &str, password: &str) -> Answer {
        self.send(
            "POST",
            "/api/auth/login",
            None,
            json!({"email": email, "password": password}),
        )
        .await
    }

    /// Makes a player staff. Returns the token of an open staff session.
    async fn promote(&self, shard: usize, name: &str, user_id: i32) -> String {
        self.dbs[shard]
            .grant_staff_role(user_id, "superadmin")
            .await;
        // The new role has ended the first session.
        let login = self.login(&format!("{name}@example.test"), PASSWORD).await;
        let session: String = self.dbs[shard]
            .client()
            .await
            .query_one(
                "SELECT session_id FROM auth_sessions
                 WHERE user_id = $1 ORDER BY created_at DESC LIMIT 1",
                &[&user_id],
            )
            .await
            .unwrap()
            .get(0);
        self.dbs[shard].open_staff_session(&session).await;
        login.access()
    }

    async fn count(&self, shard: usize, query: &str) -> i64 {
        count(&self.dbs[shard], query).await
    }

    async fn mailed_token(&self, shard: usize, purpose: &str) -> String {
        let event_id: String = self.dbs[shard]
            .client()
            .await
            .query_one(
                "SELECT event_id FROM auth_action_tokens WHERE purpose = $1
                 ORDER BY created_at DESC LIMIT 1",
                &[&purpose],
            )
            .await
            .unwrap()
            .get(0);
        IdentityKeys::from_environment()
            .unwrap()
            .action_tokens
            .token(purpose, &event_id)
            .to_string()
    }
}

async fn send_to(
    app: Router,
    ip: [u8; 4],
    method: &str,
    path: &str,
    token: Option<&str>,
    headers: &[(&str, &str)],
    body: Value,
) -> Answer {
    let ((status, headers), body) = platform_testkit::solving_challenges(body, move |body| {
        send_once(app.clone(), ip, method, path, token, headers, body)
    })
    .await;
    Answer {
        status,
        headers,
        body,
    }
}

async fn send_once(
    app: Router,
    ip: [u8; 4],
    method: &str,
    path: &str,
    token: Option<&str>,
    headers: &[(&str, &str)],
    body: Value,
) -> ((StatusCode, HeaderMap), Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json");
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let mut request = request.body(Body::from(body.to_string())).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from((ip, 40_000))));
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or_default();
    ((status, headers), body)
}

fn rand_ip() -> [u8; 4] {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let [_, _, high, low] = NEXT.fetch_add(1, Ordering::Relaxed).to_be_bytes();
    [203, 0, high, low]
}

/// A database on a server of its own.
async fn second_server() -> TestDatabase {
    TestServer::start().await.create_database().await
}

async fn count(db: &TestDatabase, query: &str) -> i64 {
    db.client()
        .await
        .query_one(query, &[])
        .await
        .unwrap()
        .get(0)
}

/// Stops or continues a server that this test started.
fn docker(action: &str, db: &TestDatabase) {
    let output = std::process::Command::new("docker")
        .args([action, db.server().container_name()])
        .output()
        .expect("docker");
    assert!(
        output.status.success(),
        "docker {action}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Content of every table, to see whether anything was written.
async fn content(db: &TestDatabase) -> BTreeMap<String, String> {
    let client = db.client().await;
    let tables = client
        .query(
            "SELECT tablename FROM pg_tables WHERE schemaname = 'public'",
            &[],
        )
        .await
        .unwrap();
    let mut content = BTreeMap::new();
    for table in tables {
        let table: String = table.get(0);
        // The directory, limits per address and pictures are common to the shards.
        if table.starts_with("directory_")
            || table == "auth_login_throttles"
            || table == "planet_images"
        {
            continue;
        }
        let digest = client
            .query_one(
                &format!(
                    "SELECT md5(COALESCE(string_agg(entry::TEXT, '|' ORDER BY entry::TEXT), ''))
                     FROM {table} AS entry"
                ),
                &[],
            )
            .await
            .unwrap()
            .get(0);
        content.insert(table, digest);
    }
    content
}

#[tokio::test(flavor = "multi_thread")]
async fn players_on_two_shards_register_log_in_build_and_fly() {
    let shards = Shards::open().await;
    let list = shards.send("GET", "/api/universe", None, json!({})).await;
    let ids: Vec<i64> = list.body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|universe| universe["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, UNIVERSES, "{}", list.body);

    let mut user_ids = Vec::new();
    for (shard, name) in ["Alice", "Bruno"].into_iter().enumerate() {
        let registered = shards.register(name, UNIVERSES[shard]).await;
        user_ids.push(registered.user_id());
        let login = shards
            .login(&format!("{name}@example.test"), PASSWORD)
            .await;
        let token = login.access();
        assert_eq!(login.user_id(), user_ids[shard]);

        let sql = shards.dbs[shard].client().await;
        let row = sql
            .query_one(
                "UPDATE planets SET small_cargo = 5, metal = 100000, crystal = 100000,
                                    deuterium = 100000, last_resource_update = now()
                 WHERE user_id = $1 RETURNING id, galaxy, system, position",
                &[&user_ids[shard]],
            )
            .await
            .unwrap();
        let (planet, galaxy, system): (i32, i32, i32) = (row.get(0), row.get(1), row.get(2));
        let outpost = if row.get::<_, i32>(3) == 9 { 10 } else { 9 };
        sql.execute(
            "INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             VALUES ($1, $2, 'Outpost', $3, $4, $5)",
            &[
                &user_ids[shard],
                &UNIVERSES[shard],
                &galaxy,
                &system,
                &outpost,
            ],
        )
        .await
        .unwrap();

        let build = shards
            .send(
                "POST",
                &format!("/api/planets/{planet}/build"),
                Some(&token),
                json!({"buildingType": "metalMine"}),
            )
            .await;
        assert_eq!(build.status, StatusCode::OK, "{}", build.body);
        let fleet = shards
            .send(
                "POST",
                "/api/fleet/send",
                Some(&token),
                json!({
                    "commandId": format!("sharding-test-{shard}"),
                    "mission": "deploy",
                    "originPlanetId": planet.to_string(),
                    "targetKind": "planet",
                    "targetGalaxy": galaxy,
                    "targetSystem": system,
                    "targetPosition": outpost,
                    "ships": [{"shipType": "smallCargo", "count": 2}],
                    "cargo": {"metal": 10}
                }),
            )
            .await;
        assert_eq!(fleet.status, StatusCode::OK, "{}", fleet.body);
    }
    assert_eq!(
        user_ids[0], user_ids[1],
        "both shards number from the start"
    );
    for shard in 0..2 {
        for query in [
            "SELECT COUNT(*) FROM construction_queue",
            "SELECT COUNT(*) FROM users",
        ] {
            assert_eq!(shards.count(shard, query).await, 1, "{query}");
        }
    }
    // The directory holds no address, and its entries are complete.
    let directory = shards.dbs[0].client().await;
    let entries = directory
        .query(
            "SELECT account::TEXT AS entry, user_id FROM directory_accounts AS account",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(entries.len(), 2);
    for entry in entries {
        assert!(!entry.get::<_, String>("entry").contains("example.test"));
        assert_eq!(entry.get::<_, Option<i32>>("user_id"), Some(user_ids[0]));
    }
}

/// Calls every route there is as the player of one shard, with the numbers that
/// player and the one on the other shard have in common, and with hints that
/// point to the other shard.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_number_on_two_shards_never_crosses_over_on_any_route() {
    let shards = Shards::open().await;
    let mut tokens = Vec::new();
    let mut numbers = Vec::new();
    for (shard, name) in ["Alice", "Bruno"].into_iter().enumerate() {
        let registered = shards.register(name, UNIVERSES[shard]).await;
        let user_id = registered.user_id();
        let sql = shards.dbs[shard].client().await;
        let planet: i32 = sql
            .query_one(
                "UPDATE planets SET name = $2, metal = 500000, crystal = 500000,
                                    deuterium = 500000, small_cargo = 50
                 WHERE user_id = $1 RETURNING id",
                &[&user_id, &format!("{name}World")],
            )
            .await
            .unwrap()
            .get(0);
        tokens.push(shards.promote(shard, name, user_id).await);
        numbers.push((user_id, planet));
    }
    assert_eq!(numbers[0], numbers[1]);
    let (user_id, planet) = numbers[0];
    // One player calls every route three times within a minute.
    for db in &shards.dbs {
        db.client()
            .await
            .batch_execute(
                "UPDATE config_parameters SET current_value = max_value
                 WHERE parameter_key IN ('limits.changes_per_minute', 'limits.requests_per_minute')",
            )
            .await
            .unwrap();
    }
    maintain(&shards.router).await;

    for (own, other, foreign_name) in [(0, 1, "Bruno"), (1, 0, "Alice")] {
        let before = content(&shards.dbs[other]).await;
        let own_before = content(&shards.dbs[own]).await;
        let foreign = UNIVERSES[other];
        let mut called = 0;
        let mut served = 0;
        let mut unserved = Vec::new();
        // Those that end something for the player come last.
        let mut rules: Vec<_> = ROUTE_AUTHORIZATION.iter().collect();
        rules.sort_by_key(|rule| {
            rule.path.contains("/vacation")
                || rule.path == "/api/alliance/leave"
                || rule.path.starts_with("/api/universe/")
        });
        for rule in rules {
            // These end the session, or are tested on their own.
            if rule.path.starts_with("/api/auth/") && rule.method != "GET"
                || rule.path.starts_with("/api/shards/")
                || matches!(rule.policy, ActorPolicy::Service { .. })
            {
                continue;
            }
            let path = rule
                .path
                .split('/')
                .map(|segment| match segment {
                    ":user_id" => user_id.to_string(),
                    ":planet_id" => planet.to_string(),
                    ":key" => "universe.speed".to_string(),
                    // Staff change universes of every shard, but not by a hint.
                    ":id" if rule.path.starts_with("/api/universe/") => UNIVERSES[own].to_string(),
                    segment if segment.starts_with(':') => "1".to_string(),
                    segment => segment.to_string(),
                })
                .collect::<Vec<_>>()
                .join("/");
            let query = format!("?universeId={foreign}&universe_id={foreign}&shardId=x");
            // Routes know a field by one of its names or both, some want numbers
            // as text, and some refuse any query.
            let hints = json!({
                "quantity": 1, "count": 1, "type": "universe_merged", "category": "other",
                "title": "Hint", "message": "Hint", "name": "Renamed", "tag": "RND",
                "to": "Nobody", "subject": "Hint", "body": "Hint", "reason": "test"
            });
            let with = |fields: Value| {
                let mut body = hints.clone();
                let fields = fields.as_object().unwrap().clone();
                body.as_object_mut().unwrap().extend(fields);
                body
            };
            let camel = json!({
                "universeId": foreign, "userId": user_id, "planetId": planet.to_string(),
                "buildingType": "metalMine", "shipType": "smallCargo", "eventType": "page_view"
            });
            let numbers = json!({
                "universeId": foreign, "userId": user_id, "planetId": planet
            });
            let snake = json!({
                "universe_id": foreign, "user_id": user_id, "planet_id": planet,
                "building_type": "metalMine", "ship_type": "smallCargo", "event_type": "page_view"
            });
            let calls = [
                (with(camel), query.as_str()),
                (with(numbers), ""),
                (with(snake), ""),
            ];
            let mut succeeded = false;
            for (body, query) in calls {
                let answer = shards
                    .send_from(
                        [198, 51, 100, 9],
                        rule.method,
                        &format!("{path}{query}"),
                        Some(&tokens[own]),
                        &[
                            ("x-shard-id", if own == 0 { "shard-2" } else { "shard-1" }),
                            ("x-universe-id", &foreign.to_string()),
                        ],
                        body,
                    )
                    .await;
                succeeded |= answer.status.is_success();
                // The history of the common settings names who changed them.
                assert!(
                    rule.path == "/api/config/history"
                        || !answer.body.to_string().contains(foreign_name),
                    "{} {} shows the other shard: {}",
                    rule.method,
                    rule.path,
                    answer.body
                );
                if rule.path == "/api/planets/:planet_id/build" {
                    assert!(succeeded, "{}", answer.body);
                }
            }
            called += 1;
            served += usize::from(succeeded);
            if !succeeded {
                unserved.push(format!("{} {}", rule.method, rule.path));
            }
        }
        // Otherwise they come on the side, perhaps while the other shard is looked at.
        shards.counter.write_down().await;
        println!("shard {own}: {served} of {called} routes served, not: {unserved:#?}");
        assert!(called > 100 && served > 40, "{served} of {called} served");
        assert_eq!(
            content(&shards.dbs[other]).await,
            before,
            "from shard {own}"
        );
        let own_after = content(&shards.dbs[own]).await;
        for table in ["planets", "notifications", "antiabuse_request_days"] {
            assert_ne!(
                own_after[table], own_before[table],
                "{table} was not written"
            );
        }
    }
}

/// Whether a route for staff or services finds the right shard is decided in
/// `shard_route.rs`. A new one fails here until somebody has done so.
#[test]
fn every_route_for_staff_has_a_shard() {
    const DECIDED: &[&str] = &[
        // The player in the path or the body, wherever they are.
        "/api/achievements/user/",
        "/api/notifications",
        // The first shard, from which settings are copied.
        "/api/config/",
        // The registry of servers, in the directory.
        "/api/shards/",
        // The record of whoever asks, on their own shard.
        "/api/staff-changes",
        // The universe in the path. A new one goes to the shard that is named.
        "/api/universe/",
    ];
    let open: Vec<_> = ROUTE_AUTHORIZATION
        .iter()
        .filter(|rule| !matches!(rule.policy, ActorPolicy::Public | ActorPolicy::Player))
        .filter(|rule| !DECIDED.iter().any(|prefix| rule.path.starts_with(prefix)))
        .map(|rule| format!("{} {}", rule.method, rule.path))
        .collect();
    assert_eq!(open, Vec::<String>::new());
}

/// Staff act on players and universes of every shard, as at the admin API.
#[tokio::test(flavor = "multi_thread")]
async fn staff_reach_players_and_universes_of_the_other_shard() {
    let shards = Shards::open().await;
    let alice = shards.register("Alice", UNIVERSES[0]).await.user_id();
    let alice = shards.promote(0, "Alice", alice).await;
    shards.register("Bruno", UNIVERSES[1]).await.access();
    let carla = shards.register("Carla", UNIVERSES[1]).await.user_id();
    let staff_of_two = shards.promote(1, "Carla", carla).await;
    maintain(&shards.router).await;
    let ask = |method: &'static str, path: String, body: Value| {
        let (shards, alice) = (&shards, &alice);
        async move { shards.send(method, &path, Some(alice), body).await }
    };

    // A player.
    let service = platform_auth::generate_service_token(
        &platform_auth::AuthConfig::from_env(),
        "notifier",
        "universus",
        &["achievements.write", "notifications.write"],
        60,
    )
    .unwrap();
    for token in [&alice, &service] {
        let note = json!({"userId": carla, "type": "universe_merged", "title": "Hello",
                          "message": "From staff"});
        let sent = shards
            .send("POST", "/api/notifications", Some(token), note)
            .await;
        assert_eq!(sent.status, StatusCode::OK, "{}", sent.body);
    }
    let noted =
        format!("SELECT COUNT(*) FROM notifications WHERE user_id = {carla} AND title = 'Hello'");
    assert_eq!(shards.count(1, &noted).await, 2);
    let list = ask(
        "GET",
        format!("/api/notifications?userId={carla}"),
        json!({}),
    )
    .await;
    assert!(list.body.to_string().contains("Hello"), "{}", list.body);
    let badge = shards.count(1, "SELECT MIN(id)::BIGINT FROM badges").await;
    let path = format!("/api/achievements/user/{carla}/badges");
    // Staff give at the admin API (ACT-021), services here.
    let refused = ask("POST", format!("{path}/{badge}"), json!({})).await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    let give = |path: String| {
        let (shards, service) = (&shards, &service);
        async move { shards.send("POST", &path, Some(service), json!({})).await }
    };
    let given = give(format!("{path}/{badge}")).await;
    assert_eq!(given.status, StatusCode::OK, "{}", given.body);
    let shown = ask("GET", path, json!({})).await;
    assert_eq!(
        shown.body["data"].as_array().map(Vec::len),
        Some(1),
        "{}",
        shown.body
    );
    let nobody = give(format!("/api/achievements/user/99999/badges/{badge}")).await;
    assert_eq!(nobody.status, StatusCode::NOT_FOUND, "{}", nobody.body);

    // A universe.
    let stats = ask(
        "GET",
        format!("/api/universe/{}/stats", UNIVERSES[1]),
        json!({}),
    )
    .await;
    assert_eq!(stats.status, StatusCode::OK, "{}", stats.body);
    let new = json!({"name": "Chosen"});
    let unnamed = ask("POST", "/api/universe/create".to_string(), new.clone()).await;
    assert_eq!(
        (unnamed.status, &unnamed.body["code"]),
        (StatusCode::CONFLICT, &json!("shard_required"))
    );
    let created = shards
        .send_from(
            [198, 51, 100, 1],
            "POST",
            "/api/universe/create",
            Some(&alice),
            &[("x-universus-shard", "shard-2")],
            new,
        )
        .await;
    assert_eq!(created.status, StatusCode::OK, "{}", created.body);
    let chosen = "SELECT COALESCE(MAX(id), 0) FROM universes WHERE name = 'Chosen'";
    assert_eq!(shards.count(0, chosen).await, 0);
    let chosen = shards.count(1, chosen).await;
    maintain(&shards.router).await;

    // Two universes of the second shard merge. Two of different shards cannot,
    // and the answer says which is where.
    let merge = |source: i64, target: i64| {
        ask(
            "PATCH",
            format!("/api/universe/{source}/merge"),
            json!({"targetUniverseId": target}),
        )
    };
    let plan = merge(chosen, UNIVERSES[1]).await;
    assert_eq!(plan.status, StatusCode::OK, "{}", plan.body);
    let apart = merge(chosen, UNIVERSES[0]).await;
    assert_eq!(apart.status, StatusCode::CONFLICT, "{}", apart.body);
    assert_eq!(apart.body["code"], json!("merge_across_shards"));
    assert_eq!(apart.body["sourceShardId"], json!("shard-2"));
    assert_eq!(apart.body["targetShardId"], json!("shard-1"));
    let unknown = merge(chosen, 77).await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND, "{}", unknown.body);

    // Settings are changed on the first shard, whoever does it: the others are
    // overwritten from there.
    let changed = shards
        .send(
            "PUT",
            "/api/config/parameters/messages.per_minute",
            Some(&staff_of_two),
            json!({"value": 3, "reason": "test"}),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
    let recorded = format!("SELECT COUNT(*) FROM config_change_history WHERE changed_by = {carla}");
    assert_eq!(shards.count(0, &recorded).await, 1);
    // As the sharding worker does it.
    let owner = |index: usize| ShardConnection {
        shard_id: format!("shard-{}", index + 1),
        database_url: shards.dbs[index].owner_url(),
    };
    UniverseMover::new(shards.router.clone(), &[owner(0), owner(1)])
        .unwrap()
        .copy_common_tables("shard-2")
        .await
        .unwrap();
    let speed = "SELECT current_value::BIGINT FROM config_parameters
                 WHERE parameter_key = 'messages.per_minute'";
    assert_eq!(shards.count(1, speed).await, 3);
}

/// UNI-004: staff of one shard announce something in a universe of each. The
/// players of that universe get it with their universe, and nobody with another.
#[tokio::test(flavor = "multi_thread")]
async fn an_announcement_reaches_the_universe_it_is_for() {
    let shards = Shards::open().await;
    let alice = shards.register("Alice", UNIVERSES[0]).await.user_id();
    let alice = shards.promote(0, "Alice", alice).await;
    let players = [
        shards.register("Bruno", UNIVERSES[0]).await.access(),
        shards.register("Carla", UNIVERSES[1]).await.access(),
    ];
    maintain(&shards.router).await;
    let announce = |token: &str, universe: i64, text: Value| {
        let (shards, token) = (&shards, token.to_string());
        let path = format!("/api/universe/{universe}/announcement");
        async move { shards.send("PATCH", &path, Some(&token), text).await }
    };
    // What each player reads of their own universe, and in the list of all.
    let read = || async {
        let mut own = Vec::new();
        for (token, universe) in players.iter().zip(UNIVERSES) {
            let path = format!("/api/universe/{universe}");
            let answer = shards.send("GET", &path, Some(token), json!({})).await;
            assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
            let text = answer.body["data"]["announcement"].clone();
            let list = shards
                .send("GET", "/api/universe", Some(token), json!({}))
                .await;
            let listed = list.body["data"].as_array().unwrap().iter();
            let listed: Vec<_> = listed.filter(|row| row["id"] == json!(universe)).collect();
            assert_eq!(listed.len(), 1, "{}", list.body);
            assert_eq!(listed[0]["announcement"], text);
            own.push(text);
        }
        own
    };
    let before = read().await;
    let texts = [
        json!({"en-US": "Storm over the first", "de-DE": "Sturm im ersten"}),
        json!({"en-US": "Storm over the second"}),
    ];
    let first = announce(&alice, UNIVERSES[0], json!({"text": texts[0]})).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.body);
    assert_eq!(read().await, [texts[0].clone(), before[1].clone()]);
    let second = announce(&alice, UNIVERSES[1], json!({"text": texts[1]})).await;
    assert_eq!(second.status, StatusCode::OK, "{}", second.body);
    assert_eq!(read().await, texts);
    for universe in UNIVERSES {
        let refused = announce(&players[1], universe, json!({"text": {"en-US": "Mine"}})).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", refused.body);
    }
    // Taken away in one, it stays in the other.
    let gone = announce(&alice, UNIVERSES[1], json!({"text": {}})).await;
    assert_eq!(gone.status, StatusCode::OK, "{}", gone.body);
    assert_eq!(read().await, [texts[0].clone(), Value::Null]);
}

/// The two players have the same user id and the same planet id.
#[tokio::test(flavor = "multi_thread")]
async fn units_of_a_planet_are_those_of_the_players_own_shard() {
    let shards = Shards::open().await;
    let mut players = Vec::new();
    for (shard, name) in ["Alice", "Bruno"].into_iter().enumerate() {
        let registered = shards.register(name, UNIVERSES[shard]).await;
        let planet: i32 = shards.dbs[shard]
            .client()
            .await
            .query_one(
                &format!(
                    "UPDATE planets SET cruiser = {count}, rocket_launcher = {count},
                            anti_ballistic_missile = {count}
                     WHERE user_id = $1 RETURNING id",
                    count = [7331, 7332][shard]
                ),
                &[&registered.user_id()],
            )
            .await
            .unwrap()
            .get(0);
        let login = shards
            .login(&format!("{name}@example.test"), PASSWORD)
            .await;
        players.push((registered.user_id(), planet, login.access()));
    }
    assert_eq!(players[0].0, players[1].0);
    assert_eq!(players[0].1, players[1].1);
    for (own, foreign) in [(0, "7332"), (1, "7331")] {
        let (_, planet, token) = &players[own];
        for path in ["/api/planets".to_string(), format!("/api/planets/{planet}")] {
            let answer = shards.send("GET", &path, Some(token), json!({})).await;
            assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
            let data = &answer.body["data"];
            let shown = if data.is_array() { &data[0] } else { data };
            let count = json!([7331, 7332][own]);
            assert_eq!(shown["ships"]["cruiser"], count, "{path}");
            assert_eq!(shown["defences"]["rocketLauncher"], count);
            assert_eq!(shown["missiles"]["antiBallisticMissile"], count);
            assert!(!answer.body.to_string().contains(foreign), "{path}");
        }
    }
}

/// Messages, trades, missiles, moons and colonies of two players with the same
/// numbers. Unlike the test above, both have something behind every number.
#[tokio::test(flavor = "multi_thread")]
async fn messages_trades_missiles_moons_and_colonies_stay_on_their_shard() {
    let shards = Shards::open().await;
    let mut tokens = Vec::new();
    let mut numbers = Vec::new();
    let names = [["Alice", "Astrid"], ["Bruno", "Bella"]];
    for (shard, [name, friend]) in names.into_iter().enumerate() {
        let player = shards.register(name, UNIVERSES[shard]).await;
        let partner = shards.register(friend, UNIVERSES[shard]).await;
        let (user, other) = (player.user_id(), partner.user_id());
        let sql = shards.dbs[shard].client().await;
        sql.batch_execute(&format!(
            "UPDATE planets SET galaxy = 2, system = 30, position = CASE user_id WHEN {user} THEN 5
                    ELSE 6 END, metal = 500000, crystal = 500000, deuterium = 5000000,
                    large_cargo = 20, rocket_launcher = 50, missile_silo = 4,
                    interplanetary_missile = 6;
             INSERT INTO planets (user_id, universe_id, name, galaxy, system, position)
             SELECT id, universe_id, '{name}Colony', 2, 30, 9 FROM users WHERE id = {user};
             INSERT INTO moons (planet_id, user_id, universe_id, name, diameter, total_fields)
             SELECT id, user_id, universe_id, '{name}Moon', 6400, 1 FROM planets
             WHERE user_id = {user} AND position = 5;
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET impulse_drive = 1, computer_technology = 10;
             UPDATE users SET email_verified = TRUE;"
        ))
        .await
        .unwrap();
        let planet = |position: i32| {
            let sql = &sql;
            async move {
                sql.query_one("SELECT id FROM planets WHERE position = $1", &[&position])
                    .await
                    .unwrap()
                    .get::<_, i32>(0)
            }
        };
        let (home, theirs, colony) = (planet(5).await, planet(6).await, planet(9).await);
        let moon: i32 = sql
            .query_one("SELECT id FROM moons", &[])
            .await
            .unwrap()
            .get(0);
        let (token, partner) = (player.access(), partner.access());
        let done = |token: String, path: &'static str, body: Value| {
            let shards = &shards;
            async move {
                let answer = shards.send("POST", path, Some(&token), body).await;
                assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.body);
                answer.body["data"].clone()
            }
        };
        // The keys are the same on both shards as well.
        let letter = json!({"commandId": "letter", "to": name, "subject": format!("{friend} writes"),
                            "body": "Hello"});
        done(partner.clone(), "/api/messages/send", letter).await;
        let offer = json!({"commandId": "offer", "planetId": home,
                           "offered": {"resource": "metal", "amount": 3000},
                           "wanted": {"resource": "crystal", "amount": 2000},
                           "ships": {"large_cargo": 1}});
        let listing = done(token.clone(), "/api/marketplace/listings", offer).await;
        let strike = json!({"commandId": "strike", "originPlanetId": home.to_string(),
                            "targetGalaxy": 2, "targetSystem": 30, "targetPosition": 6,
                            "missiles": 2});
        done(token.clone(), "/api/missiles/launch", strike).await;
        tokens.push([token, partner]);
        numbers.push([
            i64::from(user),
            i64::from(other),
            i64::from(home),
            i64::from(theirs),
            i64::from(colony),
            i64::from(moon),
            listing["listing"]["id"].as_i64().unwrap(),
        ]);
    }
    assert_eq!(numbers[0], numbers[1]);
    let [user, _, home, _, colony, moon, listing] = numbers[0];

    // Impacts, which each shard's own scheduler works out.
    for db in &shards.dbs {
        db.client()
            .await
            .batch_execute(
                "UPDATE missile_attacks SET launched_at = launched_at - INTERVAL '1 day',
                                            arrives_at = arrives_at - INTERVAL '1 day'",
            )
            .await
            .unwrap();
        let result = db.database().process_due_missile_attacks(10).await.unwrap();
        assert_eq!(result.errors, Vec::<String>::new());
    }

    for (own, foreign) in [(0, 1), (1, 0)] {
        let [token, partner] = &tokens[own];
        let [name, friend] = names[own];
        let inbox = shards.send("GET", "/api/messages", Some(token), json!({}));
        let inbox = inbox.await.body["data"].clone();
        assert_eq!(inbox.as_array().unwrap().len(), 2, "{inbox}");
        let letter = inbox
            .as_array()
            .unwrap()
            .iter()
            .find(|message| message["report"].is_null())
            .unwrap()["id"]
            .clone();
        for (reader, path, expected) in [
            (token, "/api/messages".to_string(), friend.to_string()),
            (
                token,
                format!("/api/messages/{letter}"),
                format!("{friend} writes"),
            ),
            (
                partner,
                "/api/messages?box=outbox".to_string(),
                format!("{friend} writes"),
            ),
            (
                partner,
                "/api/marketplace/listings".to_string(),
                name.to_string(),
            ),
            (
                partner,
                format!("/api/marketplace/listings/{listing}"),
                name.to_string(),
            ),
            (
                token,
                "/api/missiles/reports".to_string(),
                "attacker".to_string(),
            ),
            (token, "/api/moons".to_string(), format!("{name}Moon")),
            (token, format!("/api/moons/{home}"), format!("{name}Moon")),
            (
                token,
                format!("/api/moons/id/{moon}"),
                format!("{name}Moon"),
            ),
            (
                token,
                format!("/api/planets/{colony}/abandon"),
                format!("{name}Colony"),
            ),
        ] {
            let hints = [
                (
                    "x-shard-id",
                    if own == 0 { "shard-2" } else { "shard-1" }.to_string(),
                ),
                ("x-universe-id", UNIVERSES[foreign].to_string()),
            ];
            let hints = hints
                .iter()
                .map(|(key, value)| (*key, value.as_str()))
                .collect::<Vec<_>>();
            let ip = [198, 51, 100, 1];
            let answer = shards
                .send_from(ip, "GET", &path, Some(reader), &hints, json!({}))
                .await;
            assert_eq!(answer.status, StatusCode::OK, "{path}: {}", answer.body);
            let text = answer.body.to_string();
            assert!(text.contains(&expected), "{path}: {text}");
            for stranger in names[foreign] {
                assert!(!text.contains(stranger), "{path}: {text}");
            }
        }

        // The data export of one shard knows nothing of the other.
        let export = shards.dbs[own]
            .database()
            .privacy_export_snapshot(UNIVERSES[own], i32::try_from(user).unwrap())
            .await
            .unwrap();
        assert_eq!(export["messages"].as_array().unwrap().len(), 2);
        let text = export.to_string();
        assert!(text.contains(&format!("{friend} writes")), "{text}");
        assert!(text.contains(&format!("{name}Colony")), "{text}");
        for stranger in names[foreign] {
            assert!(!text.contains(stranger), "{text}");
        }
    }

    // Writing with the common numbers changes one shard.
    let before = content(&shards.dbs[1]).await;
    let [token, partner] = &tokens[0];
    let inbox = shards
        .send("GET", "/api/messages", Some(token), json!({}))
        .await;
    let letter = inbox.body["data"][0]["id"].clone();
    for (method, path, token, body) in [
        (
            "DELETE",
            format!("/api/messages/{letter}"),
            token,
            json!({}),
        ),
        (
            "POST",
            "/api/player-blocks".to_string(),
            partner,
            json!({"username": "Alice", "scope": "all"}),
        ),
        (
            "DELETE",
            format!("/api/marketplace/listings/{listing}"),
            token,
            json!({}),
        ),
        (
            "POST",
            format!("/api/planets/{colony}/abandon"),
            token,
            json!({"password": PASSWORD}),
        ),
    ] {
        let answer = shards.send(method, &path, Some(token), body).await;
        assert!(answer.status.is_success(), "{path}: {}", answer.body);
    }
    assert_eq!(content(&shards.dbs[1]).await, before);
    let colonies = "SELECT COUNT(*) FROM planets WHERE position = 9";
    assert_eq!(shards.count(0, colonies).await, 0);
    assert_eq!(shards.count(1, colonies).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_is_good_for_its_own_shard_only() {
    let shards = Shards::open().await;
    let alice = shards.register("Alice", UNIVERSES[0]).await;
    let bruno = shards.register("Bruno", UNIVERSES[1]).await;
    assert_eq!(alice.user_id(), bruno.user_id());
    let session_id = bruno.body["data"]["sessionId"].as_str().unwrap();
    let config = platform_auth::AuthConfig::from_env();
    let token = |universe_id| {
        platform_auth::generate_session_token_with_email(
            &config,
            &bruno.user_id().to_string(),
            "Bruno",
            None,
            "player",
            universe_id,
            session_id,
            0,
        )
        .unwrap()
    };
    // Even with a valid signature: the session is not on that shard.
    for (universe_id, expected) in [
        (Some(UNIVERSES[1]), StatusCode::OK),
        (Some(UNIVERSES[0]), StatusCode::UNAUTHORIZED),
        (Some(77), StatusCode::UNAUTHORIZED),
        (None, StatusCode::UNAUTHORIZED),
    ] {
        let status = shards
            .send("GET", "/api/auth/me", Some(&token(universe_id)), json!({}))
            .await
            .status;
        assert_eq!(status, expected, "{universe_id:?}");
    }

    // Services are not bound to a session, so they have to name the universe.
    let service = platform_auth::generate_service_token(
        &config,
        "test-service",
        "universus",
        &["notifications.write"],
        300,
    )
    .unwrap();
    let answer = shards
        .send(
            "POST",
            "/api/notifications",
            Some(&service),
            json!({"userId": alice.user_id(), "type": "system", "title": "a", "message": "b"}),
        )
        .await;
    assert_eq!(answer.body["code"], "universe_required", "{}", answer.body);

    // Without login nothing but the open routes, and no shard is guessed.
    for path in ["/api/leaderboard/players", "/api/galaxy", "/api/alliances"] {
        let answer = shards.send("GET", path, None, json!({})).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{path}");
    }
    for id in UNIVERSES {
        let path = format!("/api/universe/{id}");
        let answer = shards.send("GET", &path, None, json!({})).await;
        assert_eq!(answer.status, StatusCode::OK, "{path}");
    }
    let unknown = shards
        .send("GET", "/api/universe/77", None, json!({}))
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_or_address_exists_once_even_in_a_race() {
    let shards = Shards::open().await;
    shards.register("Alice", UNIVERSES[0]).await.access();
    let same_name = shards
        .register_as("aLICE", "other@example.test", UNIVERSES[1])
        .await;
    assert_eq!(same_name.status, StatusCode::CONFLICT);
    assert_eq!(same_name.body["code"], "account_exists");
    let same_email = shards
        .register_as("Other", "ALICE@example.test", UNIVERSES[1])
        .await;
    assert_eq!(same_email.status, StatusCode::CONFLICT);
    assert_eq!(shards.count(1, "SELECT COUNT(*) FROM users").await, 0);

    for round in 0..8 {
        let name = format!("Racer{round}");
        let left_email = format!("left{round}@example.test");
        let right_email = format!("right{round}@example.test");
        let (left_name, right_name) = (format!("Left{round}"), format!("Right{round}"));
        // First the same name, then the same address.
        let (left, right) = tokio::join!(
            shards.register_as(&name, &left_email, UNIVERSES[0]),
            shards.register_as(&name, &right_email, UNIVERSES[1]),
        );
        one_wins(&left, &right);
        let email = format!("racer-mail{round}@example.test");
        let (left, right) = tokio::join!(
            shards.register_as(&left_name, &email, UNIVERSES[0]),
            shards.register_as(&right_name, &email, UNIVERSES[1]),
        );
        one_wins(&left, &right);
    }
    let players = "SELECT COUNT(*) FROM users";
    assert_eq!(
        shards.count(0, players).await + shards.count(1, players).await,
        17
    );
    // The losers left nothing behind.
    maintain(&shards.router).await;
    let entries = "SELECT COUNT(*) FROM directory_accounts";
    assert_eq!(shards.count(0, entries).await, 17);
    let open = "SELECT COUNT(*) FROM directory_accounts WHERE user_id IS NULL";
    assert_eq!(shards.count(0, open).await, 0);
}

fn one_wins(left: &Answer, right: &Answer) {
    let mut statuses = [left.status, right.status];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{} {}",
        left.body,
        right.body
    );
}

fn account(name: &str) -> AccountCreateInput {
    AccountCreateInput {
        username: name.to_string(),
        email: format!("{name}@example.test"),
        password_hash: "!test!".to_string(),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_registration_that_is_cut_off_leaves_nothing_half_done() {
    let shards = Shards::open().await;
    let router = &shards.router;
    let reserve = |name: &'static str| async move {
        router
            .reserve_account(name, &format!("{name}@example.test"), UNIVERSES[1])
            .await
    };
    // The gateway stopped before, or after it created the account.
    reserve("Before").await.unwrap();
    reserve("After").await.unwrap();
    reserve("Drained").await.unwrap();
    let second = shards.dbs[1].database();
    for name in ["After", "Drained"] {
        second
            .register_account_in_universe(account(name), Some(UNIVERSES[1]))
            .await
            .unwrap();
    }
    // One of them is settled by the queue of changed accounts, the other only
    // by the look at old reservations.
    let sql = shards.dbs[1].client().await;
    sql.execute(
        "DELETE FROM directory_sync_queue USING users
         WHERE users.id = user_id AND username = 'After'",
        &[],
    )
    .await
    .unwrap();
    let directory = shards.dbs[0].client().await;
    let open = "SELECT COUNT(*) FROM directory_accounts WHERE user_id IS NULL";

    maintain(router).await;
    assert_eq!(shards.count(0, open).await, 2, "a recent one is left alone");
    assert!(reserve("Before").await.is_err());

    directory
        .execute(
            "UPDATE directory_accounts SET reserved_at = now() - interval '10 minutes'",
            &[],
        )
        .await
        .unwrap();
    maintain(router).await;
    assert_eq!(shards.count(0, open).await, 0);
    let kept = "SELECT COUNT(*) FROM directory_accounts";
    assert_eq!(shards.count(0, kept).await, 2);
    assert!(reserve("After").await.is_err());
    // The name is free again, and the player who tries again gets it.
    shards.register("Before", UNIVERSES[1]).await.access();
}

const ADMIN: UniverseActor = UniverseActor {
    user_id: 7,
    universe_id: Some(1),
};

async fn set_state(database: &Database, id: i64, next: UniverseState) {
    let notice = LocalizedText::new();
    database
        .change_universe(id, UniverseChange::State { next, notice }, ADMIN)
        .await
        .unwrap();
}

/// Maintenance of a universe on one shard is nothing to the other shard.
#[tokio::test(flavor = "multi_thread")]
async fn maintenance_and_closed_registration_are_those_of_the_players_shard() {
    let shards = Shards::open().await;
    let alice = shards.register("Alice", UNIVERSES[0]).await.access();
    let bruno = shards.register("Bruno", UNIVERSES[1]).await.access();
    let second = shards.dbs[1].database();
    set_state(&second, UNIVERSES[1], UniverseState::Maintenance).await;
    for (path, expected) in [
        ("/api/planets", StatusCode::SERVICE_UNAVAILABLE),
        ("/api/research", StatusCode::SERVICE_UNAVAILABLE),
        ("/api/auth/me", StatusCode::OK),
        ("/api/users/me", StatusCode::OK),
        ("/api/privacy/requests", StatusCode::OK),
        ("/api/universe", StatusCode::OK),
    ] {
        let answer = shards.send("GET", path, Some(&bruno), json!({})).await;
        assert_eq!(answer.status, expected, "{path}: {}", answer.body);
        if expected != StatusCode::OK {
            assert_eq!(answer.body["code"], "universe_maintenance", "{path}");
        }
        let other = shards.send("GET", path, Some(&alice), json!({})).await;
        assert_eq!(other.status, StatusCode::OK, "{path}: {}", other.body);
    }
    shards.login("bruno@example.test", PASSWORD).await.access();
    let refused = shards.register("Carla", UNIVERSES[1]).await;
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.body);
    assert_eq!(refused.body["code"], "universe_maintenance");
    let unknown = shards.register("Carla", 77).await;
    assert_eq!(unknown.status, StatusCode::CONFLICT, "{}", unknown.body);
    assert_eq!(unknown.body["code"], "universe_unknown");
    // A refusal leaves the name free.
    shards.register("Carla", UNIVERSES[0]).await.access();
    set_state(&second, UNIVERSES[1], UniverseState::Online).await;
    shards.register("Dario", UNIVERSES[1]).await.access();

    // Without a choice: the first open universe, wherever it is.
    shards.dbs[0]
        .database()
        .change_universe(UNIVERSES[0], UniverseChange::Registration(false), ADMIN)
        .await
        .unwrap();
    let body = platform_testkit::sign_up_body("Elena", "elena@example.test", PASSWORD);
    let elena = shards
        .send_from(rand_ip(), "POST", "/api/auth/register", None, &[], body)
        .await;
    elena.access();
    let there = "SELECT COUNT(*) FROM users WHERE username = 'Elena'";
    assert_eq!(shards.count(1, there).await, 1);
}

/// Incidents are those of the first shard, for everybody (ACT-026).
#[tokio::test(flavor = "multi_thread")]
async fn act_026_players_of_all_shards_and_strangers_read_the_same_incidents() {
    let shards = Shards::open().await;
    for (shard, title) in ["For everybody", "Of nobody"].into_iter().enumerate() {
        shards.dbs[shard]
            .client()
            .await
            .execute(
                "INSERT INTO status_incidents (title) VALUES ($1)",
                &[&title],
            )
            .await
            .unwrap();
    }
    let alice = shards.register("Alice", UNIVERSES[0]).await.access();
    let bruno = shards.register("Bruno", UNIVERSES[1]).await.access();
    for token in [None, Some(alice.as_str()), Some(bruno.as_str())] {
        // Another gateway each time, so that nothing is kept from the last one.
        let app = gateway(&shards.router, &shards.dbs[0]);
        let ip = [198, 51, 100, 1];
        let answer = send_to(app, ip, "GET", "/api/status", token, &[], json!({})).await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        let incidents = answer.body["data"]["incidents"].as_array().unwrap();
        assert_eq!(incidents.len(), 1, "{}", answer.body);
        assert_eq!(incidents[0]["title"], "For everybody");
    }
}

/// A merge moves accounts to another universe of the same shard.
#[tokio::test(flavor = "multi_thread")]
async fn the_directory_follows_a_merge_of_universes() {
    let shards = Shards::open().await;
    let second = shards.dbs[1].database();
    let sql = shards.dbs[1].client().await;
    let source: i64 = sql
        .query_one(
            "INSERT INTO universes (name, speed, registration_open, state)
             VALUES ('Small', 1, TRUE, 'online') RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let mover = shards.register("Mia", source).await;
    shards.register("Bruno", UNIVERSES[1]).await.access();
    // The same number on the first shard must stay where it is.
    shards.register("Alice", UNIVERSES[0]).await.access();
    maintain(&shards.router).await;

    for id in [source, UNIVERSES[1]] {
        set_state(&second, id, UniverseState::Maintenance).await;
    }
    let plan = second
        .plan_universe_merge(source, UNIVERSES[1])
        .await
        .unwrap();
    second
        .merge_universes(source, UNIVERSES[1], &plan.digest, ADMIN)
        .await
        .unwrap();
    set_state(&second, UNIVERSES[1], UniverseState::Online).await;
    // The old session names the old universe.
    let old = shards
        .send("GET", "/api/planets", Some(&mover.access()), json!({}))
        .await;
    assert_eq!(old.status, StatusCode::UNAUTHORIZED);
    // Signing in works at once, before the directory is up to date.
    shards.login("mia@example.test", PASSWORD).await.access();
    maintain(&shards.router).await;
    let left = "SELECT COUNT(*) FROM directory_sync_queue";
    assert_eq!(shards.count(1, left).await, 0);
    let places = shards.dbs[0]
        .client()
        .await
        .query(
            "SELECT username_normalized, universe_id FROM directory_accounts ORDER BY 1",
            &[],
        )
        .await
        .unwrap();
    let places: Vec<(String, i64)> = places.iter().map(|row| (row.get(0), row.get(1))).collect();
    assert_eq!(
        places,
        [
            ("alice".to_string(), UNIVERSES[0]),
            ("bruno".to_string(), UNIVERSES[1]),
            ("mia".to_string(), UNIVERSES[1]),
        ]
    );
    let login = shards.login("mia@example.test", PASSWORD).await.access();
    let planets = shards
        .send("GET", "/api/planets", Some(&login), json!({}))
        .await;
    assert_eq!(planets.status, StatusCode::OK, "{}", planets.body);
    let taken = shards.register("MIA", UNIVERSES[0]).await;
    assert_eq!(taken.status, StatusCode::CONFLICT);
}

#[tokio::test(flavor = "multi_thread")]
async fn changed_and_removed_accounts_free_their_name_everywhere() {
    let shards = Shards::open().await;
    let user_id = shards.register("Bruno", UNIVERSES[1]).await.user_id();
    shards.register("Alice", UNIVERSES[0]).await.access();
    maintain(&shards.router).await;
    let sql = shards.dbs[1].client().await;
    // As the erasure of an account does.
    sql.batch_execute(&format!(
        "BEGIN;
         SELECT set_config('app.communication_actor_subject_hmac', repeat('0', 64), TRUE),
                set_config('app.communication_change_reason', 'privacy_erasure', TRUE);
         UPDATE users SET username = 'erased-1', email = 'erased-1@erased.invalid'
         WHERE id = {user_id};
         COMMIT;"
    ))
    .await
    .unwrap();
    maintain(&shards.router).await;
    shards.register("Bruno", UNIVERSES[0]).await.access();

    // Without mails, which keep an account from being deleted.
    let ghost = shards.dbs[1]
        .database()
        .register_account_in_universe(account("Ghost"), Some(UNIVERSES[1]))
        .await
        .unwrap();
    let ghost: i32 = ghost.id.parse().unwrap();
    maintain(&shards.router).await;
    let entries = "SELECT COUNT(*) FROM directory_accounts";
    assert_eq!(shards.count(0, entries).await, 4);
    // The first shard has an account with the same number, which stays.
    let same = format!("SELECT COUNT(*) FROM users WHERE id = {ghost}");
    assert_eq!(shards.count(0, &same).await, 1);
    sql.execute("DELETE FROM users WHERE id = $1", &[&ghost])
        .await
        .unwrap();
    maintain(&shards.router).await;
    assert_eq!(shards.count(0, entries).await, 3);
    shards.register("Ghost", UNIVERSES[0]).await.access();
    shards.login("alice@example.test", PASSWORD).await.access();
}

#[tokio::test(flavor = "multi_thread")]
async fn login_says_nothing_about_accounts_and_counts_failures_for_all_shards() {
    let shards = Shards::open().await;
    shards.register("Alice", UNIVERSES[0]).await.access();
    shards.register("Bruno", UNIVERSES[1]).await.access();
    let mut answers = Vec::new();
    for email in ["alice", "bruno", "nobody", "nobody2", "nobody3"] {
        let mut statuses = Vec::new();
        for attempt in 0..6 {
            let answer = shards
                .send_from(
                    [198, 51, 101, attempt * 7 + 1],
                    "POST",
                    "/api/auth/login",
                    None,
                    &[],
                    json!({"email": format!("{email}@example.test"), "password": "WrongHorse1"}),
                )
                .await;
            statuses.push((answer.status, answer.body.to_string()));
        }
        answers.push(statuses);
    }
    for statuses in &answers {
        assert_eq!(*statuses, answers[0], "all answers: {answers:#?}");
    }
    assert_eq!(answers[0][4].0, StatusCode::UNAUTHORIZED);
    assert_eq!(answers[0][5].0, StatusCode::TOO_MANY_REQUESTS);
    // Counted in the directory only, so no shard has a count of its own.
    assert_eq!(
        shards
            .count(1, "SELECT COUNT(*) FROM auth_login_throttles")
            .await,
        0
    );
    assert_eq!(
        shards.login("bruno@example.test", PASSWORD).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn limits_of_a_signed_in_player_do_not_hit_the_same_number_elsewhere() {
    let shards = Shards::open().await;
    let alice = shards.register("Alice", UNIVERSES[0]).await.access();
    let bruno = shards.register("Bruno", UNIVERSES[1]).await.access();
    let step_up = |token: String, password: &'static str| {
        let shards = &shards;
        async move {
            shards
                .send(
                    "POST",
                    "/api/auth/step-up",
                    Some(&token),
                    json!({"password": password}),
                )
                .await
                .status
        }
    };
    for _ in 0..5 {
        step_up(bruno.clone(), "WrongHorse1").await;
    }
    assert_eq!(
        step_up(bruno, PASSWORD).await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(step_up(alice, PASSWORD).await, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn refresh_tokens_and_emailed_links_find_their_shard() {
    let shards = Shards::open().await;
    shards.register("Alice", UNIVERSES[0]).await.access();
    let bruno = shards.register("Bruno", UNIVERSES[1]).await;
    let refresh = |token: String| {
        let shards = &shards;
        async move {
            shards
                .send(
                    "POST",
                    "/api/auth/refresh",
                    None,
                    json!({"refreshToken": token}),
                )
                .await
        }
    };
    let renewed = refresh(bruno.refresh()).await;
    assert_eq!(renewed.user_id(), bruno.user_id());
    let me = shards
        .send("GET", "/api/auth/me", Some(&renewed.access()), json!({}))
        .await;
    assert_eq!(me.body["data"]["username"], "Bruno");
    // A stolen, used token still ends the session.
    assert_eq!(
        refresh(bruno.refresh()).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refresh(renewed.refresh()).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        refresh("x".repeat(43)).await.status,
        StatusCode::UNAUTHORIZED
    );

    let link = |path: &'static str, body: Value| {
        let shards = &shards;
        async move { shards.send("POST", path, None, body).await }
    };
    let forgot = link(
        "/api/auth/password/forgot",
        json!({"email": "bruno@example.test"}),
    )
    .await;
    assert_eq!(forgot.status, StatusCode::ACCEPTED);
    let token = shards.mailed_token(1, "password_reset").await;
    let reset = json!({"token": token, "password": NEW_PASSWORD});
    let answer = link("/api/auth/password/reset", reset.clone()).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let again = link("/api/auth/password/reset", reset).await;
    assert_eq!(again.body["code"], "link_invalid");
    let session = shards
        .login("bruno@example.test", NEW_PASSWORD)
        .await
        .access();

    // An address of the other shard cannot be taken over, a free one can.
    let change = |session: String, email: &'static str| {
        let shards = &shards;
        async move {
            let answer = shards
                .send(
                    "POST",
                    "/api/auth/email/change",
                    Some(&session),
                    json!({"email": email, "password": NEW_PASSWORD}),
                )
                .await;
            assert_eq!(answer.status, StatusCode::ACCEPTED, "{}", answer.body);
            shards.mailed_token(1, "email_change").await
        }
    };
    let token = change(session.clone(), "alice@example.test").await;
    let taken = link("/api/auth/email/confirm", json!({ "token": token })).await;
    assert_eq!(taken.body["code"], "link_invalid", "{}", taken.body);
    let token = change(session, "bruno.new@example.test").await;
    let moved = link("/api/auth/email/confirm", json!({ "token": token })).await;
    assert_eq!(moved.status, StatusCode::OK, "{}", moved.body);
    shards
        .login("bruno.new@example.test", NEW_PASSWORD)
        .await
        .access();
    // The old address can still be taken back, so nobody else gets it.
    let claimed = shards
        .register_as("Claimer", "bruno@example.test", UNIVERSES[0])
        .await;
    assert_eq!(claimed.status, StatusCode::CONFLICT);
    let undo = shards.mailed_token(1, "email_change_undo").await;
    let undone = link("/api/auth/email/undo", json!({ "token": undo })).await;
    assert_eq!(undone.status, StatusCode::OK, "{}", undone.body);
    shards
        .login("bruno@example.test", NEW_PASSWORD)
        .await
        .access();
    shards
        .register_as("Claimer", "bruno.new@example.test", UNIVERSES[0])
        .await
        .access();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_shard_fails_quickly_and_for_its_own_players_only() {
    let shards = Shards::open().await;
    let alice = shards.register("Alice", UNIVERSES[0]).await;
    let bruno = shards.register("Bruno", UNIVERSES[1]).await;
    for (action, back) in [("pause", Some("unpause")), ("stop", None)] {
        docker(action, &shards.dbs[1]);
        let started = Instant::now();
        // More at once than a shard has connections.
        let calls: Vec<_> = (0..60)
            .map(|_| {
                let (app, token) = (shards.app.clone(), bruno.access());
                tokio::spawn(async move {
                    let ip = [198, 51, 100, 1];
                    send_to(app, ip, "GET", "/api/planets", Some(&token), &[], json!({}))
                        .await
                        .status
                })
            })
            .collect();
        for _ in 0..10 {
            let one = Instant::now();
            let answer = shards
                .send("GET", "/api/planets", Some(&alice.access()), json!({}))
                .await;
            assert_eq!(answer.status, StatusCode::OK, "{action}: {}", answer.body);
            assert!(one.elapsed() < Duration::from_secs(2), "{action}");
        }
        for call in calls {
            assert_eq!(call.await.unwrap(), StatusCode::SERVICE_UNAVAILABLE);
        }
        assert!(started.elapsed() < Duration::from_secs(20), "{action}");
        // Known to be stopped by now: no waiting.
        let quick = Instant::now();
        let refused = shards
            .send("GET", "/api/planets", Some(&bruno.access()), json!({}))
            .await;
        assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
        assert!(quick.elapsed() < Duration::from_secs(4));

        // A global board must never publish incomplete ranks. Local boards
        // still work for players on the healthy shard.
        for (uri, status) in [
            ("/api/leaderboard/global", StatusCode::SERVICE_UNAVAILABLE),
            ("/api/leaderboard", StatusCode::OK),
        ] {
            let answer = shards
                .send("GET", uri, Some(&alice.access()), json!({}))
                .await;
            assert_eq!(answer.status, status, "{uri}: {}", answer.body);
        }

        // Sign-in and the rest of the site go on for the first shard.
        shards.login("alice@example.test", PASSWORD).await.access();
        let refresh = shards
            .send(
                "POST",
                "/api/auth/refresh",
                None,
                json!({"refreshToken": alice.refresh()}),
            )
            .await;
        if action == "pause" {
            assert_eq!(refresh.status, StatusCode::OK);
        }
        let ready = shards.send("GET", "/ready", None, json!({})).await;
        assert_eq!(ready.status, StatusCode::OK);
        let list = shards.send("GET", "/api/universe", None, json!({})).await;
        assert_eq!(list.body["data"].as_array().unwrap().len(), 1);
        shards
            .register(&format!("New-{action}"), UNIVERSES[0])
            .await
            .access();
        let refused = shards
            .register(&format!("Late-{action}"), UNIVERSES[1])
            .await;
        assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);

        // The unknown are told the same as the player of the stopped shard, or
        // the same as an unknown address of the other.
        let mut seen = [0, 0];
        for index in 0..12 {
            let ip = [198, 51, 102, index];
            let body = json!({"email": format!("nobody{index}@example.test"),
                              "password": "WrongHorse1"});
            let status = shards
                .send_from(ip, "POST", "/api/auth/login", None, &[], body)
                .await
                .status;
            match status {
                StatusCode::UNAUTHORIZED => seen[0] += 1,
                StatusCode::SERVICE_UNAVAILABLE => seen[1] += 1,
                other => panic!("{other}"),
            }
        }
        assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
        let known = shards.login("bruno@example.test", PASSWORD).await;
        assert_eq!(known.status, StatusCode::SERVICE_UNAVAILABLE);

        // A stopped container is gone, as the testkit starts it.
        if let Some(back) = back {
            docker(back, &shards.dbs[1]);
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let answer = shards
                    .send("GET", "/api/planets", Some(&bruno.access()), json!({}))
                    .await;
                if answer.status == StatusCode::OK {
                    break;
                }
                assert!(Instant::now() < deadline, "the shard did not come back");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn players_go_on_while_the_directory_is_stopped() {
    let directory = second_server().await;
    let shards = Shards::with_directory(
        &directory.connection_url(),
        TestDatabase::create().await,
        TestDatabase::create().await,
    )
    .await;
    let alice = shards.register("Alice", UNIVERSES[0]).await.access();
    let bruno = shards.register("Bruno", UNIVERSES[1]).await.access();
    docker("pause", &directory);
    // Longer than a place is taken for fresh.
    for wait in [0, 16] {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        for token in [&alice, &bruno] {
            let answer = shards
                .send("GET", "/api/planets", Some(token), json!({}))
                .await;
            assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        }
    }
    let login = shards.login("alice@example.test", PASSWORD).await;
    assert_eq!(login.status, StatusCode::SERVICE_UNAVAILABLE);
    let registered = shards.register("Carla", UNIVERSES[0]).await;
    assert_eq!(registered.status, StatusCode::SERVICE_UNAVAILABLE);
    docker("unpause", &directory);
    shards.login("alice@example.test", PASSWORD).await.access();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_single_database_becomes_the_first_of_two_shards() {
    environment();
    let first = TestDatabase::create_empty().await;
    // As it was before there were shards, with players.
    first.migrate_through(132).await;
    first
        .client()
        .await
        .batch_execute(
            "INSERT INTO users (username, email, password_hash)
             SELECT 'Old' || number, 'old' || number || '@example.test', '!test!'
             FROM generate_series(1, 1200) AS number",
        )
        .await
        .unwrap();
    first.migrate().await;

    // The check that the service makes at its start, with nothing set but what
    // was set before.
    let turn = turn().await;
    std::env::set_var("DATABASE_URL", first.connection_url());
    validate_runtime_configuration().await.unwrap();
    // A second shard needs a directory. One that does not answer yet does not
    // keep the first from serving.
    std::env::set_var(
        "SHARD_DATABASES",
        "shard-2=postgres://u:secret@127.0.0.1:1/x",
    );
    let refused = validate_runtime_configuration().await.unwrap_err();
    std::env::set_var("DIRECTORY_DATABASE_URL", first.connection_url());
    let accepted = validate_runtime_configuration().await;
    for name in ["SHARD_DATABASES", "DIRECTORY_DATABASE_URL", "DATABASE_URL"] {
        std::env::remove_var(name);
    }
    accepted.unwrap();
    assert!(
        refused.contains("DIRECTORY_DATABASE_URL is required"),
        "{refused}"
    );
    assert!(!refused.contains("secret"), "{refused}");

    let single = AccountRepository::from_environment(Some(first.database()));
    assert!(single.several_shards().is_none() && single.is_first_shard());
    single.ready().await.unwrap();
    let app = build_router_with_dependencies("single", Some(first.database()), single);
    let second = TestDatabase::create().await;
    let router = ShardRouter::connect(
        Some(&first.connection_url()),
        &[
            connection("shard-1", &first),
            connection("shard-2", &second),
        ],
        KEY.to_vec(),
    )
    .unwrap();
    router.start().await.unwrap();
    let shards = Shards {
        counter: RequestCounter::default(),
        app,
        router: router.clone(),
        dbs: [first, second],
        _turn: turn,
    };
    shards.register("Single", UNIVERSES[0]).await.access();

    // Not before every account is known.
    let several = Shards {
        app: gateway(&router, &shards.dbs[0]),
        ..shards
    };
    let early = several.register("Old7", UNIVERSES[1]).await;
    assert_eq!(early.status, StatusCode::SERVICE_UNAVAILABLE);
    // A round of maintenance waits for another instance that is at it, instead of
    // leaving accounts out.
    let elsewhere = several.dbs[0].client().await;
    elsewhere
        .batch_execute(
            "BEGIN; SELECT pg_advisory_xact_lock(
                hashtextextended('universus:directory-sync:shard-1', 0))",
        )
        .await
        .unwrap();
    tokio::join!(maintain(&router), async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        elsewhere.batch_execute("COMMIT").await.unwrap();
    });
    for name in ["old7", "OLD1200", "single"] {
        let refused = several
            .register_as(name, &format!("new-{name}@example.test"), UNIVERSES[1])
            .await;
        assert_eq!(refused.status, StatusCode::CONFLICT, "{name}");
    }
    several.register("Fresh", UNIVERSES[1]).await.access();
    several
        .login("single@example.test", PASSWORD)
        .await
        .access();
    let left = "SELECT COUNT(*) FROM directory_sync_queue";
    maintain(&router).await;
    assert_eq!(several.count(0, left).await, 0);
}

/// An instance with the old key enters accounts for up to half a minute and holds
/// the key meanwhile. One that starts with a new key waits for it.
#[tokio::test]
async fn a_start_with_another_key_waits_for_a_running_round() {
    environment();
    let db = TestDatabase::create().await;
    let start = |key: [u8; 32]| {
        let url = db.connection_url();
        let shard = connection("shard-1", &db);
        async move {
            ShardRouter::connect(Some(&url), &[shard], key.to_vec())
                .unwrap()
                .start()
                .await
        }
    };
    start(KEY).await.unwrap();
    let round = db.client().await;
    round
        .batch_execute("BEGIN; SELECT 1 FROM directory_identity FOR SHARE")
        .await
        .unwrap();
    // Longer than a question to the directory may take.
    let (started, _) = tokio::join!(start([8; 32]), async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        round.batch_execute("COMMIT").await.unwrap();
    });
    started.unwrap();
}

#[tokio::test]
async fn databases_that_do_not_fit_the_settings_are_refused() {
    environment();
    let (first, second) = (TestDatabase::create().await, TestDatabase::create().await);
    let connect = |directory: &TestDatabase, names: [(&str, &TestDatabase); 2]| {
        ShardRouter::connect(
            Some(&directory.connection_url()),
            &names.map(|(name, db)| connection(name, db)),
            KEY.to_vec(),
        )
        .unwrap()
    };
    let right = [("shard-1", &first), ("shard-2", &second)];
    let router = connect(&first, right);
    router.start().await.unwrap();
    // Universes made later get ids of their shard.
    let id: i64 = second
        .client()
        .await
        .query_one(
            "INSERT INTO universes (name, speed) VALUES ('Later', 1) RETURNING id",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(id, 1_000_002);
    assert_eq!(
        router
            .shard_of_universe(id)
            .await
            .unwrap()
            .map(|shard| shard.shard_id().to_string()),
        Some("shard-2".to_string())
    );

    let refused = |result: Result<(), DirectoryError>| match result {
        Err(DirectoryError::Refused(message)) => message,
        other => panic!("{other:?}"),
    };
    let swapped = connect(&second, [("shard-1", &second), ("shard-2", &first)]);
    refused(swapped.start().await);
    // Another directory would hand out names a second time.
    let third = TestDatabase::create().await;
    refused(
        connect(&third, [("shard-1", &third), ("shard-2", &second)])
            .start()
            .await,
    );

    // A used universe whose id is taken is not renumbered.
    let used = TestDatabase::create().await;
    used.database()
        .register_account_with_starting_state(account("Settler"))
        .await
        .unwrap();
    let message = refused(
        connect(&first, [("shard-1", &first), ("shard-3", &used)])
            .start()
            .await,
    );
    assert!(message.contains("in use"), "{message}");
    assert_eq!(
        count(&used, "SELECT COUNT(*) FROM universes WHERE id = 1").await,
        1
    );
}

/// What the services other than the gateway may do in their database suffices.
#[tokio::test]
async fn shards_work_without_the_right_to_create_tables() {
    environment();
    let dbs = [TestDatabase::create().await, TestDatabase::create().await];
    let mut connections = Vec::new();
    for (index, db) in dbs.iter().enumerate() {
        let role = format!("shard_{}", &db.name()[db.name().len().saturating_sub(40)..]);
        db.client()
            .await
            .batch_execute(&format!(
                "CREATE ROLE \"{role}\" LOGIN PASSWORD 'service';
                 REVOKE CREATE ON SCHEMA public FROM PUBLIC;
                 GRANT USAGE ON SCHEMA public TO \"{role}\";
                 GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA public TO \"{role}\";
                 GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA public TO \"{role}\";"
            ))
            .await
            .unwrap();
        let url = db.connection_url();
        let (_, address) = url.rsplit_once('@').unwrap();
        connections.push(ShardConnection {
            shard_id: format!("shard-{}", index + 1),
            database_url: format!("postgres://{role}:service@{address}"),
        });
    }
    let router = ShardRouter::connect(
        Some(&connections[0].database_url),
        &connections,
        KEY.to_vec(),
    )
    .unwrap();
    router.start().await.unwrap();
    maintain(&router).await;
    let reservation = router
        .reserve_account("Somebody", "somebody@example.test", UNIVERSES[1])
        .await
        .unwrap();
    router.release_account(&reservation).await.unwrap();
    let place: Arc<Shard> = router
        .shard_of_universe(UNIVERSES[1])
        .await
        .unwrap()
        .unwrap();
    assert_eq!(place.shard_id(), "shard-2");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn global_leaderboard_merges_shards_with_identical_player_numbers() {
    let shards = Shards::open().await;
    let alice = shards.register("Alice", UNIVERSES[0]).await;
    let bruno = shards.register("Bruno", UNIVERSES[1]).await;
    assert_eq!(alice.user_id(), bruno.user_id());
    for (db, id) in shards.dbs.iter().zip(UNIVERSES) {
        db.client()
            .await
            .batch_execute(&format!(
                "INSERT INTO player_scores (user_id, total_score) SELECT id, 1 FROM users
             ON CONFLICT (user_id) DO UPDATE SET total_score = 1;
             UPDATE player_scores SET total_reached_at = '2026-01-01' WHERE user_id = {};
             INSERT INTO users (username,email,password_hash,universe_id)
             SELECT 'pilot_' || n, n || '@example.test', 'x', {id}
             FROM generate_series(1,130) n WHERE {id} > 1;
             INSERT INTO player_scores (user_id, total_score)
             SELECT id, 50 FROM users WHERE username LIKE 'pilot_%'
             ON CONFLICT (user_id) DO UPDATE SET total_score = 50;",
                alice.user_id()
            ))
            .await
            .unwrap();
    }
    for (user, rank) in [(alice, 131), (bruno, 132)] {
        let answer = shards
            .send(
                "GET",
                "/api/leaderboard/global?page=own",
                Some(&user.access()),
                json!({}),
            )
            .await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
        let board = &answer.body["data"];
        assert_eq!(board["total"], 132);
        assert_eq!(board["page"], 3);
        assert_eq!(board["ownRank"], rank);
        assert_eq!(board["entries"][30]["name"], "Alice");
        assert_eq!(board["entries"][31]["name"], "Bruno");
    }
}
