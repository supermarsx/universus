use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

async fn get_as_commander(app: axum::Router, uri: &str) -> axum::response::Response {
    app.oneshot(
        Request::builder()
            .uri(uri)
            .header("authorization", format!("Bearer {}", dev_token()))
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap()
}

/// MOO-036: a moon is attacked with a fleet only.
#[tokio::test]
async fn the_direct_routes_to_destroy_a_moon_are_gone() {
    let app = build_router(TEST_SERVICE_NAME);
    let request = json!({ "targetMoonId": 202, "numDeathstars": 5 });
    for uri in ["/api/moons/101/destroy", "/moons/101/destroy"] {
        let response = post_as_commander(app.clone(), uri, request.clone()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{uri}");
    }
}

/// Without a database there is no moon to show, and none is made up.
#[tokio::test]
async fn without_a_database_every_moon_route_is_unavailable() {
    let app = build_router(TEST_SERVICE_NAME);
    for uri in [
        "/api/moons",
        "/api/moons/1",
        "/api/moons/id/101",
        "/api/moons/public/101",
        "/api/moons/destroy-chance?galaxy=1&system=1&position=1&deathstars=1",
        "/api/moons/101/buildings",
        "/api/moons/101/build-queue",
        "/api/moons/101/units",
        "/api/moons/101/unit-queue",
        "/api/moons/101/phalanx/scans",
    ] {
        let response = get_as_commander(app.clone(), uri).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{uri}");
        assert_eq!(response_json(response).await["success"], false, "{uri}");
    }
    for (uri, body) in [
        (
            "/api/moons/101/build",
            json!({ "buildingType": "lunarBase" }),
        ),
        (
            "/api/moons/101/units",
            json!({ "shipType": "lightFighter", "quantity": 1 }),
        ),
        ("/api/moons/101/build-queue/1/cancel", json!({})),
        ("/api/moons/101/unit-queue/1/cancel", json!({})),
        (
            "/api/moons/101/phalanx",
            json!({ "targetGalaxy": 1, "targetSystem": 200, "targetPosition": 8 }),
        ),
        (
            "/api/moons/101/jump-gate",
            json!({ "toMoonId": 102, "ships": { "cruiser": 1 } }),
        ),
    ] {
        let response = post_as_commander(app.clone(), uri, body).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE, "{uri}");
    }
}

#[tokio::test]
async fn malformed_moon_orders_are_refused() {
    let app = build_router(TEST_SERVICE_NAME);
    for (uri, body) in [
        (
            "/api/moons/101/build",
            json!({ "buildingType": "metalMine" }),
        ),
        (
            "/api/moons/101/build",
            json!({ "buildingType": "missileSilo" }),
        ),
        (
            "/api/moons/101/units",
            json!({ "shipType": "solarSatellite", "quantity": 1 }),
        ),
        ("/api/moons/101/phalanx", json!({ "targetGalaxy": 1 })),
        ("/api/moons/101/jump-gate", json!({ "toMoonId": 102 })),
    ] {
        let response = post_as_commander(app.clone(), uri, body.clone()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{uri} {body}");
    }
    let response = get_as_commander(app, "/api/moons/destroy-chance?galaxy=1").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}
