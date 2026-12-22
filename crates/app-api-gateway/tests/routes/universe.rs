use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

async fn send(method: &str, uri: &str, token: Option<String>, body: Value) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = build_router(TEST_SERVICE_NAME)
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    (response.status(), response_json(response).await)
}

/// Without a database nothing is listed and no change is reported as done.
#[tokio::test]
async fn universe_routes_answer_503_without_a_database() {
    for (method, uri, body) in [
        ("GET", "/api/universe", json!({})),
        ("GET", "/api/universe/1", json!({})),
        ("GET", "/api/universe/1/stats", json!({})),
        ("POST", "/api/universe/create", json!({"name": "Vega"})),
        ("POST", "/api/universe/1/seed", json!({"seed": 4})),
        ("POST", "/api/universe/1/maintenance/start", json!({})),
        ("POST", "/api/universe/1/maintenance/stop", json!({})),
        (
            "PATCH",
            "/api/universe/1/registration",
            json!({"open": true}),
        ),
        (
            "PATCH",
            "/api/universe/1/lifecycle",
            json!({"state": "closed"}),
        ),
        ("PATCH", "/api/universe/1/speed", json!({"speed": 2})),
        ("PATCH", "/api/universe/1/announcement", json!({})),
        (
            "PATCH",
            "/api/universe/1/merge",
            json!({"targetUniverseId": 2}),
        ),
    ] {
        let (status, answer) = send(method, uri, Some(dev_token()), body).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {uri}");
        assert_eq!(answer["success"], false);
        assert!(answer.get("data").is_none());
    }
}

#[tokio::test]
async fn the_list_is_public_and_a_merge_is_for_superadmins() {
    let (status, _) = send("GET", "/api/universe", None, json!({})).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let admin = Some(role_token("7", "Admin", "admin"));
    let body = json!({"targetUniverseId": 2});
    let (status, _) = send("PATCH", "/api/universe/1/merge", admin, body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// They reported success for work that has no rule in the game.
#[tokio::test]
async fn invented_operations_are_gone() {
    for (method, uri) in [
        ("POST", "/api/universe/1/place-player"),
        ("POST", "/api/universe/1/maintenance/population-balance"),
        ("PATCH", "/api/universe/1/end-event"),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("authorization", format!("Bearer {}", dev_token()));
        let response = build_router(TEST_SERVICE_NAME)
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
}
