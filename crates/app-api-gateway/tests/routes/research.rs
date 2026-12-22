use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn research_cost_requires_durable_gameplay_repository() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/research/energy_tech/cost")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response_json(response).await;
    assert_eq!(body["success"], false);
    assert_eq!(body["error"], "Gameplay repository is unavailable");
}

#[tokio::test]
async fn research_start_rejects_unknown_technology() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "planetId": "p-001",
        "technologyType": "invalid_tech"
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/research/start")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = response_json(response).await;
    assert_eq!(body["success"], false);
    assert_eq!(body["error"], "Research technology not found");
}
