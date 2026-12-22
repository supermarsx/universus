use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

/// Nothing is answered without a session, nor invented without a database.
/// What the routes do is in `shop_enhanced_postgres.rs`.
#[tokio::test]
async fn shop_enhanced_needs_a_session_and_a_database() {
    let app = build_router(TEST_SERVICE_NAME);
    for (method, path, body) in [
        ("GET", "cosmetics", None),
        ("GET", "my-cosmetics", None),
        ("GET", "worn?players=1", None),
        ("GET", "flash-sales", None),
        ("GET", "promotions", None),
        ("GET", "matrix/progress", None),
        ("POST", "matrix/visit", None),
        ("POST", "matrix/claim", Some(json!({"level": 1}))),
        (
            "POST",
            "purchases",
            Some(json!({"commandId": "command-1", "cosmetic": "matrix-badge", "price": 500})),
        ),
        (
            "POST",
            "my-cosmetics/wear",
            Some(json!({"cosmetic": "matrix-badge"})),
        ),
        (
            "POST",
            "my-cosmetics/take-off",
            Some(json!({"kind": "badge"})),
        ),
        (
            "POST",
            "promotions/validate",
            Some(json!({"promoCode": "WELCOME10"})),
        ),
        (
            "POST",
            "promotions/redeem",
            Some(json!({"commandId": "command-1", "promoCode": "WELCOME10"})),
        ),
    ] {
        for (token, expected) in [
            (None, StatusCode::UNAUTHORIZED),
            (Some(dev_token()), StatusCode::SERVICE_UNAVAILABLE),
        ] {
            let mut request = Request::builder()
                .uri(format!("/api/shop-enhanced/{path}"))
                .method(method)
                .header("content-type", "application/json");
            if let Some(token) = token {
                request = request.header("authorization", format!("Bearer {token}"));
            }
            let body = body
                .as_ref()
                .map_or_else(Body::empty, |body| Body::from(body.to_string()));
            let answer = app
                .clone()
                .oneshot(request.body(body).unwrap())
                .await
                .unwrap();
            assert_eq!(answer.status(), expected, "{method} {path}");
        }
    }
}
