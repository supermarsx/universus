//! Codes, sales, cosmetics and the Matrix, set by staff.

use std::time::{SystemTime, UNIX_EPOCH};

use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::Request;
use axum::Router;
use platform_db::{
    AccountCreateInput, AuthSessionCreateInput, CosmeticPurchaseInput, Database, PremiumShopError,
};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tokio_postgres::Client;
use tower::ServiceExt;

struct Office {
    db: TestDatabase,
    database: Database,
    sql: Client,
    app: Router,
}

struct Account {
    id: i32,
    session: String,
    token: String,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

impl Office {
    async fn open() -> Self {
        let db = TestDatabase::create().await;
        let database = db.database();
        Self {
            sql: db.client().await,
            app: app_admin_api::build_router(AppState::new(database.clone())),
            db,
            database,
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
        Account { id, session, token }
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

    async fn change(&self, route: &str, staff: &Account, body: &Value) -> (u16, Value) {
        let mut body = body.clone();
        body["commandId"] = platform_auth::generate_secure_id()[..20].into();
        body["reason"] = "Ticket 7".into();
        let (status, answer) = self.call(route, staff, Some(body)).await;
        let part = if status == 200 { "data" } else { "error" };
        (status, answer[part].clone())
    }

    async fn number(&self, sql: &str) -> i64 {
        self.sql.query_one(sql, &[]).await.unwrap().get(0)
    }

    async fn buy(
        &self,
        player: &Account,
        command: &str,
        price: i32,
        code: Option<&str>,
    ) -> Result<Value, PremiumShopError> {
        self.sql
            .execute(
                "INSERT INTO matrix_progress(user_id,source,points) VALUES ($1,'earlier',120)
             ON CONFLICT DO NOTHING",
                &[&player.id],
            )
            .await
            .unwrap();
        self.database
            .buy_cosmetic(
                player.id,
                &CosmeticPurchaseInput {
                    command_id: command.to_string(),
                    code: "matrix-badge".to_string(),
                    price,
                    promo_code: code.map(str::to_string),
                },
            )
            .await
    }
}

fn with(body: &Value, changes: Value) -> Value {
    let mut body = body.clone();
    for (key, value) in changes.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

const CONFIGURATION: &str = "GET /api/admin/promotions";

/// ACT-018: bounds, step-up and audit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn codes_and_sales_have_bounds() {
    let office = Office::open().await;
    let boss = office.account("Boss", Some("superadmin")).await;
    let master = office.account("Master", Some("game_master")).await;
    let route = "PUT /api/admin/promotions/codes/spring-26";
    let code = json!({
        "kind": "percent", "area": "shop", "percent": 20, "items": ["matrix-badge"],
        "startsAt": now() - 60, "endsAt": now() + 86_400, "maxUses": 5, "active": true,
    });
    assert_eq!(office.change(route, &master, &code).await.0, 403);
    for changes in [
        json!({"percent": 0}),
        json!({"percent": 100}),
        json!({"percent": null}),
        json!({"amount": 5}),
        json!({"kind": "random"}),
        json!({"area": null}),
        json!({"area": "payment"}),
        json!({"items": ["no-such-item"]}),
        json!({"items": []}),
        json!({"endsAt": now() - 120}),
        json!({"endsAt": now() + 900 * 86_400}),
        json!({"startsAt": now() * 1_000, "endsAt": now() * 1_000 + 5}),
        json!({"maxUses": 0}),
        json!({"maxUsesPerPlayer": 6}),
        json!({"unknownField": 1}),
        // An order without money, in each of its forms.
        json!({"area": "payment", "items": null, "allowFree": true}),
        json!({"area": "payment", "items": null, "percent": 100}),
        json!({"area": "payment", "items": null, "percent": 100, "allowFree": true}),
        json!({"kind": "fixed", "percent": null, "amount": 5, "currency": "USD"}),
        json!({"kind": "dark_matter", "percent": null, "area": null, "items": null,
               "amount": 100_001}),
        json!({"kind": "cosmetic", "percent": null, "area": null, "items": null,
               "reward": "nothing"}),
        json!({"kind": "booster", "percent": null, "area": null, "items": null,
               "reward": "pack-elite"}),
    ] {
        let (status, answer) = office
            .change(route, &boss, &with(&code, changes.clone()))
            .await;
        assert_eq!(status, 400, "{changes}: {answer}");
    }
    assert_eq!(
        office
            .change("PUT /api/admin/promotions/codes/a%20b", &boss, &code)
            .await
            .0,
        400
    );
    assert_eq!(
        office.number("SELECT COUNT(*) FROM promotion_codes").await,
        0
    );
    let (status, saved) = office.change(route, &boss, &code).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(
        (&saved["code"], &saved["percent"]),
        (&json!("SPRING-26"), &json!(20))
    );
    let free = with(&code, json!({"percent": 100, "allowFree": true}));
    assert_eq!(office.change(route, &boss, &free).await.0, 200);
    let off = with(&code, json!({"active": false}));
    assert_eq!(office.change(route, &boss, &off).await.0, 200);

    let sales = "POST /api/admin/promotions/sales";
    let sale = json!({
        "type": "cosmetic", "code": "matrix-badge", "price": 300, "stock": 2,
        "startsAt": now() - 60, "endsAt": now() + 3_600, "active": true,
    });
    for changes in [
        json!({"price": 0}),
        json!({"price": 500}),
        json!({"price": -5}),
        json!({"code": "architect-theme"}),
        json!({"type": "chest"}),
        json!({"stock": 0}),
        json!({"currency": "USD"}),
        json!({"type": "pack", "code": "dm-500", "price": 100}),
        json!({"endsAt": now() - 60}),
    ] {
        let (status, answer) = office
            .change(sales, &boss, &with(&sale, changes.clone()))
            .await;
        assert_eq!(status, 400, "{changes}: {answer}");
    }
    let (status, saved) = office.change(sales, &boss, &sale).await;
    assert_eq!(status, 200, "{saved}");
    let edit = format!("PUT /api/admin/promotions/sales/{}", saved["saleId"]);
    for name in ["One", "Two"] {
        let player = office.account(name, None).await;
        office.buy(&player, "command-1", 300, None).await.unwrap();
    }
    assert_eq!(
        office
            .change(&edit, &boss, &with(&sale, json!({"stock": 1})))
            .await,
        (409, json!("stock_below_sold"))
    );
    assert_eq!(
        office
            .change(
                &edit,
                &boss,
                &with(&sale, json!({"code": "comet-avatar", "price": 1}))
            )
            .await,
        (409, json!("sale_of_something_else"))
    );
    assert_eq!(
        office
            .change("PUT /api/admin/promotions/sales/999", &boss, &sale)
            .await
            .0,
        404
    );
    let (_, configuration) = office.call(CONFIGURATION, &boss, None).await;
    assert_eq!(configuration["data"]["sales"][0]["sold"], 2);
    assert_eq!(configuration["data"]["codes"][0]["active"], false);
    assert_eq!(configuration["data"]["attemptsPerHour"], 5);

    // Three saved codes and a sale, each with who and why.
    assert_eq!(
        office
            .number(
                "SELECT COUNT(*) FROM staff_audit_log
                 WHERE action IN ('shop.code', 'shop.sale') AND result = 'done'
                   AND reason = 'Ticket 7' AND after_state IS NOT NULL"
            )
            .await,
        4
    );

    // Without a recent proof nothing changes.
    office
        .sql
        .execute(
            "UPDATE auth_sessions SET second_factor_at = now() - interval '301 seconds',
                    authenticated_at = now() - interval '301 seconds' WHERE session_id = $1",
            &[&boss.session],
        )
        .await
        .unwrap();
    for (route, body) in [(route, &code), (sales, &sale), (edit.as_str(), &sale)] {
        let (status, answer) = office.change(route, &boss, body).await;
        assert_eq!(status, 403, "{route}: {answer}");
        assert_eq!(answer, "step_up_required");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn combat_styles_allow_price_changes_but_keep_their_own_renderer() {
    let office = Office::open().await;
    let boss = office.account("Boss", Some("superadmin")).await;
    let route = "PUT /api/admin/promotions/cosmetics/fleet-pink";
    let item = json!({"kind":"fleet_beam","style":"fleet-pink","name":"Bubblegum Barrage",
        "rarity":"epic","price":900,"matrixLevel":4,"active":true});
    for change in [
        json!({"style":"defense-pink"}),
        json!({"target":"cruiser"}),
        json!({"stockLimit":10}),
    ] {
        assert_eq!(
            office.change(route, &boss, &with(&item, change)).await.0,
            400
        );
    }
    assert_eq!(
        office
            .change(
                "PUT /api/admin/promotions/cosmetics/fleet-orange",
                &boss,
                &item
            )
            .await
            .0,
        400
    );
    assert_eq!(office.change(route, &boss, &item).await.0, 200);
    assert_eq!(office.number("SELECT COUNT(*) FROM cosmetics WHERE code='fleet-pink' AND price=900 AND matrix_level=4").await,1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cosmetics_the_matrix_and_attempts_have_bounds() {
    let office = Office::open().await;
    let boss = office.account("Boss", Some("superadmin")).await;
    let route = "PUT /api/admin/promotions/cosmetics/winter-badge";
    let cosmetic = json!({
        "kind": "badge", "rarity": "rare", "name": "Winter", "style": "winter",
        "price": 400, "active": true,
    });
    for changes in [
        json!({"kind": "weapon"}),
        json!({"rarity": "divine"}),
        json!({"name": " "}),
        json!({"style": "x;background:url(//example.test)"}),
        json!({"price": 0}),
        json!({"price": 1_000_001}),
        json!({"matrixLevel": 11}),
        json!({"stockLimit": 10}),
        json!({"kind":"avatar", "stockLimit":0}),
        json!({"kind":"avatar", "stockLimit":1_000_000_001}),
        json!({"kind":"avatar", "stockUsed":0}),
        json!({"attackBonus": 5}),
    ] {
        let (status, answer) = office
            .change(route, &boss, &with(&cosmetic, changes.clone()))
            .await;
        assert_eq!(status, 400, "{changes}: {answer}");
    }
    let (status, answer) = office.change(route, &boss, &cosmetic).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        office
            .change(route, &boss, &with(&cosmetic, json!({"kind": "avatar"})))
            .await,
        (409, json!("kind_is_fixed"))
    );

    let (_, configuration) = office.call(CONFIGURATION, &boss, None).await;
    let matrix = configuration["data"]["matrix"].clone();
    let route = "PUT /api/admin/promotions/matrix";
    let level = |index: usize, key: &str, value: Value| {
        let mut changed = matrix.clone();
        changed["levels"][index][key] = value;
        changed
    };
    let mut short = matrix.clone();
    short["levels"].as_array_mut().unwrap().pop();
    let mut no_visits = matrix.clone();
    for source in no_visits["sources"].as_array_mut().unwrap() {
        if source["source"] == "visit" {
            source["points"] = 0.into();
        }
    }
    let mut unknown_source = matrix.clone();
    unknown_source["sources"][0]["source"] = "lottery".into();
    for wrong in [
        level(1, "points", json!(10)),
        level(9, "points", json!(10_001)),
        level(0, "cosmetic", json!("nothing")),
        level(1, "booster", json!("officer-commander")),
        short,
        no_visits,
        unknown_source,
    ] {
        let (status, answer) = office.change(route, &boss, &wrong).await;
        assert_eq!(status, 400, "{wrong}: {answer}");
    }
    let changed = level(9, "points", json!(3_000));
    let (status, answer) = office.change(route, &boss, &changed).await;
    assert_eq!(status, 200, "{answer}");
    let (_, configuration) = office.call(CONFIGURATION, &boss, None).await;
    assert_eq!(configuration["data"]["matrix"], changed);

    let route = "PUT /api/admin/promotions/attempts";
    for (limit, expected) in [(0, 400), (101, 400), (3, 200)] {
        let body = json!({"attemptsPerHour": limit});
        assert_eq!(office.change(route, &boss, &body).await.0, expected);
    }
    for (hours, expected) in [(0, 400), (2, 200), (13, 400)] {
        let body = json!({"attemptsPerHour":3,"lockHours":hours,"maxLockHours":12,"lockThreshold":15,"newAccountDays":10});
        assert_eq!(office.change(route, &boss, &body).await.0, expected);
    }
    let player = office.account("Player", None).await;
    let policy = office.database.shop_code_policy(player.id).await.unwrap();
    assert_eq!(policy["lockThreshold"], 15);
    assert_eq!(policy["newAccountDays"], 10);
    for number in 0..4 {
        let expected = if number < 3 {
            "code_unknown"
        } else {
            "too_many_attempts"
        };
        assert_eq!(
            office.database.check_promotion_code(player.id, "NO").await,
            Err(PremiumShopError::Conflict(expected))
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_avatar_refund_never_reopens_a_limited_edition() {
    let office = Office::open().await;
    let boss = office.account("Boss", Some("superadmin")).await;
    let finance = office.account("Finance", Some("finance")).await;
    let player = office.account("Player", None).await;
    let other = office.account("OtherPlayer", None).await;
    let route = "PUT /api/admin/promotions/cosmetics/comet-avatar";
    let mut avatar = json!({"kind":"avatar","name":"Comet","style":"comet-avatar","rarity":"common",
        "price":300,"active":true,"stockLimit":2});
    let (status, body) = office.change(route, &boss, &avatar).await;
    assert_eq!(status, 200, "{body}");
    let request = CosmeticPurchaseInput {
        command_id: "command-1".into(),
        code: "comet-avatar".into(),
        price: 300,
        promo_code: None,
    };
    let first = office
        .database
        .buy_cosmetic(player.id, &request)
        .await
        .unwrap();
    office
        .database
        .buy_cosmetic(other.id, &request)
        .await
        .unwrap();
    let refund = format!(
        "POST /api/admin/shop/purchases/{}/refund",
        first["purchaseId"]
    );
    let (status, body) = office.change(&refund, &finance, &json!({})).await;
    assert_eq!(status, 200, "{body}");
    let second = CosmeticPurchaseInput {
        command_id: "command-2".into(),
        ..request
    };
    assert_eq!(
        office.database.buy_cosmetic(player.id, &second).await,
        Err(PremiumShopError::Conflict("cosmetic_sold_out"))
    );
    avatar["stockLimit"] = json!(1);
    assert_eq!(office.change(route, &boss, &avatar).await.0, 400);
    let (_, config) = office.call(CONFIGURATION, &boss, None).await;
    let item = config["data"]["cosmetics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["code"] == "comet-avatar")
        .unwrap();
    assert_eq!(item["stockLimit"], 2);
    assert_eq!(item["stockUsed"], 2);
    assert_eq!(item["stockRemaining"], 0);
    avatar["stockLimit"] = Value::Null;
    assert_eq!(office.change(route, &boss, &avatar).await.0, 200);
    office
        .database
        .buy_cosmetic(player.id, &second)
        .await
        .unwrap();
}

/// A refund returns what was really paid, once, and takes the cosmetic.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cosmetic_is_refunded_at_the_price_paid() {
    let office = Office::open().await;
    let finance = office.account("Finance", Some("finance")).await;
    let master = office.account("Master", Some("game_master")).await;
    let player = office.account("Player", None).await;
    let balance = "SELECT dark_matter::BIGINT FROM users WHERE username = 'Player'";
    let start = office.number(balance).await;
    office
        .sql
        .batch_execute(
            "INSERT INTO promotion_codes (code, starts_at, ends_at, kind, area, percent)
             VALUES ('HALF', now(), now() + INTERVAL '1 day', 'percent', 'shop', 50)",
        )
        .await
        .unwrap();
    office
        .buy(&player, "command-1", 250, Some("HALF"))
        .await
        .unwrap();
    office
        .database
        .wear_cosmetic(player.id, "matrix-badge")
        .await
        .unwrap();
    office
        .database
        .buy_premium_item(
            player.id,
            &platform_db::PremiumPurchaseInput {
                command_id: "command-2".to_string(),
                item_code: "booster-research".to_string(),
                price: 1_000,
                planet_id: None,
                gift_to: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(office.number(balance).await, start - 1_250);

    let read = format!("GET /api/admin/shop/purchases?userId={}", player.id);
    let (status, listed) = office.call(&read, &finance, None).await;
    assert_eq!(status, 200, "{listed}");
    let purchases = &listed["data"]["purchases"];
    assert_eq!(purchases[0]["refundable"], false);
    assert_eq!(
        (
            &purchases[1]["paid"],
            &purchases[1]["regularPrice"],
            &purchases[1]["promoCode"],
            &purchases[1]["refundable"]
        ),
        (&json!(250), &json!(500), &json!("HALF"), &json!(true))
    );
    let refund = |index: usize| {
        format!(
            "POST /api/admin/shop/purchases/{}/refund",
            purchases[index]["id"]
        )
    };
    let nothing = json!({});
    assert_eq!(office.change(&refund(1), &master, &nothing).await.0, 403);
    assert_eq!(
        office.change(&refund(0), &finance, &nothing).await,
        (409, json!("not_refundable"))
    );
    let worn = || async {
        office
            .database
            .worn_cosmetics(master.id, &[player.id])
            .await
            .unwrap()
            .len()
    };
    assert_eq!(worn().await, 1);
    let profile = format!(
        "SELECT COUNT(*) FROM shown_player_badges({}) u
        JOIN badges b ON b.id=u.badge_id WHERE b.code='matrix-badge'",
        player.id
    );
    assert_eq!(office.number(&profile).await, 1);
    let route = refund(1);
    let (one, other) = tokio::join!(
        office.change(&route, &finance, &nothing),
        office.change(&route, &finance, &nothing)
    );
    let mut statuses = [one.0, other.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409], "{one:?} {other:?}");
    assert_eq!(office.number(balance).await, start - 1_000);
    assert_eq!(worn().await, 0);
    assert_eq!(office.number(&profile).await, 0);
    assert!(office
        .database
        .owned_cosmetics(player.id)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        office
            .number(
                "SELECT COUNT(*) FROM notifications
                 WHERE metadata->>'event' = 'shop_refund' AND metadata->>'darkMatter' = '250'"
            )
            .await,
        1
    );
    // Bought again, at the price of now.
    office.buy(&player, "command-3", 500, None).await.unwrap();
    assert_eq!(office.number(&profile).await, 1);
}
