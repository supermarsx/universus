//! Refunds, reviews, differences and settings of the shop, by staff.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use adapter_provider_payments::fake::FakeStripe;
use adapter_provider_payments::{Gateways, Locale, Provider};
use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::Request;
use axum::{Extension, Router};
use platform_db::{
    receive_payment_webhook, AccountCreateInput, AuthSessionCreateInput, Database, PaymentDelivery,
    PaymentOrderInput,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;
use tower::ServiceExt;

struct Office {
    db: TestDatabase,
    database: Database,
    sql: Client,
    fake: FakeStripe,
    gateways: Arc<Gateways>,
    app: Router,
}

struct Account {
    id: i32,
    token: String,
}

impl Office {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let database = db.database();
        let fake = FakeStripe::run().await;
        let settings = fake.settings();
        let gateways = Arc::new(Gateways::from_settings(
            |name| {
                Ok(settings
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone()))
            },
            "test",
        ));
        Self {
            sql: db.client().await,
            app: app_admin_api::build_router(AppState::new(database.clone()))
                .layer(Extension(gateways.clone())),
            db,
            database,
            fake,
            gateways,
        }
    }

    async fn account(&self, name: &str, role: Option<&str>) -> Account {
        let account = self
            .database
            .register_account_with_starting_state(AccountCreateInput {
                username: name.to_string(),
                email: format!("{}@example.test", name.to_lowercase()),
                password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdA$aGFzaA".to_string(),
            })
            .await
            .unwrap();
        let id = account.id.parse().unwrap();
        platform_testkit::verify_address(&self.sql, id).await;
        if let Some(role) = role {
            self.db.grant_staff_role(id, role).await;
        }
        let session = platform_auth::generate_secure_id();
        let issue = self
            .database
            .create_auth_session(AuthSessionCreateInput {
                account_id: account.id,
                session_id: session.clone(),
                family_id: platform_auth::generate_secure_id(),
                refresh_token_digest: platform_auth::refresh_token_digest(&session).to_vec(),
                refresh_expiry_seconds: 86_400,
                max_active_sessions: 5,
                device_label: None,
                ip_digest: None,
                user_agent_digest: None,
                account_throttle_digest: vec![1; 32],
            })
            .await
            .unwrap();
        if role.is_some() {
            self.db.open_staff_session(&session).await;
        }
        let token = platform_auth::generate_session_token_with_email(
            &platform_auth::AuthConfig::from_env(),
            &issue.principal.user_id,
            &issue.principal.username,
            None,
            "player",
            Some(issue.principal.universe_id),
            &session,
            issue.principal.auth_epoch,
        )
        .unwrap();
        Account { id, token }
    }

    async fn call(&self, route: &str, staff: &Account, body: Option<Value>) -> (u16, Value) {
        let (method, uri) = route.split_once(' ').unwrap();
        let answer = self
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header("authorization", format!("Bearer {}", staff.token))
                    .header("content-type", "application/json")
                    .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = answer.status().as_u16();
        let bytes = hyper::body::to_bytes(answer.into_body()).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// Status and either the data or the code of the refusal.
    async fn change(&self, route: &str, staff: &Account, mut body: Value) -> (u16, Value) {
        body["commandId"] = platform_auth::generate_secure_id()[..20].into();
        body["reason"] = "Ticket 7".into();
        let (status, answer) = self.call(route, staff, Some(body)).await;
        let part = if status == 200 { "data" } else { "error" };
        (status, answer[part].clone())
    }

    async fn order(&self, buyer: &Account, command: &str, pack: &str) -> i64 {
        self.order_for(buyer, command, pack, PaymentDelivery::Personal)
            .await
    }

    async fn order_for(
        &self,
        buyer: &Account,
        command: &str,
        pack: &str,
        delivery: PaymentDelivery,
    ) -> i64 {
        self.database
            .create_payment_order_for(
                &self.gateways,
                "http://localhost:8080",
                "s",
                buyer.id,
                &PaymentOrderInput {
                    command_id: command.to_string(),
                    pack: pack.to_string(),
                    currency: "USD".to_string(),
                    provider: Provider::Stripe,
                    country: "PT".to_string(),
                    accepts_terms: true,
                    accepts_immediate_delivery: true,
                    is_old_enough: true,
                    locale: Locale::PtPt,
                },
                &Default::default(),
                &delivery,
            )
            .await
            .unwrap()
            .order
            .id
    }

    async fn pay(&self, session: &str) {
        self.fake.finish(session, "paid", "succeeded");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let notice =
            self.fake
                .session_event("checkout.session.completed", session, "whsec_current", now);
        receive_payment_webhook(
            std::slice::from_ref(&self.database),
            &self.gateways,
            Provider::Stripe,
            notice.request(),
        )
        .await
        .unwrap();
    }

    async fn balance(&self, player: &Account) -> i64 {
        let row = self
            .sql
            .query_one(
                "SELECT dark_matter::BIGINT, (SELECT SUM(amount)::BIGINT FROM dark_matter_ledger
                                              WHERE user_id = users.id)
                 FROM users WHERE id = $1",
                &[&player.id],
            )
            .await
            .unwrap();
        assert_eq!(row.get::<_, i64>(0), row.get::<_, i64>(1));
        row.get(0)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gift_details_follow_the_recipient_without_disclosing_a_code() {
    let office = Office::open().await;
    let boss = office.account("Boss", Some("superadmin")).await;
    let buyer = office.account("Buyer", None).await;
    let recipient = office.account("Receiver", None).await;
    let master = office.account("Master", Some("game_master")).await;
    let gift = office
        .order_for(&buyer, "gift-code-1", "dm-500", PaymentDelivery::Code)
        .await;
    let route = format!("GET /api/admin/payments/orders/{gift}");
    office.pay("cs_test_1").await;
    let code = office
        .database
        .issue_payment_gift_code(buyer.id, gift)
        .await
        .unwrap();
    assert_eq!(office.call(&route, &master, None).await.0, 403);
    let (status, before) = office.call(&route, &boss, None).await;
    assert_eq!(status, 200, "{before}");
    assert_eq!(
        before["data"]["gift"],
        json!({
            "mode": "code", "userId": null, "username": null, "redeemedAt": null
        })
    );
    let text = before.to_string();
    assert!(!text.contains(&code) && !text.contains("code_hash") && !text.contains("codeHash"));
    assert_eq!(before["data"]["order"]["credited"], 0);
    office
        .database
        .redeem_payment_gift(recipient.id, &code)
        .await
        .unwrap();
    let (_, after) = office.call(&route, &boss, None).await;
    let details = &after["data"];
    assert_eq!(details["order"]["username"], "Buyer");
    assert_eq!(details["gift"]["userId"], recipient.id);
    assert_eq!(details["gift"]["username"], "Receiver");
    assert!(details["gift"]["redeemedAt"].is_number());
    assert_eq!(details["order"]["credited"], 500);
    assert_eq!(details["ledger"][0]["amount"], 500);
    let direct = office
        .order_for(
            &buyer,
            "gift-direct-1",
            "dm-500",
            PaymentDelivery::Player("Receiver".into()),
        )
        .await;
    let (_, direct) = office
        .call(
            &format!("GET /api/admin/payments/orders/{direct}"),
            &boss,
            None,
        )
        .await;
    assert_eq!(
        direct["data"]["gift"],
        json!({
            "mode": "direct", "userId": recipient.id, "username": "Receiver", "redeemedAt": null
        })
    );
    office
        .sql
        .batch_execute(
            "INSERT INTO roles (name, description) VALUES ('bookkeeper', 'test');
         INSERT INTO role_permissions (role_id, permission_id)
         SELECT roles.id, permissions.id FROM roles, permissions
         WHERE roles.name = 'bookkeeper' AND permissions.name = 'payments:read'",
        )
        .await
        .unwrap();
    let keeper = office.account("Keeper", Some("bookkeeper")).await;
    let (_, limited) = office.call(&route, &keeper, None).await;
    assert_eq!(limited["data"]["gift"]["userId"], recipient.id);
    assert!(limited["data"]["gift"]["username"].is_null());
    assert!(!limited.to_string().contains("Receiver"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refunds_reviews_and_adjustments() {
    let office = Office::open().await;
    let boss = office.account("Boss", Some("superadmin")).await;
    let master = office.account("Master", Some("game_master")).await;
    let buyer = office.account("Buyer", None).await;
    let start = office.balance(&buyer).await;
    let order = office.order(&buyer, "command-1", "dm-500").await;
    office.pay("cs_test_1").await;
    assert_eq!(office.balance(&buyer).await, start + 500);

    let adjust = format!("POST /api/admin/users/{}/dark-matter", buyer.id);
    let (status, _) = office.change(&adjust, &boss, json!({"amount": -100})).await;
    assert_eq!(status, 200);
    assert_eq!(office.balance(&buyer).await, start + 400);

    let refund = format!("POST /api/admin/payments/orders/{order}/refund");
    let (status, _) = office
        .change(&refund, &master, json!({"amountMinor": 1}))
        .await;
    assert_eq!(status, 403);
    assert_eq!(
        office
            .change(&refund, &boss, json!({"amountMinor": 300}))
            .await,
        (409, json!("more_than_paid"))
    );
    // The same click twice is one refund.
    let body = json!({"commandId": "refund-0001", "reason": "Ticket 7", "amountMinor": 299});
    for _ in 0..2 {
        let (status, answer) = office.call(&refund, &boss, Some(body.clone())).await;
        assert_eq!((status, &answer["data"]["sent"]), (200, &json!(true)));
    }
    office.fake.set_refund_status("re_1", "succeeded");
    let check = format!("POST /api/admin/payments/orders/{order}/check");
    let (status, answer) = office.call(&check, &boss, None).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["data"]["order"]["status"], "refunded");
    assert!(answer["data"]["gift"].is_null());
    assert_eq!(answer["data"]["refunds"].as_array().unwrap().len(), 1);
    assert_eq!(answer["data"]["ledger"].as_array().unwrap().len(), 2);
    assert_eq!(office.balance(&buyer).await, start - 100);

    // An expensive order waits for staff.
    let (status, answer) = office
        .change(
            "PUT /api/admin/payments/limits/USD",
            &boss,
            json!({"dailyMinor": 10_000, "monthlyMinor": 50_000, "reviewAboveMinor": 1_000}),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    let waiting = office.order(&buyer, "command-2", "dm-6500").await;
    let (_, listed) = office
        .call("GET /api/admin/payments/orders?review=waiting", &boss, None)
        .await;
    assert_eq!(listed["data"]["orders"][0]["id"], waiting);
    // The buyer has a name only for staff who may read players.
    assert_eq!(listed["data"]["orders"][0]["username"], "Buyer");
    office
        .sql
        .batch_execute(
            "INSERT INTO roles (name, description) VALUES ('bookkeeper', 'test');
             INSERT INTO role_permissions (role_id, permission_id)
             SELECT roles.id, permissions.id FROM roles, permissions
             WHERE roles.name = 'bookkeeper' AND permissions.name = 'payments:read'",
        )
        .await
        .unwrap();
    let keeper = office.account("Keeper", Some("bookkeeper")).await;
    let (status, listed) = office
        .call(
            "GET /api/admin/payments/orders?review=waiting",
            &keeper,
            None,
        )
        .await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["data"]["orders"][0]["userId"], buyer.id);
    assert!(listed["data"]["orders"][0]["username"].is_null());
    let review = format!("POST /api/admin/payments/orders/{waiting}/review");
    let (status, answer) = office
        .change(&review, &boss, json!({"approve": true}))
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        office
            .change(&review, &boss, json!({"approve": false}))
            .await,
        (409, json!("not_waiting"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_items_and_differences() {
    let office = Office::open().await;
    let boss = office.account("Boss", Some("superadmin")).await;
    let read = "GET /api/admin/payments/settings";
    let (_, before) = office.call(read, &boss, None).await;
    assert_eq!(before["data"]["gateways"][0]["mode"], "test");
    assert_eq!(before["data"]["gateways"][1]["problem"], "not configured");
    assert_eq!(
        before["data"]["missingForLive"].as_array().unwrap().len(),
        7
    );
    assert!(!before.to_string().contains("sk_test"), "no secrets");

    let save = "PUT /api/admin/payments/settings";
    assert_eq!(
        office
            .change(save, &boss, json!({"financialRetentionMonths": 0}))
            .await
            .0,
        400
    );
    let (status, answer) = office
        .change(save, &boss, json!({"financialRetentionMonths": 120}))
        .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        office.change(save, &boss, json!({})).await,
        (409, json!("retention_required"))
    );

    let (status, _) = office
        .change(
            "PATCH /api/admin/shop/items/booster-research",
            &boss,
            json!({"price": 900}),
        )
        .await;
    assert_eq!(status, 200);
    let (status, answer) = office
        .change(
            "PUT /api/admin/payments/packs/dm-500",
            &boss,
            json!({"darkMatter": 500, "active": true, "prices": {"USD": 299, "EUR": 289}}),
        )
        .await;
    assert_eq!(status, 200, "{answer}");
    let (_, after) = office.call(read, &boss, None).await;
    assert_eq!(
        after["data"]["packs"][0]["prices"],
        json!({"EUR": 289, "USD": 299})
    );

    office
        .sql
        .batch_execute(
            "INSERT INTO payment_differences (provider, subject, kind, detail)
             VALUES ('stripe', 'order 7', 'notice_lost', '{}')",
        )
        .await
        .unwrap();
    let found = "GET /api/admin/payments/reconciliation";
    let (_, answer) = office.call(found, &boss, None).await;
    let id = answer["data"]["differences"][0]["id"].as_i64().unwrap();
    let resolve = format!("POST /api/admin/payments/differences/{id}/resolve");
    assert_eq!(office.change(&resolve, &boss, json!({})).await.0, 200);
    assert_eq!(
        office.change(&resolve, &boss, json!({})).await,
        (409, json!("not_open"))
    );
    // Only Adyen has reports.
    let (status, _) = office
        .call(
            "POST /api/admin/payments/reports",
            &boss,
            Some(json!({"provider": "stripe", "name": "report.csv"})),
        )
        .await;
    assert_ne!(status, 200);
}
