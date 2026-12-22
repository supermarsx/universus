//! Without a database. The routes with one are in `messages_postgres.rs`.

use axum::http::StatusCode;
use serde_json::json;

use super::*;

#[tokio::test]
async fn a_block_that_is_not_stored_is_not_reported_as_done() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = post_as_commander(
        app,
        "/api/player-blocks",
        json!({ "blockedUserId": 9001, "username": "RaidBoss", "scope": "chat" }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(response_json(response).await.get("data").is_none());
}
