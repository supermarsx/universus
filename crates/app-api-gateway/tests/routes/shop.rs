use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn shop_purchase_preview_returns_calculated_total() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "package_id": "pkg-small",
        "quantity": 3
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/shop/purchase-preview")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["totalDarkMatter"], 2700);
}
