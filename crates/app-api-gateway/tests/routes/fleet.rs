use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn helper_movement_invalid_payload_returns_400_and_error_envelope() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/fleet/helpers/movement")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"origin":{}}"#))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = response_json(response).await;
    assert_eq!(body["success"], false);
    assert!(body["error"].is_string());
}

#[tokio::test]
async fn helper_movement_valid_payload_returns_200_and_distance_data() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "origin": { "galaxy": 1, "system": 1, "position": 1 },
        "target": { "galaxy": 1, "system": 2, "position": 1 },
        "ships": { "lightFighter": 10 }
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/fleet/helpers/movement")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["success"], true);
    assert!(body["data"]["distance"].is_number());
    assert_eq!(body["data"]["distance"], 2795);
}

#[tokio::test]
async fn fleet_move_alias_matches_movement_response_shape() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "origin_galaxy": 1,
        "origin_system": 1,
        "origin_position": 1,
        "target_galaxy": 1,
        "target_system": 2,
        "target_position": 1,
        "ships": [
          { "count": 10, "base_speed": 1000.0, "fuel_consumption": 2.0, "cargo": 50.0 }
        ]
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/fleet/move")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["distance"], 2795);
}

#[tokio::test]
async fn fleet_send_without_auth_returns_401() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "mission": "attack",
        "target": "[1:123:7]",
        "ships": [
            { "shipType": "lightFighter", "count": 20 }
        ]
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/fleet/send")
                .method("POST")
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body = response_json(response).await;
    assert_eq!(body["success"], false);
    assert_eq!(body["error"], "Unauthorized");
}

#[tokio::test]
async fn fleet_send_with_auth_requires_durable_repository() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "commandId": "fleet-route-test-0001",
        "mission": "transport",
        "sourceKind": "planet",
        "originPlanetId": "1",
        "targetKind": "planet",
        "targetGalaxy": 1,
        "targetSystem": 123,
        "targetPosition": 7,
        "ships": [
            { "shipType": "lightFighter", "count": 20 },
            { "shipType": "cruiser", "count": 5 }
        ],
        "cargo": { "metal": 0, "crystal": 0, "deuterium": 0 },
        "speedPercent": 100,
        "holdSeconds": 0
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/fleet/send")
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
    assert_eq!(body["success"], false);
    assert_eq!(body["error"], "Fleet repository is unavailable");
}

#[tokio::test]
async fn fleet_send_rejects_the_legacy_implicit_command_contract() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "mission": "attack",
        "target": "[1:123:7]",
        "ships": [
            { "shipType": "lightFighter", "count": 10 }
        ]
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/fleet/send")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn combat_simulation_refuses_an_unknown_unit_and_runs_a_known_one() {
    let battle = |unit: &str| {
        json!({
            "attacker_ships": { unit: 10 },
            "defender_ships": { "light_fighter": 1 },
            "defender_defenses": {},
            "attacker_tech": {},
            "defender_tech": {},
            "planet_metal": 1000,
            "planet_crystal": 1000,
            "planet_deuterium": 1000,
            "seed": "simulation",
            "universe": "1",
            "max_rounds": null
        })
    };
    let app = build_router(TEST_SERVICE_NAME);
    let refused =
        post_as_commander(app.clone(), "/api/combat/simulate", battle("time_machine")).await;
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = response_json(refused).await;
    assert_eq!(body["success"], false);
    assert!(body["error"].as_str().unwrap().contains("time_machine"));

    let fought = post_as_commander(app, "/api/combat/simulate", battle("cruiser")).await;
    assert_eq!(fought.status(), StatusCode::OK);
    assert_eq!(response_json(fought).await["winner"], "attacker");
}
