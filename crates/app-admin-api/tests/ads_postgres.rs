//! Ads managed by staff, from the first setting to what a player gets.

use std::io::Cursor;

use app_admin_api::state::AppState;
use axum::body::Body;
use axum::http::Request;
use axum::Router;
use base64::Engine;
use platform_db::{AccountCreateInput, AdContent, AuthSessionCreateInput, Database};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use tower::ServiceExt;

struct Office {
    db: TestDatabase,
    database: Database,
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
        Self {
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
        platform_testkit::verify_address(&self.db.client().await, id).await;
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
}

fn campaign() -> Value {
    json!({
        "name": "Autumn", "enabled": true, "startsAtUnix": 1_700_000_000, "endsAtUnix": null,
        "placements": ["footer"], "pages": [], "languages": [], "dailyCap": null, "weight": 10,
        "house": {
            "language": "en-US", "title": "New <b>shirts</b>", "body": null, "action": "Look",
            "linkUrl": "https://shop.example.com/", "imageId": null, "imageText": null,
        },
    })
}

fn network(host: &str) -> Value {
    json!({ "name": "Example Ads", "privacyUrl": "https://ads.example.test/privacy",
            "hosts": [host], "enabled": true })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn staff_changes_reach_players_at_once() {
    let office = Office::open().await;
    let staff = office.account("Manager", Some("ads_manager")).await;
    let player = office.account("Viewer", None).await;
    let shown = || async {
        office
            .database
            .show_ad(player.id, "overview", "footer", "en-US")
            .await
            .unwrap()
    };
    let settings = json!({ "enabled": true, "thirdPartyEnabled": false, "adultAge": 18,
                           "purchaseRemovesAds": true, "linkHosts": ["shop.example.com"] });
    let (status, saved) = office
        .change("PUT /api/admin/ads/settings", &staff, settings)
        .await;
    assert_eq!(
        (status, &saved["linkHosts"][0]),
        (200, &json!("shop.example.com"))
    );
    let (status, _) = office
        .change(
            "PUT /api/admin/ads/placements/footer",
            &staff,
            json!({ "enabled": true }),
        )
        .await;
    assert_eq!(status, 200);

    let mut file = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(30, 20)
        .write_to(&mut file, image::ImageFormat::Png)
        .unwrap();
    let upload =
        |file: &[u8]| json!({ "content": base64::engine::general_purpose::STANDARD.encode(file) });
    let svg = upload(b"<svg xmlns='http://www.w3.org/2000/svg' onload='alert(1)'/>");
    assert_eq!(
        office
            .change("POST /api/admin/ads/images", &staff, svg)
            .await
            .0,
        400
    );
    // A file of the largest size arrives and is looked at.
    let full = upload(&vec![0; 1_000_000]);
    assert_eq!(
        office
            .change("POST /api/admin/ads/images", &staff, full)
            .await
            .0,
        400
    );
    let (status, image) = office
        .change("POST /api/admin/ads/images", &staff, upload(file.get_ref()))
        .await;
    assert_eq!((status, &image["width"]), (200, &json!(30)));
    let image = image["adImageId"].clone();

    let mut body = campaign();
    body["house"]["imageId"] = image.clone();
    body["house"]["imageText"] = "A shirt".into();
    let (status, saved) = office
        .change("POST /api/admin/ads/campaigns", &staff, body.clone())
        .await;
    assert_eq!(status, 200, "{saved}");
    let id = saved["adCampaignId"].clone();
    let AdContent::House(house) = shown().await.unwrap().content else {
        panic!("a house ad");
    };
    // Text stays text; the site escapes it.
    assert_eq!(house.title, "New <b>shirts</b>");

    body["enabled"] = false.into();
    let route = format!("PUT /api/admin/ads/campaigns/{id}");
    assert_eq!(office.change(&route, &staff, body.clone()).await.0, 200);
    assert_eq!(shown().await, None);
    body["network"] = json!({ "networkId": 1, "frameUrl": "https://ads.example.test/" });
    assert_eq!(
        office.change(&route, &staff, body).await.0,
        400,
        "both kinds"
    );

    let delete = format!("POST /api/admin/ads/images/{image}/delete");
    assert_eq!(
        office.change(&delete, &staff, json!({})).await,
        (409, json!("image_in_use"))
    );
    let (status, all) = office.call("GET /api/admin/ads", &staff, None).await;
    assert_eq!(status, 200);
    assert_eq!(all["data"]["campaigns"][0]["shown"], 1);
    let (_, counts) = office
        .call("GET /api/admin/ads/counts?days=7", &staff, None)
        .await;
    assert_eq!(counts["data"][0]["shown"], 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn networks_are_never_on_the_games_own_site() {
    let office = Office::open().await;
    std::env::set_var("PUBLIC_SITE_URL", "https://play.example.com");
    let staff = office.account("Manager", Some("ads_manager")).await;
    let route = "POST /api/admin/ads/networks";
    for host in ["play.example.com", "ads.play.example.com", "example.com"] {
        assert_eq!(
            office.change(route, &staff, network(host)).await,
            (409, json!("own_site")),
            "{host}"
        );
    }
    let (status, saved) = office
        .change(route, &staff, network("ads.example.test"))
        .await;
    assert_eq!((status, &saved["adNetworkId"]), (200, &json!(1)));
    let (status, consent) = office
        .call("GET /api/admin/ads/consent", &staff, None)
        .await;
    assert_eq!(status, 200);
    assert_eq!(consent["data"]["networks"][0]["name"], "Example Ads");
    assert_eq!(consent["data"]["granted"], 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn other_staff_cannot_touch_ads() {
    let office = Office::open().await;
    let staff = office.account("Support", Some("support")).await;
    assert_eq!(office.call("GET /api/admin/ads", &staff, None).await.0, 403);
    assert_eq!(
        office
            .change("POST /api/admin/ads/campaigns", &staff, campaign())
            .await,
        (403, json!("permission_denied"))
    );
}
