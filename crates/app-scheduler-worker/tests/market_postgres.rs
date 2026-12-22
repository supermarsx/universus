//! The marketplace over HTTP with the real scheduler program: a trade is
//! delivered, and an expired listing is returned, without anyone looking at it.

mod support;

use platform_testkit::TestDatabase;
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use support::{finish_phase, serve_gateway, Player};
use tokio_postgres::Client;

async fn stock_of(client: &Client, planet_id: i32) -> (i64, i64, i64) {
    let row = client
        .query_one(
            "SELECT metal::BIGINT, crystal::BIGINT, large_cargo::BIGINT
             FROM planets WHERE id = $1",
            &[&planet_id],
        )
        .await
        .unwrap();
    (row.get(0), row.get(1), row.get(2))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_scheduler_delivers_a_trade_and_returns_an_expired_listing() {
    let db = TestDatabase::create().await;
    let client = db.client().await;
    let base = serve_gateway(&db).await;
    let seller = Player::register(&base, &client, "Seller").await;
    let buyer = Player::register(&base, &client, "Buyer").await;
    client
        .batch_execute(
            "UPDATE planets SET metal = 100000, crystal = 100000, deuterium = 10000000,
                    large_cargo = 5, metal_mine = 0, crystal_mine = 0,
                    deuterium_synthesizer = 0, last_resource_update = clock_timestamp();
             INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 5;",
        )
        .await
        .unwrap();
    let ships = json!({ "large_cargo": 1 });
    let offer = |command: &str| {
        json!({
            "commandId": command, "planetId": seller.planet_id, "ships": ships,
            "offered": { "resource": "metal", "amount": 3000 },
            "wanted": { "resource": "crystal", "amount": 2000 }
        })
    };
    let sold = seller
        .order("/api/marketplace/listings", &offer("sold"))
        .await["listing"]["id"]
        .clone();
    let unsold = seller
        .order("/api/marketplace/listings", &offer("unsold"))
        .await["listing"]["id"]
        .clone();
    let order = json!({ "commandId": "buy", "planetId": buyer.planet_id, "ships": ships });
    let accept = format!("/api/marketplace/listings/{sold}/accept");
    buyer.order(&accept, &order).await;
    let before = stock_of(&client, buyer.planet_id).await;
    assert_eq!(before, (100_000, 98_000, 4), "nothing has arrived");

    client
        .batch_execute(
            "UPDATE market_listings SET created_at = created_at - INTERVAL '3 days',
                 expires_at = expires_at - INTERVAL '3 days' WHERE status = 'open'",
        )
        .await
        .unwrap();
    finish_phase(&db, &client).await;
    let state = |id: Value| {
        let seller = &seller;
        async move {
            seller
                .data(&format!("/api/marketplace/listings/{id}"))
                .await["listing"]["status"]
                .clone()
        }
    };
    assert_eq!(state(sold).await, "completed");
    assert_eq!(state(unsold.clone()).await, "expired");
    assert_eq!(
        stock_of(&client, buyer.planet_id).await,
        (103_000, 98_000, 4)
    );
    finish_phase(&db, &client).await;
    assert_eq!(
        stock_of(&client, seller.planet_id).await,
        (96_700, 102_000, 5),
        "3000 sold, 300 fee, and the ships of both listings"
    );
    let uri = format!("/api/marketplace/listings/{unsold}");
    let (status, _) = seller.send(Method::DELETE, &uri, &json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "it has ended already");
}
