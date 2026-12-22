//! Without a database. The routes with one are in `messages_postgres.rs`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn messages_are_unavailable_without_a_database() {
    let app = build_router(TEST_SERVICE_NAME);
    for uri in [
        "/api/messages",
        "/api/messages/unread-count",
        "/api/messages/1",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header("authorization", format!("Bearer {}", dev_token()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{uri}");
        assert!(response_json(response).await.get("data").is_none());
    }
}

#[tokio::test]
async fn a_message_that_is_not_stored_is_not_reported_as_sent() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = post_as_commander(
        app,
        "/api/messages/send",
        json!({ "commandId": "k1", "to": "Vanguard", "subject": "Hello", "body": "Hi" }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response_json(response).await["success"], false);
}
