use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn player_blocks_create_list_delete_flow_is_stateful() {
    let app = build_router(TEST_SERVICE_NAME);
    let create_payload = json!({
        "blockedUserId": 9001,
        "username": "RaidBoss",
        "scope": "chat",
        "reason": "spam"
    });

    let create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/player-blocks")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(create_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let create_body = response_json(create_response).await;
    assert_eq!(create_body["data"]["blockedUserId"], 9001);

    let list_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/player-blocks")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_response.status(), StatusCode::OK);
    let list_body = response_json(list_response).await;
    assert_eq!(list_body["data"][0]["blockedUserId"], 9001);
    assert_eq!(list_body["data"][0]["scope"], "chat");

    let delete_response = app
        .oneshot(
            Request::builder()
                .uri("/api/player-blocks/9001")
                .method("DELETE")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(delete_response.status(), StatusCode::OK);
    let delete_body = response_json(delete_response).await;
    assert_eq!(delete_body["data"]["message"], "Player unblocked");
}
