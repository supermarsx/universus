use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

/// The map comes from the database. Nothing stands in for it.
#[tokio::test]
async fn the_map_needs_a_player_and_a_database() {
    let app = build_router(TEST_SERVICE_NAME);
    for uri in ["/api/galaxy", "/api/galaxy/1/120", "/api/galaxy/1/120/8"] {
        for (token, expected) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(dev_token()), StatusCode::SERVICE_UNAVAILABLE),
        ] {
            let mut request = Request::builder().uri(uri);
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected, "{uri}");
            let body = response_json(response).await;
            assert_eq!(body["success"], false);
            assert!(body.get("data").is_none(), "{uri} invents a map: {body}");
        }
    }
}
