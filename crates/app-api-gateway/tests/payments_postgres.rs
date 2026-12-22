//! Buying Dark Matter and spending it, through the public routes.

#[path = "support/signed_in.rs"]
mod signed_in;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use adapter_provider_payments::fake::{FakeStripe, SignedWebhook};
use adapter_provider_payments::Gateways;
use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::{Extension, Router};
use platform_db::{ShardConnection, ShardRouter};
use platform_testkit::{TestDatabase, TestServer};
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tower::ServiceExt;

const SECRET: &str = "whsec_current";

async fn stripe() -> (FakeStripe, Arc<Gateways>) {
    let fake = FakeStripe::run().await;
    let settings = fake.settings();
    let gateways = Gateways::from_settings(
        |name| {
            Ok(settings
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone()))
        },
        "test",
    );
    (fake, Arc::new(gateways))
}

fn order(command: &str) -> Value {
    json!({
        "commandId": command, "pack": "dm-500", "currency": "USD", "provider": "stripe",
        "country": "PT", "acceptTerms": true, "acceptImmediateDelivery": true,
        "confirmAge": true, "locale": "pt-PT",
        // Nobody asks for these.
        "amountMinor": 1, "darkMatter": 1_000_000,
    })
}

async fn deliver(app: &Router, webhook: &SignedWebhook) -> StatusCode {
    let mut request = Request::post("/api/webhooks/payments/stripe");
    for (name, value) in webhook.request().headers {
        request = request.header(name, value);
    }
    app.clone()
        .oneshot(
            request
                .body(Body::from(webhook.request().body.to_vec()))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

fn paid(fake: &FakeStripe, session: &str) -> SignedWebhook {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    fake.finish(session, "paid", "succeeded");
    fake.session_event("checkout.session.completed", session, SECRET, now)
}

async fn place(app: &Router, buyer: &Actor, command: &str) -> Value {
    let (status, body) = call(
        app,
        "POST",
        "/api/payments/orders",
        buyer,
        Some(order(command)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["data"].clone()
}

async fn balance(app: &Router, player: &Actor) -> i64 {
    let (status, body) = call(app, "GET", "/api/shop", player, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["data"]["balance"].as_i64().unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn from_the_order_to_the_booster() {
    let db = TestDatabase::create().await;
    let (fake, gateways) = stripe().await;
    let app = router(&db).layer(Extension(gateways));
    let buyer = sign_in(&db, "Buyer", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let start = balance(&app, &buyer).await;

    let (status, offer) = call(&app, "GET", "/api/payments/offer", &buyer, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        offer["data"]["packs"][0],
        json!({"code": "dm-500", "darkMatter": 500,
               "prices": [{"currency": "USD", "amountMinor": 299, "amount": "2.99"}]})
    );
    assert_eq!(
        offer["data"]["providers"],
        json!([{"provider": "stripe", "isTest": true}])
    );

    let placed = place(&app, &buyer, "command-1").await;
    assert_eq!(placed["order"]["price"]["amountMinor"], 299);
    assert_eq!(placed["order"]["darkMatter"], 500);
    assert!(placed["redirectUrl"].as_str().unwrap().starts_with("http"));
    let uri = format!("/api/payments/orders/{}", placed["order"]["id"]);

    // Coming back, whatever the address says, credits nothing.
    let check = format!("{uri}/check");
    let (_, body) = call(&app, "POST", &check, &buyer, None).await;
    assert_eq!(body["data"]["status"], "pending");
    assert_eq!(balance(&app, &buyer).await, start);
    // An order of somebody else does not exist.
    for (method, uri) in [("GET", &uri), ("POST", &check)] {
        let (status, _) = call(&app, method, uri, &other, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    let notice = paid(&fake, "cs_test_1");
    let mut forged = notice.clone();
    forged.body.push(b' ');
    assert_eq!(deliver(&app, &forged).await, StatusCode::UNAUTHORIZED);
    for _ in 0..3 {
        assert_eq!(deliver(&app, &notice).await, StatusCode::OK);
    }
    assert_eq!(balance(&app, &buyer).await, start + 500);
    assert_eq!(balance(&app, &other).await, start);
    let (_, body) = call(&app, "GET", &uri, &buyer, None).await;
    assert_eq!(body["data"]["status"], "paid");
    let (_, body) = call(&app, "GET", "/api/payments/orders", &buyer, None).await;
    assert_eq!(body["data"].as_array().unwrap().len(), 1);

    let purchase = json!({"commandId": "command-2", "item": "booster-production-silver",
                          "price": 1200});
    let (status, body) = call(
        &app,
        "POST",
        "/api/shop/purchases",
        &buyer,
        Some(purchase.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(balance(&app, &buyer).await, start + 500 - 1_200);
    let (status, body) = call(
        &app,
        "POST",
        "/api/shop/purchases",
        &buyer,
        Some(
            json!({"commandId": "command-3", "item": "pack-elite", "price": 15000,
                    "planetId": 999_999}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = call(
        &app,
        "POST",
        "/api/shop/purchases",
        &buyer,
        Some(json!({"commandId": "command-4", "item": "officer-commander", "price": 5000})),
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("insufficient_funds"))
    );
    let (_, body) = call(&app, "GET", "/api/shop/dark-matter", &buyer, None).await;
    let origins: Vec<_> = body["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["origin"].as_str().unwrap())
        .collect();
    assert_eq!(origins, ["spent", "bought", "earned"]);

    db.client()
        .await
        .batch_execute("UPDATE users SET email_verified = FALSE")
        .await
        .unwrap();
    for (uri, body) in [
        ("/api/payments/orders", order("command-5")),
        (
            "/api/shop/purchases",
            json!({"commandId": "command-6", "item": "booster-research", "price": 1000}),
        ),
    ] {
        let (status, answer) = call(&app, "POST", uri, &buyer, Some(body)).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("email_unverified")),
            "{uri}"
        );
    }
}

/// PAY-015: a notice names no universe. It is stored where the order is, and
/// not at all while that shard cannot be asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_notice_finds_the_shard_of_its_order() {
    std::env::set_var("JWT_SECRET", "default-secret");
    let second_server = TestServer::start().await;
    let first = TestDatabase::create().await;
    let second = second_server.create_database().await;
    let connection = |shard_id: &str, db: &TestDatabase| ShardConnection {
        shard_id: shard_id.to_string(),
        database_url: db.connection_url(),
    };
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
    let (fake, gateways) = stripe().await;
    let app = build_router_with_dependencies(
        "payments-test",
        Some(first.database()),
        AccountRepository::sharded(shards.clone()),
    )
    .layer(Extension(gateways));
    let buyer = sign_in(&second, "Buyer", "player").await;
    let start = balance(&app, &buyer).await;
    place(&app, &buyer, "command-1").await;
    let shard: String = second
        .client()
        .await
        .query_one("SELECT shard_id FROM payment_orders", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(shard, "shard-2");
    assert_eq!(
        deliver(&app, &paid(&fake, "cs_test_1")).await,
        StatusCode::OK
    );
    assert_eq!(balance(&app, &buyer).await, start + 500);
    let stored: i64 = first
        .client()
        .await
        .query_one("SELECT COUNT(*) FROM payment_events", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(stored, 0);
}
