use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn notifications_routes_require_authentication() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/notifications")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let body = response_json(response).await;
    assert_eq!(body["success"], false);
    assert_eq!(body["error"], "Unauthorized");
}

#[tokio::test]
async fn notifications_create_and_mark_read_flow_works() {
    let app = build_router(TEST_SERVICE_NAME);

    let create_payload = json!({
        "title": "Under Attack",
        "message": "Hostile fleet inbound.",
        "category": "combat",
        "priority": 5
    });
    let create_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/notifications")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(create_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_response.status(), StatusCode::OK);
    let created = response_json(create_response).await;
    assert_eq!(created["success"], true);
    let created_id = created["data"]["id"].as_i64().unwrap();

    let unread_before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/notifications/unread-count")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unread_before.status(), StatusCode::OK);
    let unread_before_body = response_json(unread_before).await;
    assert!(unread_before_body["data"]["unreadCount"].as_u64().unwrap() >= 1);

    let mark_read = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/notifications/{created_id}/read"))
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mark_read.status(), StatusCode::OK);
    let mark_read_body = response_json(mark_read).await;
    assert_eq!(mark_read_body["data"]["success"], true);

    let unread_filtered = app
        .oneshot(
            Request::builder()
                .uri("/api/notifications?unreadOnly=true")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unread_filtered.status(), StatusCode::OK);
    let unread_filtered_body = response_json(unread_filtered).await;
    let any_match = unread_filtered_body["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == created_id);
    assert!(!any_match);
}

#[tokio::test]
async fn notifications_preferences_can_block_low_priority_notifications() {
    let app = build_router(TEST_SERVICE_NAME);

    let update_pref_payload = json!({
        "enabled": true,
        "minPriority": 5
    });
    let pref_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/notifications/preferences/combat")
                .method("PUT")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(update_pref_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(pref_response.status(), StatusCode::OK);
    let pref_body = response_json(pref_response).await;
    assert_eq!(pref_body["data"]["category"], "combat");
    assert_eq!(pref_body["data"]["minPriority"], 5);

    let blocked_payload = json!({
        "title": "Low Priority Ping",
        "message": "This should be blocked",
        "category": "combat",
        "priority": 1
    });
    let blocked_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/notifications")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(blocked_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(blocked_response.status(), StatusCode::BAD_REQUEST);
    let blocked_body = response_json(blocked_response).await;
    assert_eq!(
        blocked_body["error"],
        "Notification blocked by user preferences"
    );

    let allowed_payload = json!({
        "title": "Critical Warning",
        "message": "This should pass",
        "category": "combat",
        "priority": 6
    });
    let allowed_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/notifications")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(allowed_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(allowed_response.status(), StatusCode::OK);

    let list_prefs = app
        .oneshot(
            Request::builder()
                .uri("/api/notifications/preferences")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_prefs.status(), StatusCode::OK);
    let list_prefs_body = response_json(list_prefs).await;
    assert_eq!(list_prefs_body["success"], true);
    assert!(list_prefs_body["data"].is_array());
}

#[tokio::test]
async fn notifications_high_volume_create_flow_stays_consistent() {
    let app = build_router(TEST_SERVICE_NAME);
    // The in-memory fallback store is process-global, so use a dedicated
    // subject instead of racing other notification tests that mark the shared
    // development user's entries read.
    let token = role_token(
        "notification-load-test-user",
        "Notification Load Test",
        "superadmin",
    );

    let before = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/notifications/unread-count")
                .method("GET")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(before.status(), StatusCode::OK);
    let before_body = response_json(before).await;
    let before_count = before_body["data"]["unreadCount"].as_u64().unwrap_or(0);

    for i in 0..100u64 {
        let payload = json!({
            "title": format!("Load Test Notification {i}"),
            "message": "High volume parity validation",
            "category": "system",
            "priority": 3
        });
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/notifications")
                    .method("POST")
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    let after = app
        .oneshot(
            Request::builder()
                .uri("/api/notifications/unread-count")
                .method("GET")
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after.status(), StatusCode::OK);
    let after_body = response_json(after).await;
    let after_count = after_body["data"]["unreadCount"].as_u64().unwrap_or(0);
    assert!(after_count >= before_count + 100);
}
