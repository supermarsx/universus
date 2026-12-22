use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn public_acs_routes_are_disabled_until_group_atomic_resolution_exists() {
    let app = build_router(TEST_SERVICE_NAME);
    for (method, path) in [
        ("GET", "/api/acs"),
        ("POST", "/api/acs"),
        ("POST", "/api/acs/101/join"),
        ("DELETE", "/api/acs/101/leave"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .method(method)
                    .header("authorization", format!("Bearer {}", dev_token()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{method} {path}");
    }
}
