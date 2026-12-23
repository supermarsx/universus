//! Behaviour without a database. `analytics_postgres.rs` has the rest.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

/// A subject with a numeric account id, as real accounts have.
fn admin_token() -> String {
    role_token("101", "Admin", "superadmin")
}

async fn track(payload: Value) -> axum::response::Response {
    let request = Request::builder()
        .uri("/api/analytics/events")
        .method("POST")
        .header("authorization", format!("Bearer {}", admin_token()))
        .header("content-type", "application/json")
        .body(Body::from(payload.to_string()))
        .unwrap();
    build_router(TEST_SERVICE_NAME)
        .oneshot(request)
        .await
        .unwrap()
}

async fn get(uri: &str, token: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder().uri(uri);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    build_router(TEST_SERVICE_NAME)
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn analytics_without_a_database_are_unavailable_and_never_recorded() {
    let response = track(json!({
        "eventType": "page_view", "properties": { "path": "/overview" }
    }))
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response_json(response).await;
    assert_eq!(body["success"], false);
    assert!(body.get("data").is_none());

    let usage = get("/api/analytics/usage?days=7", Some(&admin_token())).await;
    assert_eq!(usage.status(), StatusCode::SERVICE_UNAVAILABLE);
}

/// Such a body went past the parser's limit on depth and ended the whole process
/// with serde_json 1.0.145 (RUSTSEC-2026-0650).
#[tokio::test]
async fn hidden_nesting_in_json_is_refused() {
    let mut nested = "1".to_string();
    for _ in 0..200 {
        let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    let request = Request::builder()
        .uri("/api/analytics/events")
        .method("POST")
        .header("authorization", format!("Bearer {}", admin_token()))
        .header("content-type", "application/json")
        .body(Body::from(format!(
            r#"{{"eventType":"page_view","properties":{nested}}}"#
        )))
        .unwrap();
    let response = build_router(TEST_SERVICE_NAME)
        .oneshot(request)
        .await
        .unwrap();
    assert!(response.status().is_client_error());
}

#[tokio::test]
async fn analytics_usage_requires_an_administrator() {
    let anonymous = get("/api/analytics/usage", None).await;
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let player = role_token("101", "Player", "player");
    let player = get("/api/analytics/usage", Some(&player)).await;
    assert_eq!(player.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn analytics_refuse_events_that_could_carry_personal_data() {
    for payload in [
        json!({}),
        json!({ "eventType": "" }),
        json!({ "eventType": "private_chat" }),
        json!({ "eventType": "page_view", "properties": { "email": "a@example.com" } }),
        json!({ "eventType": "feature_used", "properties": { "feature": "Hello Bob" } }),
    ] {
        let response = track(payload.clone()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{payload}");
        let error = response_json(response).await["error"].to_string();
        assert!(error.contains("analytics"), "{error}");
    }
    for days in ["0", "-3", "185"] {
        let uri = format!("/api/analytics/usage?days={days}");
        let response = get(&uri, Some(&admin_token())).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{days}");
    }
}
