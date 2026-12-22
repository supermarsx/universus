use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn debris_routes_require_authentication() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/debris")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let claims_response = app
        .oneshot(
            Request::builder()
                .uri("/api/debris/claims/my")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(claims_response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn debris_location_with_auth_returns_scoped_field() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/debris/location/2/222/9")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    let body = response_json(response).await;
    assert_eq!(body["success"], true);
    assert_eq!(body["data"][0]["galaxy"], 2);
    assert_eq!(body["data"][0]["system"], 222);
    assert_eq!(body["data"][0]["position"], 9);
}

#[tokio::test]
async fn debris_extended_parity_endpoints_return_expected_contracts() {
    let app = build_router(TEST_SERVICE_NAME);

    let by_id = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/debris/42")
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
    assert_eq!(by_id_body["data"]["id"], 42);
    assert_eq!(by_id_body["data"]["galaxy"], 7);
    assert_eq!(by_id_body["data"]["system"], 142);
    assert_eq!(by_id_body["data"]["position"], 13);

    let generate = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/debris/generate")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "galaxy": 3,
                        "system": 233,
                        "position": 12,
                        "seed": 4242
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_not_implemented(generate).await;

    let stats = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/debris/system/stats")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stats.status(), StatusCode::OK);
    let stats_body = response_json(stats).await;
    assert_eq!(stats_body["success"], true);
    assert_eq!(stats_body["data"]["trackedFields"], 2);
    assert_eq!(stats_body["data"]["claimableFields"], 2);

    let claim = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/debris/42/claim")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "collectorId": 7 }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_not_implemented(claim).await;

    let my_claims = app
        .oneshot(
            Request::builder()
                .uri("/api/debris/claims/my")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(my_claims.status(), StatusCode::OK);
    let my_claims_body = response_json(my_claims).await;
    assert_eq!(my_claims_body["success"], true);
    assert_eq!(my_claims_body["data"][0]["claimId"], 101);
    assert_eq!(my_claims_body["data"][0]["debrisId"], 11);
}
