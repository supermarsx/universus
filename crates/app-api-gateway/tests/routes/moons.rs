use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn moon_jump_gate_rejects_invalid_payload() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "toMoonId": 0,
        "fleetIds": []
    });

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/moons/101/jump-gate")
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
    assert_eq!(body["error"], "Invalid request");
}

#[tokio::test]
async fn moon_destroy_aliases_require_authentication() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "targetMoonId": 202,
        "numDeathstars": 5,
        "speedPercent": 90
    });

    for uri in ["/api/moons/101/destroy", "/moons/101/destroy"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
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
}

#[tokio::test]
async fn moon_destroy_aliases_validate_then_report_not_implemented() {
    let app = build_router(TEST_SERVICE_NAME);
    let payload = json!({
        "targetMoonId": 202,
        "numDeathstars": 5,
        "speedPercent": 90
    });

    for uri in ["/api/moons/101/destroy", "/moons/101/destroy"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .method("POST")
                    .header("authorization", format!("Bearer {}", dev_token()))
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_not_implemented(response).await;

        let invalid = post_as_commander(app.clone(), uri, json!({ "targetMoonId": 101 })).await;
        assert_eq!(invalid.status(), StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn moons_extended_endpoints_return_expected_contracts() {
    let app = build_router(TEST_SERVICE_NAME);

    let by_id = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/moons/id/101")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(by_id.status(), StatusCode::OK);
    let by_id_body = response_json(by_id).await;
    assert_eq!(by_id_body["success"], true);
    assert_eq!(by_id_body["data"]["id"], 101);

    let public = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/moons/public/101")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(public.status(), StatusCode::OK);
    let public_body = response_json(public).await;
    assert_eq!(public_body["data"]["ownerAlias"], "Commander");

    let phalanx = app
        .oneshot(
            Request::builder()
                .uri("/api/moons/101/phalanx")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "targetGalaxy": 1,
                        "targetSystem": 200,
                        "targetPosition": 8
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(phalanx.status(), StatusCode::OK);
    let phalanx_body = response_json(phalanx).await;
    assert_eq!(phalanx_body["data"]["target"]["system"], 200);
    assert_eq!(phalanx_body["data"]["missions"][0]["mission"], "attack");
}

#[tokio::test]
async fn moon_jump_gate_does_not_claim_to_move_fleets() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = post_as_commander(
        app.clone(),
        "/api/moons/101/jump-gate",
        json!({ "toMoonId": 102, "fleetIds": [1, 2] }),
    )
    .await;
    assert_not_implemented(response).await;
}
