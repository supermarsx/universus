//! Cosmetics, codes, sales and the Matrix through the public routes.

#[path = "support/signed_in.rs"]
mod signed_in;

use std::sync::Arc;

use adapter_provider_payments::fake::FakeStripe;
use adapter_provider_payments::Gateways;
use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::http::StatusCode;
use axum::{Extension, Router};
use platform_db::{ShardConnection, ShardRouter};
use platform_testkit::{TestDatabase, TestServer};
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};

const CODES: &str = "INSERT INTO promotion_codes
        (code, starts_at, ends_at, kind, area, percent, amount, is_public, max_uses)
     VALUES ('GIFT', now(), now() + INTERVAL '1 day', 'dark_matter', NULL, NULL, 100, TRUE, 1),
            ('HALF', now(), now() + INTERVAL '1 day', 'percent', 'shop', 50, NULL, FALSE, NULL),
            ('HALF-AGAIN', now(), now() + INTERVAL '1 day', 'percent', 'shop', 50, NULL, FALSE, NULL),
            ('LATE', now() - INTERVAL '2 days', now() - INTERVAL '1 day', 'percent', 'shop', 50,
             NULL, TRUE, NULL),
            ('MONEY', now(), now() + INTERVAL '1 day', 'percent', 'payment', 50, NULL, FALSE,
             NULL)";

async fn get(app: &Router, player: &Actor, path: &str) -> Value {
    let (status, body) = call(app, "GET", path, player, None).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    body["data"].clone()
}

/// The status, and the data or the code of the refusal.
async fn post(app: &Router, player: &Actor, path: &str, body: Value) -> (u16, Value) {
    let (status, body) = call(app, "POST", path, player, Some(body)).await;
    let part = if status == StatusCode::OK {
        "data"
    } else {
        "code"
    };
    (status.as_u16(), body[part].clone())
}

async fn enhanced(app: &Router, player: &Actor, path: &str, body: Value) -> (u16, Value) {
    post(app, player, &format!("/api/shop-enhanced/{path}"), body).await
}

