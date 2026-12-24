//! Request limits over HTTP (SEC-007 to SEC-010) and the tokens for the MCP
//! server.

#[path = "support/signed_in.rs"]
mod signed_in;

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::providers::SignInProviders;
use app_api_gateway::rate_limit::RateLimits;
use app_api_gateway::routes::build_router_with_limits;
use axum::http::StatusCode;
use platform_db::McpServerKind;
use platform_policy::RateLimiter;
use platform_testkit::{TestCache, TestDatabase};
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tokio_postgres::Client;

/// A process of the real program.
struct Gateway {
    process: Child,
    url: String,
}

impl Gateway {
    async fn start(db: &TestDatabase, cache: &TestCache) -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut gateway = Self {
            process: Command::new(env!("CARGO_BIN_EXE_app-api-gateway"))
                .env("DATABASE_URL", db.connection_url())
                .env("CACHE_URL", cache.url())
                .env("PORT", port.to_string())
                .env("APP_ENV", "test")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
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

    async fn launch(&self, actor: &Actor, order: &Value) -> (u16, Option<u64>) {
        let response = reqwest::Client::new()
            .post(format!("{}/api/fleet/send", self.url))
            .bearer_auth(&actor.token)
            .json(order)
            .send()
            .await
            .unwrap();
        let wait = response
            .headers()
            .get("retry-after")
            .map(|wait| wait.to_str().unwrap().parse().unwrap());
        (response.status().as_u16(), wait)
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

struct Player {
    actor: Actor,
    planet: i32,
}

/// Players in neighbouring positions with plenty of ships.
async fn players(db: &TestDatabase, client: &Client, count: i32) -> Vec<Player> {
    let mut players = Vec::new();
    for number in 0..count {
        let actor = sign_in(db, &format!("Player{number}"), "player").await;
        let planet = client
            .query_one(
                "UPDATE planets SET galaxy = 3, system = 77, position = $2, metal = 100000,
                        crystal = 100000, deuterium = 10000000, small_cargo = 500,
                        espionage_probe = 500, last_resource_update = clock_timestamp()
                 WHERE user_id = $1 RETURNING id",
                &[&actor.id, &(5 + number)],
            )
            .await
            .unwrap()
            .get(0);
        players.push(Player { actor, planet });
    }
    client
        .batch_execute(
            "INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 60;",
        )
        .await
        .unwrap();
    players
}

fn order(player: &Player, command: &str, mission: &str, ship: &str, position: i32) -> Value {
    json!({
        "commandId": command,
        "mission": mission,
        "originPlanetId": player.planet.to_string(),
        "targetKind": "planet",
        "targetGalaxy": 3,
        "targetSystem": 77,
        "targetPosition": position,
        "ships": [{"shipType": ship, "count": 1}]
    })
}

fn transport(player: &Player, command: &str, position: i32) -> Value {
    order(player, command, "transport", "smallCargo", position)
}

async fn set(client: &Client, key: &str, value: &str) {
    let changed = client
        .execute(
            "UPDATE config_parameters SET current_value = $2 WHERE parameter_key = $1",
            &[&key, &value],
        )
        .await
        .unwrap();
    assert_eq!(changed, 1, "{key}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_processes_share_thirty_launches_an_hour() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let cache = TestCache::start();
    let players = players(&db, &client, 2).await;
    set(&client, "fleet.max_active_per_planet", "100").await;
    let gateways = [
        Gateway::start(&db, &cache).await,
        Gateway::start(&db, &cache).await,
    ];
    for number in 0..30 {
        let order = transport(&players[0], &format!("a-{number}"), 6);
        let (status, _) = gateways[number % 2].launch(&players[0].actor, &order).await;
        assert_eq!(status, 200, "launch {number}");
    }
    let one_more = transport(&players[0], "a-30", 6);
    for gateway in &gateways {
        let (status, wait) = gateway.launch(&players[0].actor, &one_more).await;
        assert_eq!(status, 429);
        assert!((3_000..=3_600).contains(&wait.unwrap()), "{wait:?}");
        // The answer to a launch of before can still be asked for.
        let (status, _) = gateway
            .launch(&players[0].actor, &transport(&players[0], "a-3", 6))
            .await;
        assert_eq!(status, 200);
        // The other player is not affected.
        let own = transport(&players[1], &gateway.url[17..], 5);
        assert_eq!(gateway.launch(&players[1].actor, &own).await.0, 200);
    }
    // Nor does a new process begin with a new count.
    let third = Gateway::start(&db, &cache).await;
    assert_eq!(third.launch(&players[0].actor, &one_more).await.0, 429);
    let launched: i64 = client
        .query_one(
            "SELECT COUNT(*) FROM fleets WHERE user_id = $1",
            &[&players[0].actor.id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(launched, 30);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_launches_that_happened_count() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let players = players(&db, &client, 2).await;
    set(&client, "fleet.launches_per_hour", "6").await;
    // Nothing answers at this address: the limits must hold without the cache.
    let app = build_router_with_limits(
        "app-api-gateway",
        Some(db.database()),
        AccountRepository::from_environment(Some(db.database())),
        SignInProviders::none(),
        RateLimits::new(RateLimiter::with_redis("redis://127.0.0.1:1").unwrap()),
    );
    let send = |player: &Player, order: Value| {
        let (app, actor) = (app.clone(), player.actor.clone());
        async move { call(&app, "POST", "/api/fleet/send", &actor, Some(order)).await }
    };
    let probe = |command: &str| order(&players[0], command, "espionage", "espionageProbe", 6);
    for number in 0..5 {
        let (status, body) = send(&players[0], probe(&format!("spy-{number}"))).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    // The sixth probe within a minute, as often as somebody likes to try.
    for _ in 0..4 {
        let (status, body) = send(&players[0], probe("spy-5")).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
        assert!(body["retryAfterSeconds"].as_i64().unwrap() <= 61);
    }
    let (status, _) = send(
        &players[1],
        order(&players[1], "spy", "espionage", "espionageProbe", 5),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Neither do refusals, repetitions and failures of the service.
    for _ in 0..4 {
        let (status, _) = send(&players[0], transport(&players[0], "nowhere", 14)).await;
        assert!(status.is_client_error(), "{status}");
        let (status, body) = send(&players[0], probe("spy-1")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["data"]["idempotentReplay"], true);
    }
    client
        .batch_execute("ALTER TABLE fleets RENAME TO fleets_away")
        .await
        .unwrap();
    for _ in 0..4 {
        let (status, _) = send(&players[0], transport(&players[0], "sixth", 6)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
    client
        .batch_execute("ALTER TABLE fleets_away RENAME TO fleets")
        .await
        .unwrap();
    let (status, body) = send(&players[0], transport(&players[0], "sixth", 6)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = send(&players[0], transport(&players[0], "seventh", 6)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["code"], "rate_limited");
}

#[tokio::test]
async fn refused_messages_count_and_a_repeated_one_does_not() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    set(&client, "messages.per_minute", "4").await;
    let send = |actor: &Actor, command: &str, to: &str| {
        let letter = json!({"commandId": command, "to": to, "subject": "a", "body": "b"});
        let (app, actor) = (app.clone(), actor.clone());
        async move {
            call(&app, "POST", "/api/messages/send", &actor, Some(letter))
                .await
                .0
        }
    };
    assert_eq!(send(&anna, "k0", "Ben").await, StatusCode::OK);
    for _ in 0..5 {
        assert_eq!(send(&anna, "k0", "Ben").await, StatusCode::OK);
    }
    // Trying names out is what the limit is for.
    for number in 0..3 {
        let name = format!("Nobody{number}");
        assert_eq!(send(&anna, &name, &name).await, StatusCode::NOT_FOUND);
    }
    assert_eq!(
        send(&anna, "k1", "Ben").await,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(send(&anna, "k0", "Ben").await, StatusCode::OK);
    assert_eq!(send(&ben, "k1", "Anna").await, StatusCode::OK);
}

#[tokio::test]
async fn requests_and_sign_ins_are_limited_and_health_is_not() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    set(&client, "limits.requests_per_minute", "60").await;
    set(&client, "limits.sign_in_requests_per_minute", "5").await;
    for number in 0..60 {
        let (status, _) = call(&app, "GET", "/api/planets", &anna, None).await;
        assert_eq!(status, StatusCode::OK, "{number}");
    }
    let (status, _) = call(&app, "GET", "/api/planets", &anna, None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let (status, _) = call(&app, "GET", "/api/planets", &ben, None).await;
    assert_eq!(status, StatusCode::OK);

    let login = json!({"email": "nobody@example.com", "password": "wrong-password-1"});
    let mut last = StatusCode::OK;
    for _ in 0..6 {
        last = call(&app, "POST", "/api/auth/login", &anna, Some(login.clone()))
            .await
            .0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    for _ in 0..100 {
        assert_eq!(
            call(&app, "GET", "/health", &anna, None).await.0,
            StatusCode::OK
        );
    }
}

#[tokio::test]
async fn sec_009_looking_at_prices_uses_up_no_changes() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let planet: i32 = client
        .query_one("SELECT id FROM planets WHERE user_id = $1", &[&anna.id])
        .await
        .unwrap()
        .get(0);
    set(&client, "limits.changes_per_minute", "10").await;
    let cost = json!({"targetLevel": 1});
    let ships = json!({"ships": [{"shipType": "smallCargo", "count": 1}]});
    for number in 0..15 {
        for (path, body) in [
            ("/api/research/energyTechnology/cost".to_string(), &cost),
            (format!("/api/shipyard/{planet}/build-preview"), &ships),
        ] {
            let (status, body) = call(&app, "POST", &path, &anna, Some(body.clone())).await;
            assert_ne!(
                status,
                StatusCode::TOO_MANY_REQUESTS,
                "{number} {path} {body}"
            );
        }
    }
    // All ten changes are still there, and no more.
    let rename = format!("/api/planets/{planet}/rename");
    for number in 0..11 {
        let name = json!({"name": format!("World {number}")});
        let (status, body) = call(&app, "POST", &rename, &anna, Some(name)).await;
        let refused = status == StatusCode::TOO_MANY_REQUESTS;
        assert_eq!(refused, number == 10, "{number} {status} {body}");
    }
}

#[tokio::test]
async fn a_body_has_at_most_one_mebibyte() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let body = |length: usize| Some(json!({ "galaxy": 1, "ignored": "x".repeat(length) }));
    let (status, _) = call(&app, "POST", "/api/debris/search", &anna, body(1_000_000)).await;
    assert_eq!(status, StatusCode::OK);
    // One that hides how long it is.
    let (status, _) = call(&app, "POST", "/api/debris/search", &anna, body(1_100_000)).await;
    assert!(status.is_client_error(), "{status}");
    let request = axum::http::Request::post("/api/debris/search")
        .header("authorization", format!("Bearer {}", anna.token))
        .header("content-type", "application/json")
        .header("content-length", "1100000")
        .body(axum::body::Body::from("x".repeat(1_100_000)))
        .unwrap();
    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn a_player_makes_and_ends_tokens_for_the_mcp_server() {
    let db = TestDatabase::create().await;
    let (database, client) = (db.database(), db.client().await);
    let app = router(&db);
    let anna = sign_in(&db, "Anna", "player").await;
    let ben = sign_in(&db, "Ben", "player").await;
    const TOKENS: &str = "/api/mcp/tokens";
    let wanted = json!({"name": "Laptop", "scopes": ["empire:read", "fleet:read"]});

    let (status, page) = call(&app, "GET", TOKENS, &anna, None).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["data"]["defaultDays"], 30);
    assert_eq!(page["data"]["maxDays"], 365);
    assert!(page["data"]["scopes"].as_array().unwrap().len() > 3);

    // Not from a session that has been open for a while.
    client
        .execute(
            "UPDATE auth_sessions SET authenticated_at = now() - interval '1 hour'",
            &[],
        )
        .await
        .unwrap();
    let (status, refused) = call(&app, "POST", TOKENS, &anna, Some(wanted.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    client
        .execute("UPDATE auth_sessions SET authenticated_at = now()", &[])
        .await
        .unwrap();
    for wrong in [
        json!({"name": "", "scopes": ["empire:read"]}),
        json!({"name": "a", "scopes": []}),
        json!({"name": "a", "scopes": ["players:read"]}),
        json!({"name": "a", "scopes": ["empire:read"], "days": 1000}),
        json!({"name": "a", "scopes": ["empire:read"], "userId": ben.id}),
    ] {
        let (status, answer) = call(&app, "POST", TOKENS, &anna, Some(wrong)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    }
    let (status, made) = call(&app, "POST", TOKENS, &anna, Some(wanted)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let secret = made["data"]["secret"].as_str().unwrap();
    let id = made["data"]["token"]["id"].as_i64().unwrap();
    let live = || async {
        database
            .live_mcp_token(McpServerKind::Player, secret)
            .await
            .unwrap()
            .map(|caller| caller.user_id)
    };
    assert_eq!(live().await, Some(anna.id));

    let (_, page) = call(&app, "GET", TOKENS, &anna, None).await;
    assert_eq!(page["data"]["tokens"][0]["usable"], true);
    assert!(!page.to_string().contains(&secret[6..]));
    // It is no token for the site.
    let stolen = Actor {
        id: anna.id,
        token: secret.to_string(),
    };
    let (status, _) = call(&app, "GET", TOKENS, &stolen, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let one = format!("{TOKENS}/{id}");
    let (status, _) = call(&app, "DELETE", &one, &ben, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(&app, "DELETE", &one, &anna, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(live().await, None);
}
