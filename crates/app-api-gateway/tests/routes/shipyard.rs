use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn shipyard_build_preview_requires_positive_count() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "ship_type": "lightFighter",
        "count": 0
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/shipyard/p-001/build-preview")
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
    assert_eq!(body["error"], "Count must be greater than zero");
}

#[tokio::test]
async fn shipyard_build_requires_durable_gameplay_repository() {
    let app = build_router(TEST_SERVICE_NAME);

    let payload = json!({
        "planetId": "p-001",
        "shipType": "small_cargo",
        "quantity": 2
    });
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/shipyard/build")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = response_json(response).await;
    assert_eq!(body["error"], "Gameplay repository is unavailable");
}

#[tokio::test]
async fn shipyard_build_rejects_non_positive_quantity() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "planetId": "p-001",
        "shipType": "small_cargo",
        "quantity": 0
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/shipyard/build")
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
    assert_eq!(body["error"], "Quantity must be greater than zero");
}