fn find<'a>(list: &'a Value, code: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["code"] == code)
        .unwrap_or_else(|| panic!("{code} in {list}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn combat_styles_are_owned_and_equipped_independently() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let sql = db.client().await;
    let owner = sign_in(&db, "Owner", "player").await;
    let other = sign_in(&db, "Viewer", "player").await;
    let wear = "my-cosmetics/wear";
    let off = "my-cosmetics/take-off";
    let me = "/api/users/me";
    let catalogue = get(&app, &owner, "/api/shop-enhanced/cosmetics").await;
    assert_eq!(get(&app, &owner, me).await["combatStyles"], json!({}));
    let buy = json!({"commandId":"buy-fleet-pink","cosmetic":"fleet-pink","price":850});
    assert_eq!(
        enhanced(&app, &owner, "purchases", buy.clone()).await,
        (409, json!("matrix_level_too_low"))
    );
    sql.execute(
        "INSERT INTO matrix_progress(user_id,source,points) VALUES ($1,'earlier',250)",
        &[&owner.id],
    )
    .await
    .unwrap();
    assert_eq!(enhanced(&app, &owner, "purchases", buy).await.0, 200);
    sql.execute("INSERT INTO player_cosmetics(user_id,cosmetic_code,kind,source)
                 SELECT $1,code,kind,'promotion' FROM cosmetics WHERE
                   code IN ('fleet-green','defense-pink','defense-green','dome-pink','dome-green','neon-fleet-trail','solar-foundry')",
                 &[&owner.id]).await.unwrap();
    assert_eq!(
        enhanced(&app, &owner, wear, json!({"cosmetic":"neon-fleet-trail"}))
            .await
            .0,
        200
    );
    assert_eq!(
        enhanced(&app, &owner, wear, json!({"cosmetic":"solar-foundry"}))
            .await
            .0,
        200
    );
    assert_eq!(
        get(&app, &owner, me).await["visualStyles"],
        json!({"ship_skin":"neon-fleet-trail","building_skin":"solar-foundry"})
    );
    assert_eq!(get(&app, &other, me).await["visualStyles"], json!({}));
    for color in ["pink", "green"] {
        let mut worn = json!({});
        for (prefix, kind, price, level) in [
            ("fleet", "fleet_beam", 850, 3),
            ("defense", "defense_beam", 750, 2),
            ("dome", "dome_shield", 1200, 4),
        ] {
            let code = format!("{prefix}-{color}");
            let item = find(&catalogue, &code);
            assert_eq!(item["kind"], kind);
            assert_eq!(item["style"], code);
            assert_eq!(item["target"], Value::Null);
            assert_eq!(item["price"], price);
            assert_eq!(item["matrixLevel"], level);
            let body = json!({"cosmetic":code});
            assert_eq!(enhanced(&app, &other, wear, body.clone()).await.0, 404);
            assert_eq!(enhanced(&app, &owner, wear, body).await.0, 200);
            worn[kind] = json!(code);
        }
        assert_eq!(get(&app, &owner, me).await["combatStyles"], worn);
        assert_eq!(get(&app, &other, me).await["combatStyles"], json!({}));
    }
    assert_eq!(
        enhanced(&app, &owner, off, json!({"kind":"effect"}))
            .await
            .0,
        400
    );
    assert_eq!(
        enhanced(&app, &owner, off, json!({"kind":"defense_beam"}))
            .await
            .0,
        200
    );
    assert_eq!(
        get(&app, &owner, me).await["combatStyles"],
        json!({"fleet_beam":"fleet-green","dome_shield":"dome-green"})
    );
    for kind in ["fleet_beam", "dome_shield"] {
        assert_eq!(
            enhanced(&app, &owner, off, json!({"kind":kind})).await.0,
            200
        );
    }
    assert_eq!(get(&app, &owner, me).await["combatStyles"], json!({}));
    let owned = get(&app, &owner, "/api/shop-enhanced/my-cosmetics").await;
    assert_eq!(find(&owned, "neon-fleet-trail")["worn"], true);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn limited_avatars_show_the_last_copy_and_refuse_the_next_purchase() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let buyer = sign_in(&db, "Buyer", "player").await;
    let viewer = sign_in(&db, "Viewer", "player").await;
    let path = "/api/shop-enhanced/cosmetics";
    let original = get(&app, &buyer, path).await;
    let item = find(&original, "comet-avatar");
    assert_eq!(item.get("stockLimit"), Some(&Value::Null));
    assert_eq!(item.get("stockRemaining"), Some(&Value::Null));
    db.client()
        .await
        .execute(
            "UPDATE cosmetics SET stock_limit=1 WHERE code='comet-avatar'",
            &[],
        )
        .await
        .unwrap();
    let before = get(&app, &buyer, path).await;
    assert_eq!(find(&before, "comet-avatar")["stockRemaining"], 1);
    let buy = json!({"commandId":"command-1","cosmetic":"comet-avatar","price":300});
    let (status, answer) = enhanced(&app, &buyer, "purchases", buy.clone()).await;
    assert_eq!(status, 200, "{answer}");
    let after = get(&app, &viewer, path).await;
    let item = find(&after, "comet-avatar");
    assert_eq!(item["stockLimit"], 1);
    assert_eq!(item["stockUsed"], 1);
    assert_eq!(item["stockRemaining"], 0);
    assert_eq!(
        enhanced(&app, &viewer, "purchases", buy).await,
        (409, json!("cosmetic_sold_out"))
    );
    let owned = get(&app, &buyer, "/api/shop-enhanced/my-cosmetics").await;
    assert_eq!(find(&owned, "comet-avatar")["stockRemaining"], 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn from_the_code_to_the_worn_cosmetic() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
    let app = router(&db);
    let buyer = sign_in(&db, "Buyer", "player").await;
    let viewer = sign_in(&db, "Viewer", "player").await;
    sql.batch_execute(CODES).await.unwrap();
    sql.batch_execute(
        "INSERT INTO shop_sales (target_kind, target_code, price, starts_at, ends_at, stock)
         VALUES ('item', 'booster-research', 600, now(), now() + INTERVAL '1 hour', 3)",
    )
    .await
    .unwrap();

    let public = get(&app, &buyer, "/api/shop-enhanced/promotions").await;
    assert_eq!(public.as_array().unwrap().len(), 1, "{public}");
    assert_eq!(public[0]["promoCode"], "GIFT");

    for (code, expected) in [
        ("WELCOME10", "code_unknown"),
        ("LATE", "code_expired"),
        ("HALF", "discount_needs_a_purchase"),
    ] {
        let body = json!({"commandId": "command-0", "promoCode": code});
        assert_eq!(
            enhanced(&app, &buyer, "promotions/redeem", body).await,
            (409, json!(expected))
        );
    }
    let gift = json!({"commandId": "command-1", "promoCode": "gift"});
    let (status, answer) = enhanced(&app, &buyer, "promotions/redeem", gift.clone()).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        enhanced(&app, &viewer, "promotions/redeem", gift).await,
        (409, json!("code_used_up"))
    );

    let (status, checked) = enhanced(
        &app,
        &buyer,
        "promotions/validate",
        json!({"promoCode": "HALF"}),
    )
    .await;
    assert_eq!(status, 200, "{checked}");
    let badge = find(&checked["prices"], "matrix-badge");
    assert_eq!(
        (&badge["regularPrice"], &badge["price"]),
        (&json!(500), &json!(250))
    );
    let buy = |command: &str, price: i32| {
        json!({"commandId": command, "cosmetic": "matrix-badge", "price": price,
               "promoCode": "HALF"})
    };
    assert_eq!(
        enhanced(&app, &buyer, "purchases", buy("command-2", 250)).await,
        (409, json!("matrix_level_too_low"))
    );
    sql.execute(
        "INSERT INTO matrix_progress(user_id,source,points) VALUES ($1,'earlier',120)",
        &[&buyer.id],
    )
    .await
    .unwrap();
    assert_eq!(
        enhanced(&app, &buyer, "purchases", buy("command-2", 500)).await,
        (409, json!("price_changed"))
    );
    let (status, bought) = enhanced(&app, &buyer, "purchases", buy("command-2", 250)).await;
    assert_eq!(status, 200, "{bought}");
    assert_eq!(
        enhanced(&app, &buyer, "purchases", buy("command-3", 250)).await,
        (409, json!("already_owned"))
    );
    let shop = get(&app, &buyer, "/api/shop-enhanced/cosmetics").await;
    assert_eq!(find(&shop, "matrix-badge")["owned"], true);
    assert_eq!(find(&shop, "comet-avatar")["owned"], false);

    let worn = format!("/api/shop-enhanced/worn?players={},{}", buyer.id, viewer.id);
    assert_eq!(get(&app, &viewer, &worn).await, json!([]));
    let (status, _) = enhanced(
        &app,
        &buyer,
        "my-cosmetics/wear",
        json!({"cosmetic": "matrix-badge"}),
    )
    .await;
    assert_eq!(status, 200);
    let seen = get(&app, &viewer, &worn).await;
    assert_eq!(seen[0]["playerId"], buyer.id);
    assert_eq!(seen[0]["code"], "matrix-badge");
    let owned = get(&app, &buyer, "/api/shop-enhanced/my-cosmetics").await;
    assert_eq!(owned[0]["worn"], true);
    let (status, _) = enhanced(
        &app,
        &buyer,
        "my-cosmetics/take-off",
        json!({"kind": "badge"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(get(&app, &viewer, &worn).await, json!([]));
    let (status, _) = call(
        &app,
        "GET",
        "/api/shop-enhanced/worn?players=1,x",
        &viewer,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // The booster on sale, in the shop as it was.
    let view = get(&app, &buyer, "/api/shop").await;
    assert!(view["travel"]["universeSpeed"].as_i64().unwrap() > 0);
    assert!(view["travel"]["fleetSpeedMilli"].as_i64().unwrap() > 0);
    let item = find(&view["items"], "booster-research");
    assert_eq!(
        (&item["price"], &item["regularPrice"], &item["stockLeft"]),
        (&json!(600), &json!(1_000), &json!(3))
    );
    assert!(find(&view["items"], "booster-building")["regularPrice"].is_null());
    let sales = get(&app, &buyer, "/api/shop-enhanced/flash-sales").await;
    assert_eq!(sales[0]["code"], "booster-research");
    // The old price is refused; a code that gives less than the sale counts.
    let order = |price: i32, code: Value| {
        json!({"commandId": "command-5", "item": "booster-research", "price": price,
               "promoCode": code})
    };
    assert_eq!(
        post(
            &app,
            &buyer,
            "/api/shop/purchases",
            order(1_000, json!(null))
        )
        .await,
        (409, json!("price_changed"))
    );
    let (status, bought) = post(
        &app,
        &buyer,
        "/api/shop/purchases",
        order(500, json!("HALF-AGAIN")),
    )
    .await;
    assert_eq!((status, &bought["paid"]), (200, &json!(500)), "{bought}");

    // The Matrix.
    for _ in 0..2 {
        let (status, progress) = enhanced(&app, &viewer, "matrix/visit", json!({})).await;
        assert_eq!((status, &progress["points"]), (200, &json!(10)));
    }
    for _ in 0..2 {
        let (status, _) = enhanced(&app, &viewer, "matrix/claim", json!({"level": 1})).await;
        assert_eq!(status, 200);
    }
    assert_eq!(
        enhanced(&app, &viewer, "matrix/claim", json!({"level": 2})).await,
        (409, json!("level_not_reached"))
    );
    let progress = get(&app, &viewer, "/api/shop-enhanced/matrix/progress").await;
    assert_eq!(progress["levels"][0]["claimed"], true);
    assert_eq!(progress["levels"][1]["reached"], false);
    assert_eq!(
        get(&app, &viewer, "/api/shop-enhanced/my-cosmetics")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Guessing ends.
    let guess = || {
        enhanced(
            &app,
            &viewer,
            "promotions/validate",
            json!({"promoCode": "GUESS"}),
        )
    };
    let mut last = (0, Value::Null);
    for _ in 0..11 {
        last = guess().await;
    }
    assert_eq!(last, (429, json!("too_many_attempts")));

    sql.batch_execute("UPDATE users SET email_verified = FALSE")
        .await
        .unwrap();
    for (path, body) in [
        ("purchases", buy("command-7", 250)),
        (
            "promotions/redeem",
            json!({"commandId": "command-8", "promoCode": "HALF"}),
        ),
    ] {
        assert_eq!(
            enhanced(&app, &buyer, path, body).await,
            (403, json!("email_unverified"))
        );
    }

    // A database that does not answer is not an empty shop.
    sql.batch_execute("ALTER TABLE cosmetics RENAME TO cosmetics_gone")
        .await
        .unwrap();
    let (status, _) = call(&app, "GET", "/api/shop-enhanced/cosmetics", &buyer, None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn codes_and_sales_on_payments() {
    let db = TestDatabase::create().await;
    let sql = db.client().await;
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
    let app = router(&db).layer(Extension(Arc::new(gateways)));
    let buyer = sign_in(&db, "Buyer", "player").await;
    sql.batch_execute(CODES).await.unwrap();
    sql.batch_execute(
        "INSERT INTO shop_sales (target_kind, target_code, currency, price, starts_at, ends_at)
         VALUES ('pack', 'dm-500', 'USD', 200, now(), now() + INTERVAL '1 hour')",
    )
    .await
    .unwrap();
    let offer = get(&app, &buyer, "/api/payments/offer").await;
    let price = &offer["packs"][0]["prices"][0];
    assert_eq!(
        (&price["amountMinor"], &price["regular"]["amountMinor"]),
        (&json!(200), &json!(299))
    );
    let order = |command: &str, code: Value, shown: Value| {
        json!({
            "commandId": command, "pack": "dm-500", "currency": "USD", "provider": "stripe",
            "country": "PT", "acceptTerms": true, "acceptImmediateDelivery": true,
            "confirmAge": true, "locale": "pt-PT", "promoCode": code, "shownAmountMinor": shown,
        })
    };
    for (code, shown, refusal) in [
        (json!(null), json!(299), "price_changed"),
        (json!("HALF"), json!(null), "code_not_applicable"),
        (json!("NOTHING"), json!(null), "code_unknown"),
    ] {
        assert_eq!(
            post(
                &app,
                &buyer,
                "/api/payments/orders",
                order("command-1", code, shown)
            )
            .await,
            (409, json!(refusal))
        );
    }
    let (status, placed) = post(
        &app,
        &buyer,
        "/api/payments/orders",
        order("command-1", json!("money"), json!(null)),
    )
    .await;
    assert_eq!(status, 200, "{placed}");
    let paid = placed["order"]["price"]["amountMinor"].as_i64().unwrap();
    assert!((149..=150).contains(&paid), "{paid}: half of 2.99");
}

/// The catalogue, the codes and what players own are those of their shard,
/// also when the account numbers are the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_shards_never_mix() {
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
    second.number_like(&first).await;
    let app = build_router_with_dependencies(
        "shop-test",
        Some(first.database()),
        AccountRepository::sharded(shards.clone()),
    );
    let one = sign_in(&first, "One", "player").await;
    let two = sign_in(&second, "Two", "player").await;
    assert_eq!(one.id, two.id);
    let first_sql = first.client().await;
    for (client, id) in [(&first_sql, one.id), (&second.client().await, two.id)] {
        client
            .execute(
                "INSERT INTO matrix_progress(user_id,source,points) VALUES ($1,'earlier',120)",
                &[&id],
            )
            .await
            .unwrap();
    }
    first_sql.batch_execute(CODES).await.unwrap();
    first_sql
        .batch_execute(
            "INSERT INTO shop_sales (target_kind, target_code, price, starts_at, ends_at)
             VALUES ('cosmetic', 'matrix-badge', 200, now(), now() + INTERVAL '1 hour')",
        )
        .await
        .unwrap();

    let gift = json!({"commandId": "command-1", "promoCode": "GIFT"});
    assert_eq!(
        enhanced(&app, &two, "promotions/redeem", gift.clone()).await,
        (409, json!("code_unknown"))
    );
    assert_eq!(enhanced(&app, &one, "promotions/redeem", gift).await.0, 200);
    let buy = json!({"commandId": "command-2", "cosmetic": "matrix-badge", "price": 200});
    assert_eq!(
        enhanced(&app, &two, "purchases", buy.clone()).await,
        (409, json!("price_changed"))
    );
    assert_eq!(enhanced(&app, &one, "purchases", buy).await.0, 200);
    let wear = json!({"cosmetic": "matrix-badge"});
    assert_eq!(enhanced(&app, &one, "my-cosmetics/wear", wear).await.0, 200);
    let worn = format!("/api/shop-enhanced/worn?players={},{}", one.id, two.id);
    assert_eq!(get(&app, &one, &worn).await.as_array().unwrap().len(), 1);
    assert_eq!(get(&app, &two, &worn).await, json!([]));
    assert_eq!(
        get(&app, &two, "/api/shop-enhanced/my-cosmetics").await,
        json!([])
    );
    assert_eq!(
        get(&app, &two, "/api/shop-enhanced/flash-sales").await,
        json!([])
    );
}

#[tokio::test]
async fn flexible_shop_reprices_and_confirms_exact_spend_before_delivery() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let player = sign_in(&db, "FlexPlayer", "player").await;
    let sql = db.client().await;
    let preview = "/api/shop/quote";
    let buy = "/api/shop/custom-purchases";
    let officer = json!({"item":"officer-commander","days":1});
    let shop = get(&app, &player, "/api/shop").await;
    assert_eq!(shop["flexShop"]["officers"], false);
    assert_eq!(
        post(&app, &player, preview, officer.clone()).await,
        (409, json!("paid_boosts_disabled"))
    );
    let planet: i32 = sql
        .query_one("SELECT id FROM planets WHERE user_id=$1", &[&player.id])
        .await
        .unwrap()
        .get(0);
    sql.batch_execute(r#"UPDATE universes SET game_settings=game_settings||'{"flex_shop.officers":"true","flex_shop.boosters":"true","flex_shop.packs":"true"}'::jsonb WHERE id=1"#).await.unwrap();
    let (status, quote) = post(&app, &player, preview, officer.clone()).await;
    assert_eq!(status, 200, "{quote}");
    assert_eq!(quote["price"], 1072);
    assert_eq!(quote["balance"], shop["balance"]);
    let mut order = officer.clone();
    order["commandId"] = json!("flex-commander");
    order["quoteId"] = quote["quoteId"].clone();
    order["price"] = json!(1071);
    assert_eq!(
        post(&app, &player, buy, order.clone()).await,
        (409, json!("price_changed"))
    );
    order["price"] = quote["price"].clone();
    let paid = post(&app, &player, buy, order.clone()).await;
    assert_eq!(paid.0, 200, "{paid:?}");
    assert_eq!(post(&app, &player, buy, order.clone()).await, paid);
    order["days"] = json!(2);
    assert_eq!(
        post(&app, &player, buy, order).await,
        (409, json!("command_id_reused"))
    );
    assert_eq!(
        post(
            &app,
            &player,
            "/api/shop/purchases",
            json!({"item":"officer-commander","price":5000,"commandId":"flex-commander"})
        )
        .await,
        (409, json!("command_id_reused"))
    );
    assert_eq!(
        post(
            &app,
            &player,
            preview,
            json!({"item":"booster-building","days":0})
        )
        .await
        .0,
        400
    );
    assert_eq!(
        post(
            &app,
            &player,
            preview,
            json!({"item":"booster-building","days":1,"promoCode":"HALF"})
        )
        .await
        .0,
        400
    );
    let pack = json!({"item":"pack-starter","planetId":planet});
    let (status, q) = post(&app, &player, preview, pack.clone()).await;
    assert_eq!(status, 200, "{q}");
    assert_eq!(q["price"], paid.1["balance"]);
    let confirm = |q: &Value| json!({"item":"pack-starter","planetId":planet,"commandId":"flex-pack","price":q["price"],"quoteId":q["quoteId"]});
    sql.execute("INSERT INTO dark_matter_ledger(universe_id,user_id,amount,balance_after,kind) VALUES(1,$1,20,0,'test')",&[&player.id]).await.unwrap();
    assert_eq!(
        post(&app, &player, buy, confirm(&q)).await,
        (409, json!("price_changed"))
    );
    let (_, fresh) = post(&app, &player, preview, pack.clone()).await;
    sql.batch_execute("UPDATE config_parameters SET current_value='none' WHERE parameter_key='gameplay.paid_boosts'").await.unwrap();
    assert_eq!(
        post(&app, &player, buy, confirm(&fresh)).await,
        (409, json!("paid_boosts_disabled"))
    );
    sql.batch_execute("UPDATE config_parameters SET current_value='all' WHERE parameter_key='gameplay.paid_boosts'").await.unwrap();
    let before: i64 = sql
        .query_one("SELECT metal FROM planets WHERE id=$1", &[&planet])
        .await
        .unwrap()
        .get(0);
    let receipt = post(&app, &player, buy, confirm(&fresh)).await;
    assert_eq!(receipt.0, 200, "{receipt:?}");
    assert_eq!(receipt.1["balance"], 0);
    assert_eq!(post(&app, &player, buy, confirm(&fresh)).await, receipt);
    let after: i64 = sql
        .query_one("SELECT metal FROM planets WHERE id=$1", &[&planet])
        .await
        .unwrap()
        .get(0);
    assert!(after - before >= fresh["resources"]["metal"].as_i64().unwrap());
    assert_eq!(
        sql.query_one(
            "SELECT count(*) FROM premium_purchases WHERE user_id=$1",
            &[&player.id]
        )
        .await
        .unwrap()
        .get::<_, i64>(0),
        2
    );
}
