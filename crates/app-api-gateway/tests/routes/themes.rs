//! Behaviour without a database. `themes_postgres.rs` has the rest.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

async fn get(uri: &str, token: Option<&str>) -> (StatusCode, serde_json::Value) {
    let mut request = Request::get(uri);
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = build_router(TEST_SERVICE_NAME)
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    (status, response_json(response).await)
}

#[tokio::test]
async fn free_themes_are_public_and_others_do_not_exist() {
    let (status, body) = get("/api/themes", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"].as_array().unwrap().len(), 4);
    let (status, body) = get("/api/themes/polar", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["data"],
        json!({"key": "polar", "style": "polar", "owned": false})
    );
    for key in ["solstice", "spring-dark", "spring-light", "matrix-complete"] {
        assert_eq!(
            get(&format!("/api/themes/{key}"), None).await.0,
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn nothing_is_invented_without_a_database() {
    let token = dev_token();
    for path in [
        "/api/themes/current",
        "/api/themes/user/preferences",
        "/api/themes/user/custom-css",
    ] {
        assert_eq!(get(path, None).await.0, StatusCode::UNAUTHORIZED, "{path}");
        let (status, _) = get(path, Some(&token)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
    }
}
