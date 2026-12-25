use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

const ROUTES: [(&str, &str, &str); 10] = [
    ("GET", "/api/acs/settings", ""),
    ("GET", "/api/acs", ""),
    ("POST", "/api/acs", r#"{"fleetId": "1"}"#),
    ("GET", "/api/acs/101", ""),
    (
        "POST",
        "/api/acs/101/invitations",
        r#"{"username": "Ally"}"#,
    ),
    ("POST", "/api/acs/101/decline", ""),
    (
        "POST",
        "/api/acs/101/preview",
        r#"{"originPlanetId": "1", "ships": []}"#,
    ),
    (
        "POST",
        "/api/acs/101/join",
        r#"{"commandId": "c", "originPlanetId": "1", "ships": []}"#,
    ),
    ("GET", "/api/depot/1", ""),
    (
        "POST",
        "/api/depot/1/supply",
        r#"{"commandId": "c", "fleetId": "1", "holdSeconds": 3600}"#,
    ),
];

async fn answer(method: &str, path: &str, body: &str, token: Option<String>) -> StatusCode {
    let mut request = Request::builder()
        .uri(path)
        .method(method)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    build_router(TEST_SERVICE_NAME)
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
        .status()
}

/// Every route needs a player, and without a database none makes anything up.
#[tokio::test]
async fn acs_routes_need_a_player_and_a_database() {
    for (method, path, body) in ROUTES {
        assert_eq!(
            answer(method, path, body, None).await,
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
        assert_eq!(
            answer(method, path, body, Some(dev_token())).await,
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {path}"
        );
    }
    // A participant leaves by recalling the fleet, and in no other way.
    for method in ["DELETE", "POST"] {
        assert_eq!(
            answer(method, "/api/acs/101/leave", "", Some(dev_token())).await,
            StatusCode::NOT_FOUND
        );
    }
}
