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
async fn purchases_require_proof_in_the_current_session_only_when_enabled() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let (fake, gateways) = stripe().await;
    let app = router(&db).layer(Extension(gateways));
    let buyer = sign_in(&db, "Buyer", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let (_, shop) = call(&app, "GET", "/api/shop", &buyer, None).await;
    assert_eq!(shop["data"]["requiresTwoFactor"], false);
    assert_eq!(shop["data"]["needsTwoFactor"], false);
    let placed = place(&app, &buyer, "command-1").await;
    let checkout = format!("/api/payments/orders/{}/checkout", placed["order"]["id"]);
    let gift = json!({"commandId":"command-2","item":"booster-production-bronze","price":500,"giftTo":"Buyer"});
    let (status, sent) = call(&app, "POST", "/api/shop/purchases", &other, Some(gift)).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    let answer = format!("/api/shop/gifts/{}", sent["data"]["giftId"]);
    let badge = json!({"commandId":"command-3","cosmetic":"matrix-badge","price":500});
    // Both buyers must qualify for the badge before the session proof check.
    sql.execute(
        "INSERT INTO matrix_progress(user_id,source,points) VALUES ($1,'earlier',120), ($2,'earlier',120)",
        &[&buyer.id, &other.id],
    )
    .await
    .unwrap();
    let (status, body) = call(
        &app,
        "POST",
        "/api/shop-enhanced/purchases",
        &buyer,
        Some(badge.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let start = balance(&app, &buyer).await;
    sql.batch_execute(
        "UPDATE config_parameters SET current_value = 'true'
                       WHERE parameter_key = 'auth.require_2fa_for_purchases'",
    )
    .await
    .unwrap();
    let (_, shop) = call(&app, "GET", "/api/shop", &buyer, None).await;
    assert_eq!(shop["data"]["requiresTwoFactor"], true);
    assert_eq!(shop["data"]["needsTwoFactor"], true);
    sql.execute("INSERT INTO player_cosmetics(user_id,cosmetic_code,kind,source)
                 VALUES ($1,'matrix-complete','theme','purchase'), ($1,'architect-theme','theme','matrix'),
                        ($1,'spring-dark','theme','purchase')", &[&buyer.id]).await.unwrap();
    for (theme, expected) in [
        ("matrix-complete", StatusCode::FORBIDDEN),
        ("spring-dark", StatusCode::FORBIDDEN),
        ("spring-light", StatusCode::FORBIDDEN),
        ("architect-theme", StatusCode::OK),
        ("command", StatusCode::OK),
    ] {
        let (status, body) = call(
            &app,
            "PUT",
            "/api/themes/user/preferences",
            &buyer,
            Some(json!({"themeKey":theme})),
        )
        .await;
        assert_eq!(status, expected, "{body}");
        if expected == StatusCode::FORBIDDEN {
            assert_eq!(body["code"], "purchase_2fa_required");
        }
    }
    let boost = json!({"commandId":"command-4","item":"booster-production-bronze","price":500});
    let wear = json!({"cosmetic":"matrix-badge"});
    for (actor, path, body) in [
        (&buyer, "/api/payments/orders", order("command-5")),
        (&buyer, "/api/payments/orders/1/gift-code", json!({})),
        (&other, "/api/payments/gifts/redeem", json!({"code":"bad"})),
        (&buyer, checkout.as_str(), json!({"locale":"pt-PT"})),
        (&buyer, "/api/shop/purchases", boost.clone()),
        (&buyer, "/api/shop-enhanced/my-cosmetics/wear", wear.clone()),
        (&other, "/api/shop-enhanced/purchases", badge),
        (&buyer, answer.as_str(), json!({"accept":true})),
        (
            &other,
            "/api/shop/purchases",
            json!({"commandId":"command-6","item":"booster-production-bronze","price":500,"giftTo":"Buyer"}),
        ),
    ] {
        let (status, refusal) = call(&app, "POST", path, actor, Some(body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} {refusal}");
        assert_eq!(refusal["code"], "purchase_2fa_required");
    }
    assert_eq!(balance(&app, &buyer).await, start);
    // An order already handed to the provider still settles exactly once.
    let notice = paid(&fake, "cs_test_1");
    assert_eq!(deliver(&app, &notice).await, StatusCode::OK);
    assert_eq!(deliver(&app, &notice).await, StatusCode::OK);
    assert_eq!(balance(&app, &buyer).await, start + 500);
    sql.execute("INSERT INTO auth_second_factors
        (user_id, secret_key_id, secret_nonce, secret_ciphertext, confirmed_at)
        VALUES ($1,'test',decode(repeat('00',12),'hex'),decode(repeat('00',32),'hex'),clock_timestamp())",
        &[&buyer.id]).await.unwrap();
    let (_, shop) = call(&app, "GET", "/api/shop", &buyer, None).await;
    assert_eq!(shop["data"]["needsTwoFactor"], true);
    sql.execute(
        "UPDATE auth_sessions SET second_factor_at=clock_timestamp() WHERE user_id=$1",
        &[&buyer.id],
    )
    .await
    .unwrap();
    let (_, shop) = call(&app, "GET", "/api/shop", &buyer, None).await;
    assert_eq!(shop["data"]["requiresTwoFactor"], true);
    assert_eq!(shop["data"]["needsTwoFactor"], false);
    for (path, body) in [
        ("/api/shop-enhanced/my-cosmetics/wear", wear),
        (answer.as_str(), json!({"accept":true})),
        ("/api/shop/purchases", boost),
    ] {
        let (status, result) = call(&app, "POST", path, &buyer, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{path} {result}");
    }
    assert_eq!(balance(&app, &buyer).await, start);
    place(&app, &buyer, "command-5").await;
    sql.execute(
        "UPDATE auth_second_factors SET confirmed_at=clock_timestamp() WHERE user_id=$1",
        &[&buyer.id],
    )
    .await
    .unwrap();
    let (_, shop) = call(&app, "GET", "/api/shop", &buyer, None).await;
    assert_eq!(shop["data"]["needsTwoFactor"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paid_gifts_keep_bearer_codes_out_of_order_history() {
    let db = TestDatabase::create().await;
    let (fake, gateways) = stripe().await;
    let app = router(&db).layer(Extension(gateways));
    let buyer = sign_in(&db, "Buyer", "player").await;
    let other = sign_in(&db, "Other", "player").await;
    let start = balance(&app, &buyer).await;
    let orders = "/api/payments/orders";
    let (_, offer) = call(&app, "GET", "/api/payments/offer", &buyer, None).await;
    assert_eq!(offer["data"]["supportsGifts"], true);
    assert_eq!(offer["data"]["giftCodeDays"], 30);
    let mut input = order("gift-pack1");
    input["giftCode"] = true.into();
    let (status, result) = call(&app, "POST", orders, &buyer, Some(input)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let issue = format!("{orders}/{}/gift-code", result["data"]["order"]["id"]);
    let (_, error) = call(&app, "POST", &issue, &buyer, None).await;
    assert_eq!(error["code"], "gift_code_unavailable");
    assert_eq!(
        deliver(&app, &paid(&fake, "cs_test_1")).await,
        StatusCode::OK
    );
    let (_, issued) = call(&app, "POST", &issue, &buyer, None).await;
    let code = issued["data"]["code"].as_str().unwrap();
    let (_, history) = call(&app, "GET", orders, &buyer, None).await;
    assert!(!history.to_string().contains(code));
    assert_eq!(history["data"][0]["giftCode"], true);
    assert!(issued["data"]["expiresAt"].is_i64());
    assert_eq!(
        history["data"][0]["giftExpiresAt"],
        issued["data"]["expiresAt"]
    );
    assert_eq!(history["data"][0]["credited"], 0);
    let claim = json!({"code":format!(" {} ",code.to_uppercase())});
    for expected in [StatusCode::OK, StatusCode::CONFLICT] {
        let (status, body) = call(
            &app,
            "POST",
            "/api/payments/gifts/redeem",
            &other,
            Some(claim.clone()),
        )
        .await;
        assert_eq!(status, expected, "{body}");
        if status.is_success() {
            assert_eq!(body["data"]["darkMatter"], 500);
        } else {
            assert_eq!(body["code"], "gift_code_invalid");
        }
    }
    let (_, history) = call(&app, "GET", orders, &buyer, None).await;
    assert_eq!(history["data"][0]["giftRedeemed"], true);
    assert_eq!(history["data"][0]["giftTo"], Value::Null);
    let mut direct = order("gift-pack2");
    direct["giftTo"] = "Other".into();
    let (_, result) = call(&app, "POST", orders, &buyer, Some(direct)).await;
    assert_eq!(result["data"]["order"]["giftDirect"], true);
    assert_eq!(result["data"]["order"]["giftTo"], "Other");
    assert_eq!(
        deliver(&app, &paid(&fake, "cs_test_2")).await,
        StatusCode::OK
    );
    assert_eq!(balance(&app, &other).await, start + 1000);
    assert_eq!(balance(&app, &buyer).await, start);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn checkout_consent_is_bound_to_the_original_order() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let (_fake, gateways) = stripe().await;
    let app = router(&db).layer(Extension(gateways));
    let buyer = sign_in(&db, "Buyer", "player").await;
    let path = "/api/payments/orders";
    sql.batch_execute("UPDATE payment_settings SET terms_version='Sale-2'")
        .await
        .unwrap();
    let mut request = order("consent-1");
    request["termsVersion"] = json!("Sale-1");
    let (status, error) = call(&app, "POST", path, &buyer, Some(request.clone())).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "terms_changed");
    request["termsVersion"] = json!("Sale-2");
    let (status, placed) = call(&app, "POST", path, &buyer, Some(request.clone())).await;
    assert_eq!(status, StatusCode::OK, "{placed}");
    let original = &placed["data"]["order"];
    assert_eq!(original["termsVersion"], "Sale-2");
    assert_eq!(original["immediateDelivery"], true);
    assert_eq!(original["acceptedTerms"], true);
    assert!(original["acceptedAt"].as_i64().unwrap() > 0);
    sql.batch_execute("UPDATE payment_settings SET terms_version='Sale-3'")
        .await
        .unwrap();
    let (status, replay) = call(&app, "POST", path, &buyer, Some(request)).await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["data"]["order"]["id"], original["id"]);
    assert_eq!(replay["data"]["order"]["termsVersion"], "Sale-2");
    let (_, history) = call(&app, "GET", path, &buyer, None).await;
    assert_eq!(history["data"].as_array().unwrap().len(), 1);
    assert_eq!(history["data"][0]["acceptedAt"], original["acceptedAt"]);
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
