use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

/// The shop knows the player, so nobody sees it without signing in.
#[tokio::test]
async fn the_shop_needs_a_player() {
    let app = build_router(TEST_SERVICE_NAME);
    for (method, uri) in [
        ("GET", "/api/shop"),
        ("GET", "/api/shop/dark-matter"),
        ("POST", "/api/shop/purchases"),
        ("POST", "/api/shop/quote"),
        ("POST", "/api/shop/custom-purchases"),
        ("GET", "/api/shop/gifts"),
        ("POST", "/api/shop/gifts/1"),
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .method(method)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
}
