//! Which clicks on an ad count (ADS-012).

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use axum::Router;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in, Actor};
use tokio_postgres::Client;

const ADS: &str = "
    UPDATE ad_settings SET enabled = TRUE, link_hosts = '{shop.example.com}';
    UPDATE ad_placements SET enabled = TRUE;
    INSERT INTO ad_campaigns (name, enabled, starts_at, placements, text_language, title, action,
                              link_url, link_host)
    VALUES ('House', TRUE, now() - INTERVAL '1 hour', '{sidebar,footer}', 'en-US', 'Shirts', 'Look',
            'https://shop.example.com/', 'shop.example.com');";

async fn view(app: &Router, player: &Actor) -> Value {
    let body = json!({ "page": "overview", "placement": "sidebar", "language": "en-US" });
    let (status, ad) = call(app, "POST", "/api/ads/slots", player, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{ad}");
    ad["data"].clone()
}

/// Always answered with 200: whether it counted is no business of the player.
async fn click(app: &Router, player: &Actor, ad: &Value, placement: &str) {
    let mut body = json!({ "campaign": ad["campaign"], "placement": placement });
    if ad["view"].is_string() {
        body["view"] = ad["view"].clone();
    }
    let (status, answer) = call(app, "POST", "/api/ads/clicks", player, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"], Value::Null);
}

async fn clicked(client: &Client) -> i64 {
    client
        .query_one(
            "SELECT COALESCE(SUM(clicked), 0)::BIGINT FROM ad_counts",
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

async fn refused(client: &Client) -> i64 {
    client
        .query_one(
            "SELECT COALESCE(SUM(clicks_refused), 0)::BIGINT FROM ad_counts",
            &[],
        )
        .await
        .unwrap()
        .get(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_click_counts_once_for_a_view_the_player_really_had() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let client = db.client().await;
    client.batch_execute(ADS).await.unwrap();
    let viewer = sign_in(&db, "Viewer", "player").await;
    let other = sign_in(&db, "Other", "player").await;

    let ad = view(&app, &viewer).await;
    // Somebody who never saw it, without and with the id of the view.
    let bare = json!({ "campaign": ad["campaign"] });
    for _ in 0..5 {
        click(&app, &other, &bare, "sidebar").await;
    }
    assert_eq!(clicked(&client).await, 0, "never seen");
    click(&app, &other, &ad, "sidebar").await;
    assert_eq!(clicked(&client).await, 0, "the view of another player");
    click(&app, &viewer, &ad, "footer").await;
    assert_eq!(clicked(&client).await, 0, "another place");

    // The same request again, also at once.
    tokio::join!(
        click(&app, &viewer, &ad, "sidebar"),
        click(&app, &viewer, &ad, "sidebar"),
        click(&app, &viewer, &ad, "sidebar")
    );
    assert_eq!(clicked(&client).await, 1, "once per view");
    assert_eq!(refused(&client).await, 9);

    // Too late.
    let late = view(&app, &viewer).await;
    client
        .execute(
            "UPDATE ad_views SET shown_at = shown_at - INTERVAL '61 minutes' WHERE id::TEXT = $1",
            &[&late["view"].as_str().unwrap()],
        )
        .await
        .unwrap();
    click(&app, &viewer, &late, "sidebar").await;
    assert_eq!((clicked(&client).await, refused(&client).await), (1, 10));

    // At most three a day for one player and campaign.
    for _ in 0..4 {
        let ad = view(&app, &viewer).await;
        click(&app, &viewer, &ad, "sidebar").await;
    }
    assert_eq!((clicked(&client).await, refused(&client).await), (3, 12));
    let seen = view(&app, &other).await;
    click(&app, &other, &seen, "sidebar").await;
    assert_eq!(clicked(&client).await, 4, "another player has an own limit");

    // An unknown campaign is no error either, and is counted nowhere.
    click(&app, &viewer, &json!({ "campaign": 999_999 }), "sidebar").await;
    assert_eq!((clicked(&client).await, refused(&client).await), (4, 12));
}
