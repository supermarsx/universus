//! A universe moves to another database server while its players and others
//! play (SHD-016 to SHD-018). The real sharding program moves it. Everything a
//! player holds from before goes on working: password, session, refresh token,
//! emailed links, a token for apps, an open payment and the live connection.

mod support;

#[path = "../../app-mcp-gateway/tests/support/mod.rs"]
mod mcp;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use adapter_provider_payments::fake::{FakeStripe, SignedWebhook};
use adapter_provider_payments::Gateways;
use app_api_gateway::accounts::{AccountRepository, IdentityKeys};
use app_api_gateway::routes::build_router_with_dependencies;
use app_realtime_gateway::build_gateway;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::{Extension, Router};
use futures_util::StreamExt;
use platform_auth::{ACCESS_TOKEN_HEADER, REFRESH_TOKEN_HEADER};
use platform_db::{UniverseActor, UniverseCreateInput};
use platform_messages::unsubscribe_token;
use serde_json::{json, Value};
use support::{free_port, Shards};
use tokio_tungstenite::tungstenite::{client::IntoClientRequest, Message};
use tower::ServiceExt;

const PASSWORD: &str = "CorrectHorse1";
const NEW_PASSWORD: &str = "AnotherHorse2";
const SECRET: &str = "whsec_current";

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

async fn send(app: &Router, method: &str, path: &str, token: Option<&str>, body: Value) -> Answer {
    ask(app.clone(), method, path, token, body).await
}

/// Owns the router, so that another task can run it.
async fn ask(app: Router, method: &str, path: &str, token: Option<&str>, body: Value) -> Answer {
    let ((status, headers), body) = platform_testkit::solving_challenges(body, move |body| {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let mut request = request.body(Body::from(body.to_string())).unwrap();
        let address = SocketAddr::from(([198, 51, 100, 1], 40_000));
        request.extensions_mut().insert(ConnectInfo(address));
        let app = app.clone();
        async move {
            let response = app.oneshot(request).await.unwrap();
            let head = (response.status(), response.headers().clone());
            let bytes = hyper::body::to_bytes(response.into_body()).await.unwrap();
            (head, serde_json::from_slice(&bytes).unwrap_or_default())
        }
    })
    .await;
    Answer {
        status,
        headers,
        body,
    }
}

async fn register(app: &Router, name: &str, universe_id: i64) -> Answer {
    let email = format!("{name}@example.test");
    let mut body = platform_testkit::sign_up_body(name, &email, PASSWORD);
    body["universeId"] = json!(universe_id);
    let answer = send(app, "POST", "/api/auth/register", None, body).await;
    answer.token(ACCESS_TOKEN_HEADER);
    answer
}

async fn login(app: &Router, name: &str, password: &str) -> Answer {
    let form = json!({"email": format!("{name}@example.test"), "password": password});
    send(app, "POST", "/api/auth/login", None, form).await
}

async fn balance(app: &Router, token: &str) -> i64 {
    let shop = send(app, "GET", "/api/shop", Some(token), json!({})).await;
    assert_eq!(shop.status, StatusCode::OK, "{}", shop.body);
    shop.body["data"]["balance"].as_i64().unwrap()
}

async fn deliver(app: &Router, webhook: &SignedWebhook) -> StatusCode {
    let mut request = Request::post("/api/webhooks/payments/stripe");
    for (name, value) in webhook.request().headers {
        request = request.header(name, value);
    }
    let body = Body::from(webhook.request().body.to_vec());
    let request = request.body(body).unwrap();
    app.clone().oneshot(request).await.unwrap().status()
}

/// Writes letters without a pause, each until it has arrived, as an app does
/// that repeats a request with its number.
struct Writer {
    task: tokio::task::JoinHandle<Written>,
    stop: Arc<AtomicBool>,
}

