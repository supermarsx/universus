use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn config_update_persists_and_adds_history_entry() {
    let app = build_router(TEST_SERVICE_NAME);
    let update_payload = json!({
        "value": 2,
        "reason": "test-adjustment"
    });

    let update_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/config/parameters/economy.resource_multiplier")
                .method("PUT")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(update_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(update_response.status(), StatusCode::OK);
    let update_body = response_json(update_response).await;
    assert_eq!(update_body["data"]["value"], "2");

    let history_response = app
        .oneshot(
            Request::builder()
                .uri("/api/config/history?limit=1")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(history_response.status(), StatusCode::OK);
    let history_body = response_json(history_response).await;
    assert_eq!(
        history_body["data"][0]["parameterKey"],
        "economy.resource_multiplier"
    );
    assert_eq!(history_body["data"][0]["newValue"], "2");
}
