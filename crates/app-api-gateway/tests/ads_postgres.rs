//! Ads and the consent for them, through the public routes.

#[path = "support/signed_in.rs"]
mod signed_in;

use axum::http::StatusCode;
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in};

const PAGE: &str = "/api/ads/page?page=overview&language=en-US";
const CONSENT: &str = "/api/privacy/advertising";

/// The images are no pictures but numbers, because `call` reads JSON.
/// Ads are on, with a house ad in the sidebar and a network in the footer.
const ADS: &str = "
    UPDATE ad_settings SET enabled = TRUE, third_party_enabled = TRUE,
           link_hosts = '{shop.example.com}';
    UPDATE ad_placements SET enabled = TRUE;
    INSERT INTO ad_images (content_type, width, height, content)
    VALUES ('image/png', 1, 1, '\\x31'), ('image/png', 1, 1, '\\x03');
    INSERT INTO ad_networks (name, privacy_url, hosts, enabled)
    VALUES ('Example Ads', 'https://ads.example.test/privacy', '{ads.example.test}', TRUE);
    INSERT INTO ad_consent_texts (adult_age, networks) VALUES (18,
        '[{\"id\": 1, \"name\": \"Example Ads\", \"privacyUrl\": \"https://ads.example.test/privacy\",
           \"hosts\": [\"ads.example.test\"]}]');
    INSERT INTO ad_campaigns (name, enabled, starts_at, placements, text_language, title, action,
                              link_url, link_host, image_id)
    VALUES ('House', TRUE, now() - INTERVAL '1 hour', '{sidebar}', 'en-US', 'Shirts', 'Look',
            'https://shop.example.com/', 'shop.example.com', 1);
    INSERT INTO ad_campaigns (name, enabled, starts_at, placements, network_id, frame_url,
                              frame_host)
    VALUES ('Network', TRUE, now() - INTERVAL '1 hour', '{footer}', 1,
            'https://ads.example.test/frame', 'ads.example.test');";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn from_the_question_to_the_ad_and_back() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let viewer = sign_in(&db, "Viewer", "player").await;
    let get = |uri: &'static str| call(&app, "GET", uri, &viewer, None);

    let (status, off) = get(PAGE).await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(
        off["data"],
        json!({ "placements": [], "frameHosts": [], "question": null })
    );

    // Staff switch it on while the service runs.
    db.client().await.batch_execute(ADS).await.unwrap();
    let (_, page) = get(PAGE).await;
    assert_eq!(page["data"]["placements"], json!(["sidebar"]));
    assert_eq!(page["data"]["frameHosts"], json!([]));
    assert_eq!(page["data"]["question"]["adultAge"], 18);
    let version = page["data"]["question"]["version"].clone();

    let slot = |placement: &str| {
        let body = json!({ "page": "overview", "placement": placement, "language": "en-US" });
        call(&app, "POST", "/api/ads/slots", &viewer, Some(body))
    };
    let (_, house) = slot("sidebar").await;
    assert_eq!(house["data"]["kind"], "house");
    assert_eq!(house["data"]["image"], "/api/ads/images/1");
    assert_eq!(get("/api/ads/images/1").await.0, StatusCode::OK);
    assert_eq!(
        get("/api/ads/images/2").await.0,
        StatusCode::NOT_FOUND,
        "no campaign shows it"
    );
    let click = json!({ "campaign": house["data"]["campaign"], "placement": "sidebar" });
    let (status, _) = call(&app, "POST", "/api/ads/clicks", &viewer, Some(click)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(slot("footer").await.1["data"], Value::Null);

    let answer = |body: Value| call(&app, "PUT", CONSENT, &viewer, Some(body));
    assert_eq!(
        answer(json!({ "allow": true })).await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, refused) =
        answer(json!({ "allow": true, "version": version, "adultAge": 16 })).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "consent_changed");
    let (status, saved) =
        answer(json!({ "allow": true, "version": version, "adultAge": 18 })).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["data"]["status"], "granted");

    let (_, page) = get(PAGE).await;
    assert_eq!(page["data"]["placements"], json!(["sidebar", "footer"]));
    assert_eq!(page["data"]["frameHosts"], json!(["ads.example.test"]));
    let (_, network) = slot("footer").await;
    assert_eq!(
        network["data"]["frameUrl"],
        "https://ads.example.test/frame"
    );

    // Refusing needs nothing but the word.
    assert_eq!(
        answer(json!({ "allow": false })).await.1["data"]["status"],
        "refused"
    );
    assert_eq!(slot("footer").await.1["data"], Value::Null);
    let (_, page) = get(PAGE).await;
    assert_eq!(page["data"]["frameHosts"], json!([]));
    assert_eq!(page["data"]["question"], Value::Null, "never asked again");
    let (_, stored) = get(CONSENT).await;
    assert_eq!(stored["data"]["networks"][0]["name"], "Example Ads");
    assert_eq!(stored["data"]["adFree"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wrong_requests_are_refused() {
    let db = TestDatabase::create().await;
    let app = router(&db);
    let viewer = sign_in(&db, "Viewer", "player").await;
    for (method, uri, body) in [
        ("GET", "/api/ads/page", None),
        ("GET", "/api/ads/page?page=overview&language=xx", None),
        (
            "POST",
            "/api/ads/slots",
            Some(json!({ "page": "fleet", "placement": "footer", "language": "en-US" })),
        ),
        (
            "POST",
            "/api/ads/clicks",
            Some(json!({ "campaign": 1, "placement": "login" })),
        ),
        ("PUT", CONSENT, Some(json!({}))),
    ] {
        let (status, answer) = call(&app, method, uri, &viewer, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{method} {uri} {answer}");
    }
    // A page that never has ads simply has none.
    let (status, page) = call(
        &app,
        "GET",
        "/api/ads/page?page=account&language=en-US",
        &viewer,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["data"]["placements"], json!([]));
}
