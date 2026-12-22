use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn rips_destroy_moon_validates_then_reports_not_implemented() {
    let app = build_router(TEST_SERVICE_NAME);

    let invalid_payload = json!({
        "sourceMoonId": 101,
        "targetMoonId": 202,
        "numDeathstars": 0
    });
    let invalid_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/rips/destroyMoon")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(invalid_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_response.status(), StatusCode::BAD_REQUEST);
    let invalid_body = response_json(invalid_response).await;
    assert_eq!(invalid_body["success"], false);
    assert_eq!(invalid_body["error"], "Invalid destroy moon request");

    let valid_payload = json!({
        "sourceMoonId": 101,
        "targetMoonId": 202,
        "numDeathstars": 5,
        "speedPercent": 90
    });
    let valid_response = app
        .oneshot(
            Request::builder()
                .uri("/api/rips/destroyMoon")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(valid_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_not_implemented(valid_response).await;
}
