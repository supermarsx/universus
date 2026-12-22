use axum::body::Body;
use axum::http::{Request, StatusCode};
use tower::ServiceExt;

use super::*;

async fn send(method: &str, uri: &str, token: Option<String>) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let response = build_router(TEST_SERVICE_NAME)
        .oneshot(request.body(Body::from("{}")).unwrap())
        .await
        .unwrap();
    (response.status(), response_json(response).await)
}

#[tokio::test]
async fn debris_needs_a_player_and_a_database() {
    for (method, uri) in [
        ("GET", "/api/debris"),
        ("GET", "/api/debris/42"),
        ("GET", "/api/debris/location/2/222/9"),
        ("GET", "/api/debris/system/stats"),
        ("POST", "/api/debris/search"),
    ] {
        let (status, _) = send(method, uri, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        let (status, body) = send(method, uri, Some(dev_token())).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{uri}");
        assert!(body.get("data").is_none(), "{uri} invents debris: {body}");
    }
}
