//! Tests of `routes/payments.rs`; they belong to the owner of that file.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn webhooks_of_unknown_gateways_do_not_exist() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::post("/api/webhooks/payments/other")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
