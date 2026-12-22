use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn analytics_events_and_usage_routes_work() {
    let app = build_router(TEST_SERVICE_NAME);

    let event_payload = json!({
        "eventType": "page_view",
        "sessionId": "sess-1",
        "properties": { "path": "/overview" }
    });
    let track = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/analytics/events")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(event_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(track.status(), StatusCode::OK);
    let track_body = response_json(track).await;
    assert_eq!(track_body["data"]["recorded"], true);

    let usage_unauth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/analytics/usage")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(usage_unauth.status(), StatusCode::UNAUTHORIZED);

    let usage = app
        .oneshot(
            Request::builder()
                .uri("/api/analytics/usage?days=7")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(usage.status(), StatusCode::OK);
    let usage_body = response_json(usage).await;
    assert_eq!(usage_body["data"]["totalEvents"], 1);
    assert_eq!(
        usage_body["data"]["eventsByType"][0]["eventType"],
        "page_view"
    );
}
