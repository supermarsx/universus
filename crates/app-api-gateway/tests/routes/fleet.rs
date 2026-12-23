use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

/// API-002, API-003: flights are planned from the player's own planets and
/// ships, never from what a client says about speeds and results.
#[tokio::test]
async fn the_routes_that_calculated_with_the_clients_numbers_are_gone() {
    let app = build_router(TEST_SERVICE_NAME);
    for path in [
        "movement",
        "move",
        "helpers/movement",
        "helpers/combat/attacker-distribution",
        "helpers/combat/defense-rebuild",
        "helpers/espionage-outcome",
        "helpers/harvest-collection",
        "helpers/mission-cargo-transfer",
    ] {
        let response =
            post_as_commander(app.clone(), &format!("/api/fleet/{path}"), json!({})).await;
        // `GET /api/fleet/:fleet_id` has the first two names now.
        let expected = if path.contains('/') {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::METHOD_NOT_ALLOWED
        };
        assert_eq!(response.status(), expected, "{path}");
    }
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
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn combat_simulation_refuses_an_unknown_unit_and_never_guesses_the_settings() {
    let battle = |unit: &str| {
        json!({
            "attackers": [{ "units": { unit: 10 } }],
            "defenders": [{ "units": { "light_fighter": 1 } }],
            "stock": { "metal": 1000, "crystal": 1000, "deuterium": 1000 }
        })
    };
    let app = build_router(TEST_SERVICE_NAME);
    let refused =
        post_as_commander(app.clone(), "/api/combat/simulate", battle("time_machine")).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let body = response_json(refused).await;
    assert_eq!(body["success"], false);
    assert!(body["error"].as_str().unwrap().contains("time_machine"));

    // This router has no database, so nobody knows the settings of the game. With
    // one, `simulator_postgres` lets known units fight.
    let unknown = post_as_commander(app, "/api/combat/simulate", battle("cruiser")).await;
    assert_eq!(unknown.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(response_json(unknown).await["success"], false);
}
