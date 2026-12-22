use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn shop_enhanced_public_and_auth_routes_work() {
    let app = build_router(TEST_SERVICE_NAME);

    let cosmetics = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shop-enhanced/cosmetics")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cosmetics.status(), StatusCode::OK);
    let cosmetics_body = response_json(cosmetics).await;
    assert_eq!(cosmetics_body["success"], true);
    assert!(cosmetics_body["data"].is_array());

    let my_cosmetics_unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shop-enhanced/my-cosmetics")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(my_cosmetics_unauth.status(), StatusCode::UNAUTHORIZED);

    let validate = app
        .oneshot(
            Request::builder()
                .uri("/api/shop-enhanced/promotions/validate")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "promoCode": "WELCOME10" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_not_implemented(validate).await;
}
