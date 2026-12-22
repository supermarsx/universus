//! Without a database. The routes with one are in `tests/chat_postgres.rs`.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn chat_is_unavailable_without_a_database() {
    let app = build_router(TEST_SERVICE_NAME);
    for uri in ["/api/chat/channels", "/api/chat/channels/1/lines"] {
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
    let sent = post_as_commander(
        app,
        "/api/chat/channels/1/lines",
        json!({ "commandId": "k1", "text": "Hello" }),
    )
    .await;
    assert_eq!(sent.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response_json(sent).await["success"], false);
}
