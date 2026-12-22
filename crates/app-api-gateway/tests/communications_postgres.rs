//! Unsubscribing and provider reports with several shards, where the ids of
//! players and messages repeat.

#[path = "support/signed_in.rs"]
mod signed_in;

use app_api_gateway::accounts::{AccountRepository, IdentityKeys};
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use hmac::{Hmac, Mac};
use platform_db::{ShardConnection, ShardRouter};
use platform_messages::unsubscribe_token;
use platform_testkit::TestDatabase;
use tower::ServiceExt;

fn environment() {
    for (name, value) in [
        ("UNIVERSUS_ENV", "test"),
        ("JWT_SECRET", "default-secret"),
        ("AUTH_ALLOW_LEGACY_HS256", "true"),
        ("EMAIL_WEBHOOK_SECRET", "a-secret-of-the-test"),
    ] {
        std::env::set_var(name, value);
    }
}

/// Player 77 with message 9 and consent to emails, the same ids everywhere.
async fn seed(db: &TestDatabase) {
    db.client()
        .await
        .batch_execute(
            "INSERT INTO users (id, username, email, password_hash, universe_id)
             VALUES (77, 'Ada', 'ada@example.test', '!', 1);
             INSERT INTO communication_outbox
                (id, universe_id, user_id, channel, category, template_key, payload_identity,
                 idempotency_key)
             OVERRIDING SYSTEM VALUE
             VALUES (9, 1, 77, 'email', 'gameplay_digest', 'notice', 'game_event:1', 'notice.1');
             INSERT INTO privacy_communication_preferences
                (universe_id, user_id, channel, category, enabled)
             VALUES (1, 77, 'email', 'gameplay_digest', TRUE)
             ON CONFLICT (universe_id, user_id, channel, category) DO UPDATE SET enabled = TRUE;",
        )
        .await
        .unwrap();
}

async fn consents(db: &TestDatabase) -> bool {
    db.client()
        .await
        .query_one(
            "SELECT enabled FROM privacy_communication_preferences
             WHERE user_id = 77 AND channel = 'email' AND category = 'gameplay_digest'",
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

async fn blocks(db: &TestDatabase) -> i64 {
    db.client()
        .await
        .query_one("SELECT COUNT(*) FROM communication_blocks", &[])
        .await
        .unwrap()
        .get(0)
}

async fn send(app: &Router, request: Request<Body>) -> StatusCode {
    app.clone().oneshot(request).await.unwrap().status()
}

fn unsubscribe(method: &str, shard_id: &str) -> axum::http::request::Builder {
    let key = IdentityKeys::from_environment().unwrap().action_tokens;
    Request::builder().method(method).uri(format!(
        "/api/communications/unsubscribe?token={}",
        unsubscribe_token(&key, shard_id, 9)
    ))
}

#[tokio::test]
async fn tokens_and_reports_reach_the_right_shard() {
    environment();
    let dbs = [TestDatabase::create().await, TestDatabase::create().await];
    for db in &dbs {
        seed(db).await;
    }
    let connection = |shard_id: &str, db: &TestDatabase| ShardConnection {
        shard_id: shard_id.into(),
        database_url: db.connection_url(),
    };
    let router = ShardRouter::connect(
        None,
        &[
            connection("shard-1", &dbs[0]),
            connection("shard-2", &dbs[1]),
        ],
        vec![7; 32],
    )
    .unwrap();
    let app = build_router_with_dependencies(
        "communications-test",
        Some(dbs[0].database()),
        AccountRepository::sharded(router),
    );

    let post = |shard_id| unsubscribe("POST", shard_id).body(Body::empty()).unwrap();
    let get = unsubscribe("GET", "shard-2").body(Body::empty()).unwrap();
    assert_eq!(send(&app, get).await, StatusCode::OK);
    assert!(consents(&dbs[1]).await, "looking changes nothing");
    assert_eq!(send(&app, post("shard-2")).await, StatusCode::OK);
    assert!(consents(&dbs[0]).await && !consents(&dbs[1]).await);
    assert_eq!(
        send(&app, post("shard-3")).await,
        StatusCode::SERVICE_UNAVAILABLE
    );

    // A report names an address, which can have an account on each shard.
    let body = r#"{"kind":"bounce","email":"ada@example.test"}"#;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let mut mac = <Hmac<sha2::Sha256>>::new_from_slice(b"a-secret-of-the-test").unwrap();
    mac.update(format!("{now}.{body}").as_bytes());
    let signature: String = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let report = Request::post("/api/webhooks/email")
        .header("x-universus-signature", format!("t={now},v1={signature}"))
        .body(Body::from(body))
        .unwrap();
    assert_eq!(send(&app, report).await, StatusCode::NO_CONTENT);
    assert_eq!((blocks(&dbs[0]).await, blocks(&dbs[1]).await), (1, 1));
}

/// Even for a player who is signed in, whose other requests are refused.
#[tokio::test]
async fn unsubscribing_works_during_maintenance_and_with_any_session() {
    environment();
    let db = TestDatabase::create().await;
    seed(&db).await;
    let player = signed_in::sign_in(&db, "Bob", "player").await;
    db.client()
        .await
        .batch_execute(
            "UPDATE universes SET state = 'maintenance', maintenance_started_at = now()
             WHERE id = 1",
        )
        .await
        .unwrap();
    let app = signed_in::router(&db);
    let (status, _) = signed_in::call(&app, "GET", "/api/account/phone", &player, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let request = unsubscribe("POST", "shard-1")
        .header("authorization", format!("Bearer {}", player.token))
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&app, request).await, StatusCode::OK);
    assert!(!consents(&db).await, "the message decides, not the session");
}

#[tokio::test]
async fn guessing_signatures_is_slowed_down() {
    environment();
    let app =
        build_router_with_dependencies("communications-test", None, AccountRepository::in_memory());
    let guess =
        |address: [u8; 4]| {
            let mut request = Request::post("/api/webhooks/email")
                .header("x-universus-signature", "t=1,v1=00")
                .body(Body::from("{}"))
                .unwrap();
            request.extensions_mut().insert(axum::extract::ConnectInfo(
                std::net::SocketAddr::from((address, 40_000)),
            ));
            request
        };
    for _ in 0..30 {
        let status = send(&app, guess([192, 0, 2, 1])).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let status = send(&app, guess([192, 0, 2, 1])).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let other = send(&app, guess([192, 0, 2, 2])).await;
    assert_eq!(other, StatusCode::FORBIDDEN);
}
