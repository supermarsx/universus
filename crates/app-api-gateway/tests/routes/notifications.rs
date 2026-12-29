//! Behaviour without a database. `notifications_postgres.rs` has the rest.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

async fn call(method: &str, uri: &str, token: Option<&str>, body: &str) -> StatusCode {
    let mut request = Request::builder().uri(uri).method(method);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = build_router(TEST_SERVICE_NAME)
        .oneshot(
            request
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    if status != StatusCode::OK {
        assert_eq!(response_json(response).await["success"], false);
    }
    status
}

const ROUTES: &[(&str, &str, &str)] = &[
    ("GET", "/api/notifications", ""),
    ("GET", "/api/notifications/unread-count", ""),
    ("GET", "/api/notifications/browser", ""),
    ("PUT", "/api/notifications/browser", r#"{"enabled":true}"#),
    ("GET", "/api/notifications/preferences", ""),
    (
        "PUT",
        "/api/notifications/preferences",
        r#"{"preset":"quiet"}"#,
    ),
    (
        "PUT",
        "/api/notifications/preferences/fleet_returned",
        r#"{"inApp":false}"#,
    ),
    ("POST", "/api/notifications/7/read", ""),
    ("POST", "/api/notifications/read-all", ""),
    (
        "POST",
        "/api/notifications",
        r#"{"type":"fleet_returned","title":"Title","message":"Message"}"#,
    ),
];

#[tokio::test]
async fn notifications_routes_require_authentication() {
    for (method, uri, body) in ROUTES {
        assert_eq!(
            call(method, uri, None, body).await,
            StatusCode::UNAUTHORIZED,
            "{method} {uri}"
        );
    }
}

#[tokio::test]
async fn notifications_without_a_database_are_unavailable() {
    let token = role_token("101", "Admin", "superadmin");
    for (method, uri, body) in ROUTES {
        assert_eq!(
            call(method, uri, Some(&token), body).await,
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {uri}"
        );
    }
}
