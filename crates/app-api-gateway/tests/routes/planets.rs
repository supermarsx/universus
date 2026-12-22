use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn planets_list_requires_durable_gameplay_repository() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/planets")
                .method("GET")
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
async fn planet_build_requires_durable_gameplay_repository() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "buildingType": "metal_mine"
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/planets/p-001/build")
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
async fn planet_build_requires_building_type() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "buildingType": " "
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/planets/p-001/build")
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
    assert_eq!(body["error"], "Building type is required");
}

/// PLN-009: without a database nothing is given up, and nothing is made up.
#[tokio::test]
async fn giving_up_a_colony_needs_a_password_and_a_database() {
    let path = "/api/planets/7/abandon";
    let app = build_router(TEST_SERVICE_NAME);
    let missing = post_as_commander(app.clone(), path, serde_json::json!({})).await;
    assert_eq!(missing.status(), axum::http::StatusCode::BAD_REQUEST);
    let order = serde_json::json!({ "password": "whatever it is" });
    let unavailable = post_as_commander(app, path, order).await;
    assert_eq!(
        unavailable.status(),
        axum::http::StatusCode::SERVICE_UNAVAILABLE
    );
}
