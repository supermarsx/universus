use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use tower::ServiceExt;

use super::*;

const REGISTRY_ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/shards/servers"),
    ("GET", "/api/shards/servers/stats"),
    ("GET", "/api/shards/servers/eu-1/health"),
    ("GET", "/api/shards/routing/stats"),
    ("GET", "/api/shards/routing/servers/available"),
    ("GET", "/api/shards/health/overview"),
    ("GET", "/api/shards/messages/status"),
    ("GET", "/api/shards/messages/failed"),
    ("POST", "/api/shards/messages/requeue-failed"),
    ("POST", "/api/shards/messages/enqueue"),
    ("POST", "/api/shards/servers/register"),
    ("GET", "/api/shards/routing/player/42"),
];

const NOT_BUILT: &[(&str, &str)] = &[
    ("GET", "/api/shards/leaderboards/fleet_power"),
    ("POST", "/api/shards/routing/calculate"),
    ("POST", "/api/shards/routing/migrate"),
    ("POST", "/api/shards/messages/broadcast"),
];

async fn call(token: Option<String>, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .uri(uri)
        .method(method)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = build_router(TEST_SERVICE_NAME)
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    (status, response_json(response).await)
}

fn complete_body() -> Value {
    json!({
        "serverId": "eu-1", "endpoint": "http://eu-1.internal",
        "sourceServerId": "eu-1", "targetServerId": "eu-2", "messageType": "sync"
    })
}

#[tokio::test]
async fn shards_routes_require_an_administrator() {
    let player = role_token("101", "Player", "player");
    for (method, uri) in REGISTRY_ROUTES.iter().chain(NOT_BUILT) {
        let (status, _) = call(None, method, uri, complete_body()).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        let (status, _) = call(Some(player.clone()), method, uri, complete_body()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
    }
}

#[tokio::test]
async fn shards_routes_without_a_database_are_unavailable_and_invent_nothing() {
    for (method, uri) in REGISTRY_ROUTES {
        let (status, body) = call(Some(dev_token()), method, uri, complete_body()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {uri}");
        assert_eq!(body["success"], false);
        assert!(body.get("data").is_none(), "{uri}: {body}");
    }
}

#[tokio::test]
async fn shards_functions_that_are_not_built_say_so() {
    for (method, uri) in NOT_BUILT {
        let (status, body) = call(Some(dev_token()), method, uri, complete_body()).await;
        assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{method} {uri}");
        assert_eq!(body["success"], false);
        assert!(body.get("data").is_none(), "{uri}: {body}");
    }
}

#[tokio::test]
async fn shards_writes_need_complete_input() {
    for uri in [
        "/api/shards/servers/register",
        "/api/shards/messages/enqueue",
    ] {
        let (status, _) = call(Some(dev_token()), "POST", uri, json!({})).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
    }
    let mut overfull = complete_body();
    overfull["maxCapacity"] = json!(0);
    let (status, _) = call(
        Some(dev_token()),
        "POST",
        "/api/shards/servers/register",
        overfull,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
