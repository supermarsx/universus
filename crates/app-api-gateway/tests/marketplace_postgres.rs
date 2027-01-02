//! The marketplace over HTTP. The rules are tested in
//! `platform-db/tests/marketplace_postgres.rs`; this is who gets which answer.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use hyper::body::to_bytes;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tower::ServiceExt;

const LISTINGS: &str = "/api/marketplace/listings";

async fn ok(app: &Router, method: &str, uri: &str, actor: &Actor, body: Option<Value>) -> Value {
    let (status, body) = call(app, method, uri, actor, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {uri}: {body}");
    body["data"].clone()
}

async fn refused(
    app: &Router,
    method: &str,
    uri: &str,
    actor: &Actor,
    body: Option<Value>,
) -> StatusCode {
    let (status, body) = call(app, method, uri, actor, body).await;
    assert_ne!(status, StatusCode::OK, "{method} {uri}: {body}");
    assert_eq!(body["success"], false);
    assert!(body["error"].is_string());
    status
}

async fn trader(db: &TestDatabase, name: &str, position: i32) -> (Actor, i32) {
    let actor = sign_in(db, name, "player").await;
    let client = db.client().await;
    let planet = client
        .query_one(
            "UPDATE planets SET galaxy = 3, system = 77, position = $2,
                 metal = 100000, crystal = 100000, deuterium = 1000000,
                 metal_mine = 0, crystal_mine = 0, deuterium_synthesizer = 0,
                 large_cargo = 10, small_cargo = 10
             WHERE user_id = $1 RETURNING id",
            &[&actor.id, &position],
        )
        .await
        .unwrap()
        .get(0);
    client
        .batch_execute(
            "INSERT INTO research (user_id) SELECT id FROM users ON CONFLICT DO NOTHING;
             UPDATE research SET computer_technology = 20;",
        )
        .await
        .unwrap();
    (actor, planet)
}

fn offer(command: &str, planet: i32) -> Value {
    json!({
        "commandId": command,
        "planetId": planet,
        "offered": { "resource": "metal", "amount": 3000 },
        "wanted": { "resource": "crystal", "amount": 2000 },
        "ships": { "large_cargo": 1 }
    })
}

#[tokio::test]
async fn market_columns_and_filters_apply_across_pages() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (seller, planet) = trader(&db, "Seller", 5).await;
    let (viewer, home) = trader(&db, "Buyer", 6).await;
    let first = ok(&app, "POST", LISTINGS, &seller, Some(offer("one", planet))).await;
    let mut second = offer("two", home);
    second["offered"]["amount"] = json!(3600);
    second["wanted"]["amount"] = json!(1800);
    let last = ok(&app, "POST", LISTINGS, &viewer, Some(second)).await;
    let theirs = &first["listing"]["id"];
    let mine = &last["listing"]["id"];
    for (sort, asc, desc) in [
        ("created", theirs, mine),
        ("seller", mine, theirs),
        ("place", theirs, mine),
        ("offered", theirs, mine),
        ("wanted", mine, theirs),
        ("price", mine, theirs),
        ("expires", theirs, mine),
        ("own", theirs, mine),
    ] {
        for (direction, expected) in [("asc", asc), ("desc", desc)] {
            let uri = format!("{LISTINGS}?pageSize=1&sort={sort}&direction={direction}");
            let data = ok(&app, "GET", &uri, &viewer, None).await;
            assert_eq!(data["total"], 2);
            assert_eq!(&data["listings"][0]["id"], expected, "{uri}");
        }
    }

    let query = "minWanted=2000&maxWanted=2000&minPrice=1000&maxPrice=1000&galaxy=3&system=77&seller=eLL&hideOwn=true&expiresWithin=49";
    let uri = format!("{LISTINGS}?pageSize=1&{query}");
    let data = ok(&app, "GET", &uri, &viewer, None).await;
    assert_eq!(data["total"], 1);
    assert_eq!(&data["listings"][0]["id"], theirs);
    for (filter, count) in [
        ("minWanted=2001", 0),
        ("maxWanted=1800", 1),
        ("minPrice=1001", 0),
        ("maxPrice=750", 1),
        ("galaxy=4", 0),
        ("system=78", 0),
        ("seller=%25", 0),
        ("seller=_", 0),
        ("hideOwn=true", 1),
        ("expiresWithin=1", 0),
    ] {
        let uri = format!("{LISTINGS}?{filter}");
        assert_eq!(
            ok(&app, "GET", &uri, &viewer, None).await["total"],
            count,
            "{uri}"
        );
    }
    for filter in [
        "sort=id",
        "direction=reverse",
        "expiresWithin=0",
        "system=-1",
        "galaxy=0",
        "minPrice=2&maxPrice=1",
        "maxWanted=-1",
        "minWanted=1.5",
        "hideOwn=maybe",
    ] {
        let uri = format!("{LISTINGS}?{filter}");
        assert_eq!(
            refused(&app, "GET", &uri, &viewer, None).await,
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn a_trade_over_http() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (seller, seller_planet) = trader(&db, "Seller", 5).await;
    let (buyer, buyer_planet) = trader(&db, "Buyer", 6).await;
    let (other, _) = trader(&db, "Other", 7).await;

    let order = Some(offer("one", seller_planet));
    let quote_uri = format!("{LISTINGS}/quote");
    let quote = ok(&app, "POST", &quote_uri, &seller, order.clone()).await["quote"].clone();
    assert_eq!(quote["fee"], 300);
    assert!(quote.get("id").is_none());
    assert_eq!(ok(&app, "GET", LISTINGS, &buyer, None).await["total"], 0);
    let listing = ok(&app, "POST", LISTINGS, &seller, order.clone()).await["listing"].clone();
    let again = ok(&app, "POST", LISTINGS, &seller, order).await["listing"].clone();
    assert_eq!(listing, again);
    assert_eq!(listing["fuelReserved"], quote["fuelReserved"]);

    // Strangers see the offer, not the costs of the seller.
    let list = ok(
        &app,
        "GET",
        "/api/marketplace/listings?offered=metal&wanted=crystal",
        &buyer,
        None,
    )
    .await;
    assert_eq!(list["total"], 1);
    let shown = &list["listings"][0];
    assert_eq!(shown["seller"]["username"], "Seller");
    assert_eq!(shown["place"]["position"], 5);
    for hidden in ["fee", "fuelReserved", "ships", "planetId", "buyer"] {
        assert!(shown.get(hidden).is_none(), "{hidden}");
    }

    let uri = format!("{LISTINGS}/{}", listing["id"]);
    let accept = format!("{uri}/accept");
    let order = json!({
        "commandId": "buy", "planetId": buyer_planet, "ships": { "large_cargo": 1 }
    });
    assert_eq!(
        refused(&app, "DELETE", &uri, &buyer, None).await,
        StatusCode::FORBIDDEN
    );
    let own = json!({
        "commandId": "own", "planetId": seller_planet, "ships": { "large_cargo": 1 }
    });
    assert_eq!(
        refused(&app, "POST", &accept, &seller, Some(own)).await,
        StatusCode::CONFLICT
    );
    let quote = ok(
        &app,
        "POST",
        &format!("{uri}/quote"),
        &buyer,
        Some(order.clone()),
    )
    .await["quote"]
        .clone();
    assert!(quote["paymentDelivery"]["fuel"].as_i64().unwrap() > 0);
    assert!(quote["paymentDelivery"].get("fleetId").is_none());
    let trade = ok(&app, "POST", &accept, &buyer, Some(order.clone())).await["listing"].clone();
    assert_eq!(trade["status"], "under_way");
    assert!(trade["goodsDelivery"]["arrivesAt"].is_i64());
    assert!(
        trade["goodsDelivery"].get("fleetId").is_none(),
        "the fleet of the seller"
    );
    let fleet = trade["paymentDelivery"]["fleetId"].as_i64().unwrap();
    let late = json!({
        "commandId": "late", "planetId": buyer_planet, "ships": { "large_cargo": 1 }
    });
    assert_eq!(
        refused(&app, "POST", &accept, &buyer, Some(late)).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        refused(&app, "DELETE", &uri, &seller, None).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        refused(&app, "GET", &uri, &other, None).await,
        StatusCode::NOT_FOUND
    );
    let recall = format!("/api/fleet/{fleet}/recall");
    assert_eq!(
        refused(&app, "POST", &recall, &buyer, None).await,
        StatusCode::BAD_REQUEST
    );
    for actor in [&seller, &buyer] {
        let history = ok(&app, "GET", "/api/marketplace/my-history", actor, None).await;
        assert_eq!(history["transactions"][0]["id"], listing["id"]);
        let open = ok(&app, "GET", "/api/marketplace/my-listings", actor, None).await;
        assert_eq!(open["listings"], json!([]));
    }

    let second = ok(
        &app,
        "POST",
        LISTINGS,
        &seller,
        Some(offer("two", seller_planet)),
    )
    .await["listing"]
        .clone();
    let uri = format!("{LISTINGS}/{}", second["id"]);
    let ended = ok(&app, "DELETE", &uri, &seller, None).await["listing"].clone();
    assert_eq!(ended["status"], "cancelled");
}

#[tokio::test]
async fn what_is_refused_and_how() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (seller, planet) = trader(&db, "Seller", 5).await;
    let mut dear = offer("a", planet);
    dear["wanted"]["amount"] = json!(4001);
    let mut unknown = offer("b", planet);
    unknown["ships"] = json!({ "battleship": 1 });
    let mut old = offer("c", planet);
    old.as_object_mut().unwrap().remove("wanted");
    let mut nameless = offer("", planet);
    nameless["commandId"] = json!("");
    for wrong in [dear, unknown, old, nameless, json!({})] {
        assert_eq!(
            refused(&app, "POST", LISTINGS, &seller, Some(wrong.clone())).await,
            StatusCode::BAD_REQUEST,
            "{wrong}"
        );
    }
    let mut rich = offer("d", planet);
    rich["offered"]["amount"] = json!(200_000);
    rich["wanted"]["amount"] = json!(133_333);
    rich["ships"] = json!({ "large_cargo": 10 });
    assert_eq!(
        refused(&app, "POST", LISTINGS, &seller, Some(rich)).await,
        StatusCode::CONFLICT
    );
    for (uri, expected) in [
        ("/api/marketplace/listings/999", StatusCode::NOT_FOUND),
        ("/api/marketplace/listings/x", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(refused(&app, "GET", uri, &seller, None).await, expected);
    }

    // SEC-009: too many listings in an hour.
    db.client()
        .await
        .execute(
            "UPDATE config_parameters SET current_value = '1'
             WHERE parameter_key = 'marketplace.listings_per_hour'",
            &[],
        )
        .await
        .unwrap();
    ok(&app, "POST", LISTINGS, &seller, Some(offer("e", planet))).await;
    let request = Request::builder()
        .method("POST")
        .uri(LISTINGS)
        .header(header::AUTHORIZATION, format!("Bearer {}", seller.token))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(offer("f", planet).to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let wait = response.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    assert!((3_500..=3_600).contains(&wait), "{wait}");
}

/// FLT-001: only the server launches trade and treasury fleets.
#[tokio::test]
async fn no_route_launches_a_delivery_by_hand() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (player, planet) = trader(&db, "Seller", 5).await;
    trader(&db, "Buyer", 6).await;
    let (mut tried, mut refusals) = (0, 0);
    for rule in app_api_gateway::authorization::ROUTE_AUTHORIZATION
        .iter()
        .filter(|rule| rule.method == "POST")
        .filter(|rule| {
            ["/api/fleet", "/api/acs"]
                .iter()
                .any(|at| rule.path.starts_with(at))
        })
    {
        let uri = rule
            .path
            .split('/')
            .map(|part| if part.starts_with(':') { "1" } else { part })
            .collect::<Vec<_>>()
            .join("/");
        for (mission, kind, position) in [
            ("trade", "planet", 6),
            ("treasury", "expedition_slot", 16),
            ("Treasury", "expedition_slot", 16),
        ] {
            let order = json!({
                "commandId": format!("hand-{tried}"),
                "mission": mission,
                "originPlanetId": planet.to_string(),
                "targetKind": kind,
                "targetGalaxy": 3, "targetSystem": 77, "targetPosition": position,
                "ships": [{ "shipType": "large_cargo", "count": 1 }]
            });
            let request = Request::builder()
                .method("POST")
                .uri(&uri)
                .header(header::AUTHORIZATION, format!("Bearer {}", player.token))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(order.to_string()))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            if ["/api/fleet/send", "/api/fleet/preview"].contains(&uri.as_str()) {
                assert_eq!(
                    response.status(),
                    StatusCode::BAD_REQUEST,
                    "{uri} {mission}"
                );
                let body = to_bytes(response.into_body()).await.unwrap();
                let body = String::from_utf8(body.to_vec()).unwrap();
                assert!(body.contains("cannot be launched directly"), "{body}");
                refusals += 1;
            }
            tried += 1;
        }
    }
    assert_eq!(refusals, 6, "sending and previewing, three times each");
    // All other routes, calculators included, launched nothing either.
    let fleets = db
        .client()
        .await
        .query_one("SELECT COUNT(*) FROM fleets", &[])
        .await
        .unwrap()
        .get::<_, i64>(0);
    assert_eq!(fleets, 0);
}

#[tokio::test]
async fn an_unverified_player_neither_sells_nor_buys() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (seller, seller_planet) = trader(&db, "Seller", 5).await;
    let (buyer, buyer_planet) = trader(&db, "Buyer", 6).await;
    let order = Some(offer("one", seller_planet));
    let listing = ok(&app, "POST", LISTINGS, &seller, order).await["listing"].clone();
    db.client()
        .await
        .execute("UPDATE users SET email_verified = FALSE", &[])
        .await
        .unwrap();
    let accept = json!({
        "commandId": "buy", "planetId": buyer_planet, "ships": { "large_cargo": 1 }
    });
    let uri = format!("{LISTINGS}/{}", listing["id"]);
    let accept_uri = format!("{uri}/accept");
    for (uri, actor, body) in [
        (LISTINGS, &seller, offer("two", seller_planet)),
        (accept_uri.as_str(), &buyer, accept),
    ] {
        let (status, answer) = call(&app, "POST", uri, actor, Some(body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert_eq!(answer["code"], "email_unverified");
    }
    // Taking back what was offered before stays possible.
    ok(&app, "DELETE", &uri, &seller, None).await;
}

#[tokio::test]
async fn reviewed_auto_match_posts_or_accepts_once_and_never_switches_after_quote() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let (anna, origin) = trader(&db, "Anna", 2).await;
    let (ben, other) = trader(&db, "Ben", 3).await;
    let endpoint = format!("{LISTINGS}/auto-match");
    let quote = format!("{endpoint}/quote");
    let mut sell = offer("publish", origin);
    let mut buy = offer("seek", other);
    buy["offered"] = sell["wanted"].clone();
    buy["wanted"] = sell["offered"].clone();
    let review = |input: &mut Value, answer: &Value| {
        for key in ["maxFuel", "maxFee", "expectedListingId"] {
            input[key] = answer[key].clone();
        }
    };
    let before = ok(&app, "POST", &quote, &ben, Some(buy.clone())).await;
    assert_eq!(before["matched"], false);
    review(&mut buy, &before);
    assert_eq!(
        refused(&app, "POST", &endpoint, &anna, Some(sell.clone())).await,
        StatusCode::BAD_REQUEST
    );
    let preview = ok(&app, "POST", &quote, &anna, Some(sell.clone())).await;
    assert_eq!(preview["expectedListingId"], 0);
    assert!(preview["listing"].get("id").is_none());
    assert_eq!(preview["listing"]["fuelReserved"], preview["maxFuel"]);
    assert_eq!(preview["listing"]["fee"], preview["maxFee"]);
    review(&mut sell, &preview);
    let posted = ok(&app, "POST", &endpoint, &anna, Some(sell.clone())).await;
    assert_eq!(posted["listing"]["status"], "open");
    assert_eq!(posted, ok(&app, "POST", &endpoint, &anna, Some(sell)).await);
    // A listing appeared between quote and confirmation. Do not silently buy it.
    assert_eq!(
        refused(&app, "POST", &endpoint, &ben, Some(buy.clone())).await,
        StatusCode::CONFLICT
    );
    let preview = ok(&app, "POST", &quote, &ben, Some(buy.clone())).await;
    assert_eq!(preview["matched"], true);
    assert_eq!(preview["expectedListingId"], posted["listing"]["id"]);
    assert_eq!(preview["maxFee"], 0);
    assert_eq!(
        preview["listing"]["paymentDelivery"]["fuel"],
        preview["maxFuel"]
    );
    assert!(preview["listing"]["paymentDelivery"]
        .get("fleetId")
        .is_none());
    review(&mut buy, &preview);
    let mut under = buy.clone();
    under["maxFuel"] = json!(0);
    assert_eq!(
        refused(&app, "POST", &endpoint, &ben, Some(under)).await,
        StatusCode::CONFLICT
    );
    let check = ok(&app, "GET", LISTINGS, &ben, None).await;
    assert_eq!(check["total"], 1);
    let (one, two) = tokio::join!(
        ok(&app, "POST", &endpoint, &ben, Some(buy.clone())),
        ok(&app, "POST", &endpoint, &ben, Some(buy.clone()))
    );
    assert_eq!(one, two);
    assert_eq!(one["listing"]["status"], "under_way");
    assert_eq!(one["listing"]["id"], posted["listing"]["id"]);
    assert_eq!(one["listing"]["buyer"]["userId"], ben.id);
    buy["offered"]["amount"] = json!(2001);
    assert_eq!(
        refused(&app, "POST", &endpoint, &ben, Some(buy)).await,
        StatusCode::CONFLICT
    );
    let counts = db
        .client()
        .await
        .query_one(
            "SELECT (SELECT count(*) FROM market_listings),(SELECT count(*) FROM fleets)",
            &[],
        )
        .await
        .unwrap();
    assert_eq!((counts.get::<_, i64>(0), counts.get::<_, i64>(1)), (1, 2));
}
