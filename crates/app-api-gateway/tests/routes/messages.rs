use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn messages_unread_count_returns_success_envelope() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/messages/unread-count")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["unreadCount"], 1);
}

#[tokio::test]
async fn messages_send_reports_not_implemented_instead_of_queued() {
    let app = build_router(TEST_SERVICE_NAME);
    let sent = post_as_commander(
        app.clone(),
        "/api/messages/send",
        json!({ "to": "Vanguard", "subject": "Hello", "body": "Are you there?" }),
    )
    .await;
    assert_not_implemented(sent).await;

    let empty = post_as_commander(
        app.clone(),
        "/api/messages/send",
        json!({ "to": " ", "subject": "Hello", "body": "Are you there?" }),
    )
    .await;
    assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
}
