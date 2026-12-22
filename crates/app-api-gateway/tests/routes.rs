//! Route contract tests, one file per route module.

#[path = "routes/account.rs"]
mod account;
#[path = "routes/achievements.rs"]
mod achievements;
#[path = "routes/acs.rs"]
mod acs;
#[path = "routes/ads.rs"]
mod ads;
#[path = "routes/alliance.rs"]
mod alliance;
#[path = "routes/analytics.rs"]
mod analytics;
#[path = "routes/appeals.rs"]
mod appeals;
#[path = "routes/auth.rs"]
mod auth;
#[path = "routes/chat.rs"]
mod chat;
#[path = "routes/config.rs"]
mod config;
#[path = "routes/debris.rs"]
mod debris;
#[path = "routes/fleet.rs"]
mod fleet;
#[path = "routes/galaxy.rs"]
mod galaxy;
#[path = "routes/gameplay.rs"]
mod gameplay;
#[path = "routes/leaderboard.rs"]
mod leaderboard;
#[path = "routes/marketplace.rs"]
mod marketplace;
#[path = "routes/mcp.rs"]
mod mcp;
#[path = "routes/messages.rs"]
mod messages;
#[path = "routes/moons.rs"]
mod moons;
#[path = "routes/notifications.rs"]
mod notifications;
#[path = "routes/oauth.rs"]
mod oauth;
#[path = "routes/payments.rs"]
mod payments;
#[path = "routes/planets.rs"]
mod planets;
#[path = "routes/player_blocks.rs"]
mod player_blocks;
#[path = "routes/privacy.rs"]
mod privacy;
#[path = "routes/reports.rs"]
mod reports;
#[path = "routes/research.rs"]
mod research;
#[path = "routes/rips.rs"]
mod rips;
#[path = "routes/second_factor.rs"]
mod second_factor;
#[path = "routes/shards.rs"]
mod shards;
#[path = "routes/shipyard.rs"]
mod shipyard;
#[path = "routes/shop.rs"]
mod shop;
#[path = "routes/shop_enhanced.rs"]
mod shop_enhanced;
#[path = "routes/themes.rs"]
mod themes;
#[path = "routes/universe.rs"]
mod universe;
#[path = "routes/users.rs"]
mod users;

use app_api_gateway::accounts::AccountRepository;
use app_api_gateway::routes::build_router_with_dependencies;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use hyper::body::to_bytes;
use serde_json::Value;
use tower::ServiceExt;

const TEST_SERVICE_NAME: &str = "app-api-gateway";

fn build_router(service_name: &'static str) -> axum::Router {
    build_router_with_dependencies(service_name, None, AccountRepository::in_memory())
}

/// Generate a valid JWT that the auth guard will accept.
///
/// Uses the default secret (`"default-secret"`) which is what
/// [`platform_auth::AuthConfig::from_env`] returns when `JWT_SECRET` is unset.
fn dev_token() -> String {
    // Broad legacy route-contract tests exercise handler behavior. The
    // dedicated authorization_matrix target separately tests every role and
    // route, so this helper deliberately uses the highest human tier.
    role_token("u-rust-1", "Commander", "superadmin")
}

fn role_token(subject: &str, username: &str, role: &str) -> String {
    let config = platform_auth::AuthConfig {
        jwt_secret: "default-secret".to_string(),
        jwt_expiry_seconds: 86_400,
        ..platform_auth::AuthConfig::default()
    };
    platform_auth::generate_token(&config, subject, username, role, Some(1)).unwrap()
}

async fn response_json(response: axum::response::Response) -> Value {
    let body = to_bytes(response.into_body()).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

async fn post_as_commander(
    app: axum::Router,
    uri: &str,
    payload: Value,
) -> axum::response::Response {
    app.oneshot(
        Request::builder()
            .uri(uri)
            .method("POST")
            .header("authorization", format!("Bearer {}", dev_token()))
            .header("content-type", "application/json")
            .body(Body::from(payload.to_string()))
            .unwrap(),
    )
    .await
    .unwrap()
}

/// The feature is not built: the answer is 501 with an error and no data.
async fn assert_not_implemented(response: axum::response::Response) {
    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
    let body = response_json(response).await;
    assert_eq!(body["success"], false);
    assert!(body["error"].is_string());
    assert!(body.get("data").is_none());
}

#[tokio::test]
async fn health_returns_200_and_service_name() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["service"], TEST_SERVICE_NAME);
}

#[tokio::test]
async fn readiness_returns_503_when_account_repository_is_unavailable() {
    let app = build_router_with_dependencies(
        TEST_SERVICE_NAME,
        None,
        AccountRepository::unavailable("database offline"),
    );
    let response = app
        .oneshot(
            Request::builder()
                .uri("/ready")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response_json(response).await;
    assert_eq!(body["status"], "unavailable");
    assert_eq!(body["dependency"], "account-repository");
}

#[tokio::test]
async fn personal_gameplay_routes_require_signed_authentication() {
    let app = build_router(TEST_SERVICE_NAME);
    let movement = r#"{
        "origin":{"galaxy":1,"system":1,"position":1},
        "target":{"galaxy":1,"system":2,"position":1},
        "ships":{"lightFighter":1}
    }"#;
    let cases = [
        ("GET", "/api/messages", None),
        ("GET", "/api/messages/unread-count", None),
        ("GET", "/api/fleet", None),
        ("GET", "/api/fleet/f-1001", None),
        ("POST", "/api/fleet/helpers/movement", Some(movement)),
        ("GET", "/api/planets", None),
        ("GET", "/api/planets/p-001", None),
        ("GET", "/api/planets/p-001/resources", None),
        ("GET", "/api/planets/p-001/buildings", None),
        ("GET", "/api/planets/p-001/build-queue", None),
        (
            "POST",
            "/api/planets/p-001/build-quote",
            Some(r#"{"buildingType":"metalMine"}"#),
        ),
        ("GET", "/api/research", None),
        ("GET", "/api/research/queue", None),
        ("POST", "/api/research/energy_tech/cost", None),
        ("GET", "/api/shipyard/p-001/queue", None),
        ("GET", "/api/shipyard/p-001/build-options", None),
    ];

    for (method, path, body) in cases {
        let request = |token: Option<&str>| {
            let mut builder = Request::builder().method(method).uri(path);
            if let Some(token) = token {
                builder = builder.header("authorization", format!("Bearer {token}"));
            }
            if body.is_some() {
                builder = builder.header("content-type", "application/json");
            }
            builder
                .body(body.map(Body::from).unwrap_or_else(Body::empty))
                .unwrap()
        };

        let anonymous = app.clone().oneshot(request(None)).await.unwrap();
        assert_eq!(
            anonymous.status(),
            StatusCode::UNAUTHORIZED,
            "anonymous request unexpectedly reached {method} {path}"
        );

        let token = dev_token();
        let authenticated = app.clone().oneshot(request(Some(&token))).await.unwrap();
        assert_ne!(
            authenticated.status(),
            StatusCode::UNAUTHORIZED,
            "valid JWT was rejected for {method} {path}"
        );
    }
}

#[tokio::test]
async fn api_health_alias_returns_200_and_service_name() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["service"], TEST_SERVICE_NAME);
}

#[tokio::test]
async fn metrics_endpoint_returns_prometheus_content_type() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "text/plain; version=0.0.4"
    );
}
