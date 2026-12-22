use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn universe_routes_with_auth_return_expected_contracts() {
    let app = build_router(TEST_SERVICE_NAME);

    let list_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/universe")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_response.status(), StatusCode::OK);
    let list_body = response_json(list_response).await;
    assert_eq!(list_body["success"], true);
    assert!(list_body["data"].is_array());

    let stats_response = app
        .oneshot(
            Request::builder()
                .uri("/api/universe/7/stats")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stats_response.status(), StatusCode::OK);
    let stats_body = response_json(stats_response).await;
    assert_eq!(stats_body["data"]["universeId"], 7);
}

#[tokio::test]
async fn universe_parity_mutation_routes_return_success_with_auth() {
    let app = build_router(TEST_SERVICE_NAME);

    let create_payload = json!({
        "universeName": "Slice C",
        "speedMultiplier": 4
    });
    let create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/universe/create")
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
    assert_eq!(create_body["success"], true);
    assert_eq!(create_body["data"]["created"], true);
    let created_universe_id = create_body["data"]["universeId"].as_i64().unwrap();
    assert!(created_universe_id >= 101);

    let detail_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/universe/{created_universe_id}"))
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(detail_response.status(), StatusCode::OK);
    let detail_body = response_json(detail_response).await;
    assert_eq!(detail_body["data"]["id"], created_universe_id);
    assert_eq!(detail_body["data"]["name"], "Slice C");

    let list_after_create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/universe")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_after_create_response.status(), StatusCode::OK);
    let list_after_create_body = response_json(list_after_create_response).await;
    assert!(list_after_create_body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry["id"] == created_universe_id));

    let seed_payload = json!({
        "generateBots": false
    });
    let seed_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/universe/9/seed")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(seed_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seed_response.status(), StatusCode::OK);
    let seed_body = response_json(seed_response).await;
    assert_eq!(seed_body["data"]["universeId"], 9);
    assert_eq!(seed_body["data"]["seeded"], true);
    assert_eq!(seed_body["data"]["generateBots"], false);

    let place_payload = json!({
        "playerId": 77,
        "customGalaxy": 2,
        "customSystem": 90
    });
    let place_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/universe/9/place-player")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(place_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(place_response.status(), StatusCode::OK);
    let place_body = response_json(place_response).await;
    assert_eq!(place_body["data"]["placed"], true);
    assert_eq!(place_body["data"]["placement"]["galaxy"], 2);

    let maintenance_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/universe/9/maintenance/population-balance")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(maintenance_response.status(), StatusCode::OK);
    let maintenance_body = response_json(maintenance_response).await;
    assert_eq!(maintenance_body["data"]["operation"], "population-balance");
    assert_eq!(maintenance_body["data"]["balanced"], true);

    let patch_cases = [
        ("/api/universe/9/registration", "registration"),
        ("/api/universe/9/lifecycle", "lifecycle"),
        ("/api/universe/9/speed", "speed"),
        ("/api/universe/9/merge", "merge"),
        ("/api/universe/9/end-event", "end-event"),
        ("/api/universe/9/announcement", "announcement"),
    ];

    for (uri, expected_updated) in patch_cases {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .method("PATCH")
                    .header("authorization", format!("Bearer {}", dev_token()))
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"isActive":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response_json(response).await;
        assert_eq!(body["success"], true);
        assert_eq!(body["data"]["updated"], expected_updated);
        assert_eq!(body["data"]["universeId"], 9);
    }
}