#[derive(Debug, Default)]
struct Written {
    letters: i64,
    longest: Duration,
    /// Refused because of the maintenance, first and last time.
    closed: Option<(Instant, Instant)>,
}

impl Writer {
    fn start(app: &Router, token: String, to: &'static str) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (app, stopping) = (app.clone(), stop.clone());
        let task = tokio::spawn(async move {
            let mut written = Written::default();
            while !stopping.load(Ordering::SeqCst) {
                let letter = json!({"commandId": format!("letter-{}", written.letters), "to": to,
                                    "subject": "Hi", "body": format!("{}", written.letters)});
                let start = Instant::now();
                let sent = ask(
                    app.clone(),
                    "POST",
                    "/api/messages/send",
                    Some(&token),
                    letter,
                )
                .await;
                written.longest = written.longest.max(start.elapsed());
                match sent.status {
                    StatusCode::OK => written.letters += 1,
                    StatusCode::SERVICE_UNAVAILABLE => {
                        assert_eq!(sent.body["code"], "universe_maintenance", "{}", sent.body);
                        let now = Instant::now();
                        written.closed =
                            Some((written.closed.map_or(now, |(first, _)| first), now));
                    }
                    other => panic!("{other}: {}", sent.body),
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            written
        });
        Self { task, stop }
    }

    async fn end(self) -> Written {
        self.stop.store(true, Ordering::SeqCst);
        self.task.await.unwrap()
    }
}

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn open_socket(address: SocketAddr, token: &str) -> Socket {
    let mut request = format!("ws://{address}/ws").into_client_request().unwrap();
    let bearer = format!("Bearer {token}").parse().unwrap();
    request.headers_mut().insert("authorization", bearer);
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    let ready = socket.next().await.unwrap().unwrap().into_text().unwrap();
    assert!(ready.contains("\"ready\""), "{ready}");
    socket
}

/// Waits for text in a frame, or for the end of the connection.
async fn heard(socket: &mut Socket, wanted: &str, limit: Duration) -> Result<bool, u16> {
    let listening = async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Text(text))) if text.contains(wanted) => return Ok(true),
                Some(Ok(Message::Close(frame))) => {
                    return Err(frame.map_or(0, |frame| u16::from(frame.code)))
                }
                Some(Ok(_)) => {}
                Some(Err(_)) | None => return Err(0),
            }
        }
    };
    tokio::time::timeout(limit, listening)
        .await
        .unwrap_or(Ok(false))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn everything_a_player_holds_follows_the_universe() {
    for (name, value) in [
        ("UNIVERSUS_ENV", "test"),
        ("JWT_SECRET", "integration-only-jwt-secret"),
        ("AUTH_ALLOW_LEGACY_HS256", "true"),
    ] {
        std::env::set_var(name, value);
    }
    let shards = Shards::open().await;
    let worker = shards.worker(free_port());
    let client = shards.dbs[0].client().await;
    client
        .batch_execute(
            "UPDATE config_parameters SET max_value = 100000, current_value = '100000'
             WHERE parameter_key IN ('messages.per_minute', 'limits.requests_per_minute',
                                     'limits.changes_per_minute')",
        )
        .await
        .unwrap();
    let universe = shards.dbs[0]
        .database()
        .create_universe(
            UniverseCreateInput {
                name: "Wanderer".to_string(),
                speed: 1,
                registration_open: true,
                seed: Some(42),
            },
            UniverseActor {
                user_id: 7,
                universe_id: Some(1),
            },
        )
        .await
        .unwrap()
        .id;
    client
        .execute(
            "UPDATE universes SET state = 'online', maintenance_started_at = NULL WHERE id = $1",
            &[&universe],
        )
        .await
        .unwrap();
    for shard in shards.keeper.shards() {
        shards.keeper.maintain_shard(shard).await.unwrap();
    }

    let fake = FakeStripe::run().await;
    let settings = fake.settings();
    let find = |name: &str| {
        let found = settings.iter().find(|(key, _)| *key == name);
        Ok(found.map(|(_, value)| value.clone()))
    };
    let accounts = AccountRepository::sharded(shards.keeper.clone());
    let app = build_router_with_dependencies(
        "moved-during-play",
        Some(shards.dbs[0].database()),
        accounts.clone(),
    )
    .layer(Extension(Arc::new(Gateways::from_settings(find, "test"))));
    let live = build_gateway(shards.keeper.clone(), None).await.unwrap();
    let live = axum::Server::bind(&([127, 0, 0, 1], 0).into()).serve(live.into_make_service());
    let live_address = live.local_addr();
    tokio::spawn(live);
    let tools = mcp::Servers::start(shards.dbs[0].database(), accounts).await;

    // What the player has before the move.
    let mover = register(&app, "Mover", universe).await;
    register(&app, "Friend", universe).await;
    let stayer = register(&app, "Stayer", 1).await;
    register(&app, "Neighbour", 1).await;
    client
        .batch_execute("UPDATE users SET email_verified = TRUE")
        .await
        .unwrap();
    let id: i32 = mover.body["data"]["user"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let session = mover.token(ACCESS_TOKEN_HEADER);
    let app_token = mcp::player_token(&shards.dbs[0].database(), id, universe).await;
    let start = balance(&app, &session).await;
    let order = json!({
        "commandId": "command-1", "pack": "dm-500", "currency": "USD", "provider": "stripe",
        "country": "PT", "acceptTerms": true, "acceptImmediateDelivery": true,
        "confirmAge": true, "locale": "pt-PT",
    });
    let order = send(&app, "POST", "/api/payments/orders", Some(&session), order).await;
    assert_eq!(order.status, StatusCode::OK, "{}", order.body);
    let forgot = json!({"email": "Mover@example.test"});
    let forgot = send(&app, "POST", "/api/auth/password/forgot", None, forgot).await;
    assert_eq!(forgot.status, StatusCode::ACCEPTED);
    let keys = IdentityKeys::from_environment().unwrap().action_tokens;
    let event: String = client
        .query_one(
            "SELECT event_id FROM auth_action_tokens WHERE purpose = 'password_reset'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let reset = keys.token("password_reset", &event).to_string();
    let mail: i64 = client
        .query_one(
            "INSERT INTO communication_outbox (universe_id, user_id, channel, category,
                                               template_key, payload_identity, idempotency_key)
             VALUES ($1, $2, 'email', 'gameplay_digest', 'notice', 'game_event:1', 'notice.1')
             RETURNING id",
            &[&universe, &id],
        )
        .await
        .unwrap()
        .get(0);
    client
        .execute(
            "INSERT INTO privacy_communication_preferences
                (universe_id, user_id, channel, category, enabled)
             VALUES ($1, $2, 'email', 'gameplay_digest', TRUE)
             ON CONFLICT (universe_id, user_id, channel, category) DO UPDATE SET enabled = TRUE",
            &[&universe, &id],
        )
        .await
        .unwrap();
    let unsubscribe = format!(
        "/api/communications/unsubscribe?token={}",
        unsubscribe_token(&keys, "shard-1", mail)
    );
    let mut socket = open_socket(live_address, &session).await;

    // Both universes play, and staff order the move.
    let moving = Writer::start(&app, session.clone(), "Friend");
    let staying = Writer::start(&app, stayer.token(ACCESS_TOKEN_HEADER), "Neighbour");
    tokio::time::sleep(Duration::from_secs(1)).await;
    client
        .execute(
            "INSERT INTO shard_moves (universe_id, source_shard_id, target_shard_id)
             VALUES ($1, 'shard-1', 'shard-2')",
            &[&universe],
        )
        .await
        .unwrap();
    // The payment is made while the universe is away. The provider repeats the
    // notice until it is taken.
    let state = format!("SELECT state FROM universes WHERE id = {universe}");
    shards
        .until(0, Duration::from_secs(120), &state, "maintenance")
        .await;
    // The program is killed there, and another one finishes the move.
    drop(worker);
    let _worker = shards.worker(free_port());
    fake.finish("cs_test_1", "paid", "succeeded");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let now = i64::try_from(now.as_secs()).unwrap();
    let notice = fake.session_event("checkout.session.completed", "cs_test_1", SECRET, now);
    let taken_at_once = deliver(&app, &notice).await;
    let closed = heard(&mut socket, "\u{0}", Duration::from_secs(90)).await;
    assert_eq!(
        closed,
        Err(1013),
        "the live connection ends with: try again"
    );
    let phase = "SELECT phase FROM shard_moves";
    shards
        .until(0, Duration::from_secs(120), phase, "done")
        .await;
    while deliver(&app, &notice).await != StatusCode::OK {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    let (moving, staying) = (moving.end().await, staying.end().await);
    println!("notice during the move: {taken_at_once}; moving: {moving:?}; staying: {staying:?}");
    let (first, last) = moving.closed.expect("the universe was closed for a while");
    println!("closed for {:?}", last - first);
    assert!(staying.closed.is_none(), "{staying:?}");
    assert!(staying.longest < Duration::from_secs(1), "{staying:?}");
    let left = format!("SELECT COUNT(*)::TEXT FROM users WHERE universe_id = {universe}");
    assert_eq!(shards.text(0, &left).await.as_deref(), Some("0"));
    assert_eq!(shards.text(1, &left).await.as_deref(), Some("2"));

    // The same session, and every letter that was confirmed, once.
    let friend = login(&app, "Friend", PASSWORD).await;
    let letters = format!(
        "SELECT COUNT(*) || ' ' || COUNT(DISTINCT content) FROM messages WHERE from_user_id = {id}"
    );
    let expected = format!("{0} {0}", moving.letters);
    assert_eq!(shards.text(1, &letters).await, Some(expected));
    let me = send(&app, "GET", "/api/auth/me", Some(&session), json!({})).await;
    assert_eq!(me.body["data"]["username"], "Mover", "{}", me.body);
    assert_eq!(balance(&app, &session).await, start + 500);
    let refresh = json!({"refreshToken": mover.token(REFRESH_TOKEN_HEADER)});
    let renewed = send(&app, "POST", "/api/auth/refresh", None, refresh).await;
    let session = renewed.token(ACCESS_TOKEN_HEADER);

    // Live again on the new shard.
    let mut socket = open_socket(live_address, &session).await;
    let letter = json!({"commandId": "back", "to": "Mover", "subject": "Hi", "body": "back"});
    let friend = friend.token(ACCESS_TOKEN_HEADER);
    let sent = send(&app, "POST", "/api/messages/send", Some(&friend), letter).await;
    assert_eq!(sent.status, StatusCode::OK, "{}", sent.body);
    let event = heard(&mut socket, "\"event\"", Duration::from_secs(10)).await;
    assert_eq!(event, Ok(true));

    // The app's token, both emailed links, and the password.
    let tool = mcp::connect(&tools.player, &app_token).await;
    let planets = mcp::data(&tool, "list_planets", json!({})).await;
    assert!(planets.to_string().contains("\"id\""), "{planets}");
    let answer = send(&app, "POST", &unsubscribe, None, json!({})).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    let consent = format!(
        "SELECT enabled::TEXT FROM privacy_communication_preferences
         WHERE user_id = {id} AND category = 'gameplay_digest' AND channel = 'email'"
    );
    assert_eq!(shards.text(1, &consent).await.as_deref(), Some("false"));
    let reset = json!({"token": reset, "password": NEW_PASSWORD});
    let answer = send(&app, "POST", "/api/auth/password/reset", None, reset).await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    login(&app, "Mover", NEW_PASSWORD)
        .await
        .token(ACCESS_TOKEN_HEADER);
}
