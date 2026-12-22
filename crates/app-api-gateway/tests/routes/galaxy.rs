use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn galaxy_system_returns_requested_coordinates() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/galaxy/1/120")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["success"], true);
    assert_eq!(body["data"]["galaxy"], 1);
    assert_eq!(body["data"]["system"], 120);
    let slots = body["data"]["slots"].as_array().expect("galaxy slots");
    let new_terra = slots
        .iter()
        .find(|slot| slot["position"] == 8)
        .expect("New Terra slot");
    assert_eq!(new_terra["planetName"], "New Terra");
    assert_eq!(
        new_terra["iconUrl"],
        "/assets/planet-rust-prototype/new-terra-rust-480p-icon.png"
    );
    assert_eq!(new_terra["visualSeed"], json!(0x5EED_1208_0001u64));
    assert_eq!(new_terra["visualVersion"], "game-planet-visuals@0.1.0");

    let empty_slot = slots
        .iter()
        .find(|slot| slot["position"] == 1)
        .expect("empty slot");
    assert!(empty_slot["iconUrl"].is_null());
    assert!(empty_slot["visualSeed"].is_null());
    assert!(empty_slot["visualVersion"].is_null());
}
