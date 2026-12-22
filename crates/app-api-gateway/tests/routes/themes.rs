use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn themes_public_and_user_preference_routes_work() {
    let app = build_router(TEST_SERVICE_NAME);

    let public_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/themes/current")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(public_response.status(), StatusCode::OK);
    let public_body = response_json(public_response).await;
    assert_eq!(public_body["success"], true);
    assert_eq!(public_body["data"]["theme"]["key"], "default");

    let update_payload = json!({
        "themeKey": "solstice",
        "reduceMotion": true
    });
    let update_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/themes/user/preferences")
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
    assert_eq!(update_body["data"]["themeKey"], "solstice");
    assert_eq!(update_body["data"]["reduceMotion"], true);

    let get_response = app
        .oneshot(
            Request::builder()
                .uri("/api/themes/user/preferences")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_response.status(), StatusCode::OK);
    let get_body = response_json(get_response).await;
    assert_eq!(get_body["data"]["themeKey"], "solstice");
}
