use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::json;
use tower::ServiceExt;

use super::*;

#[tokio::test]
async fn shards_routes_require_authentication() {
    let app = build_router(TEST_SERVICE_NAME);
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers")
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

    let stats_response = app
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers/stats")
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stats_response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn shards_register_list_health_and_routing_stats_are_stateful() {
    let app = build_router(TEST_SERVICE_NAME);

    let register_1 = json!({
        "serverId": "eu-west-1",
        "serverType": "game",
        "region": "eu-west",
        "endpoint": "http://eu-west-1.internal",
        "status": "online",
        "currentLoad": 240,
        "maxCapacity": 1000,
        "healthScore": 0.92
    });
    let register_1_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers/register")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(register_1.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(register_1_response.status(), StatusCode::OK);
    let register_1_body = response_json(register_1_response).await;
    assert_eq!(register_1_body["success"], true);
    assert_eq!(register_1_body["data"]["serverId"], "eu-west-1");

    let register_1_update = json!({
        "serverId": "eu-west-1",
        "serverType": "game",
        "region": "eu-west",
        "endpoint": "http://eu-west-1.internal",
        "status": "online",
        "currentLoad": 280,
        "maxCapacity": 1000,
        "healthScore": 0.95
    });
    let register_1_update_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers/register")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(register_1_update.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(register_1_update_response.status(), StatusCode::OK);

    let register_2 = json!({
        "serverId": "us-east-1",
        "serverType": "game",
        "region": "us-east",
        "endpoint": "http://us-east-1.internal",
        "status": "online",
        "currentLoad": 700,
        "maxCapacity": 1000,
        "healthScore": 0.81
    });
    let register_2_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers/register")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(register_2.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(register_2_response.status(), StatusCode::OK);

    let list_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list_response.status(), StatusCode::OK);
    let list_body = response_json(list_response).await;
    assert_eq!(list_body["success"], true);
    assert_eq!(list_body["data"].as_array().unwrap().len(), 2);

    let health_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers/eu-west-1/health")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_response.status(), StatusCode::OK);
    let health_body = response_json(health_response).await;
    assert_eq!(health_body["success"], true);
    assert_eq!(health_body["data"]["serverId"], "eu-west-1");
    assert_eq!(health_body["data"]["currentLoad"], 280);
    assert_eq!(health_body["data"]["loadPercent"], 28.0);

    let stats_response = app
        .oneshot(
            Request::builder()
                .uri("/api/shards/routing/stats")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stats_response.status(), StatusCode::OK);
    let stats_body = response_json(stats_response).await;
    assert_eq!(stats_body["success"], true);
    assert_eq!(stats_body["data"]["totalServers"], 2);
    assert_eq!(stats_body["data"]["healthyServers"], 2);
    assert_eq!(stats_body["data"]["overloadedServers"], 0);
    assert_eq!(stats_body["data"]["migrationCount"], 1);
    assert_eq!(stats_body["data"]["totalCapacity"], 2000);
    assert_eq!(stats_body["data"]["totalLoad"], 980);
    assert_eq!(stats_body["data"]["averageLoadPercent"], 49.0);
}

#[tokio::test]
async fn shards_extended_endpoints_return_expected_contracts() {
    let app = build_router(TEST_SERVICE_NAME);

    let register = json!({
        "serverId": "eu-central-1",
        "serverType": "game",
        "region": "eu-central",
        "endpoint": "http://eu-central-1.internal",
        "status": "online",
        "currentLoad": 450,
        "maxCapacity": 1000,
        "healthScore": 0.88
    });
    let register_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers/register")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(register.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(register_response.status(), StatusCode::OK);

    let player_route = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/routing/player/42")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(player_route.status(), StatusCode::OK);
    let player_route_body = response_json(player_route).await;
    assert_eq!(player_route_body["data"]["playerId"], "42");
    assert_eq!(player_route_body["data"]["serverId"], "eu-central-1");

    let available = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/routing/servers/available")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(available.status(), StatusCode::OK);
    let available_body = response_json(available).await;
    assert_eq!(available_body["data"].as_array().unwrap().len(), 1);

    let overview = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/health/overview")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(overview.status(), StatusCode::OK);
    let overview_body = response_json(overview).await;
    assert_eq!(overview_body["data"]["status"], "healthy");
    assert_eq!(overview_body["data"]["totalServers"], 1);

    let messages_status = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/messages/status")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(messages_status.status(), StatusCode::OK);
    let messages_status_body = response_json(messages_status).await;
    assert_eq!(messages_status_body["data"]["status"], "ok");
    assert!(messages_status_body["data"]["queues"].is_object());
    assert_eq!(messages_status_body["data"]["queues"]["queued"], 0);

    let failed_messages = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/messages/failed?targetServerId=eu-central-1&limit=25")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(failed_messages.status(), StatusCode::OK);
    let failed_messages_body = response_json(failed_messages).await;
    assert_eq!(failed_messages_body["success"], true);
    assert!(failed_messages_body["data"].is_array());

    let enqueue_message = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/messages/enqueue")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "sourceServerId": "eu-central-1",
                        "targetServerId": "eu-central-1",
                        "messageType": "broadcast",
                        "payload": { "event": "sync" }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(enqueue_message.status(), StatusCode::OK);
    let enqueue_body = response_json(enqueue_message).await;
    assert_eq!(enqueue_body["success"], true);
    assert_eq!(enqueue_body["data"]["accepted"], true);

    let requeue_failed = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/messages/requeue-failed")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "targetServerId": "eu-central-1",
                        "limit": 50
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(requeue_failed.status(), StatusCode::OK);
    let requeue_body = response_json(requeue_failed).await;
    assert_eq!(requeue_body["success"], true);
    assert_eq!(requeue_body["data"]["accepted"], true);

    let calculate_route = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/routing/calculate")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "playerId": "42",
                        "preferredRegion": "eu-central"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(calculate_route.status(), StatusCode::OK);
    let calculate_route_body = response_json(calculate_route).await;
    assert_eq!(calculate_route_body["success"], true);
    assert_eq!(calculate_route_body["data"]["playerId"], "42");
    assert_eq!(
        calculate_route_body["data"]["preferredRegion"],
        "eu-central"
    );
    assert_eq!(calculate_route_body["data"]["serverId"], "eu-central-1");

    let broadcast = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/messages/broadcast")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "sourceServerId": "eu-central-1",
                        "messageType": "broadcast",
                        "targetServerIds": ["us-east-1", "ap-south-1"],
                        "payload": { "event": "sync-all" }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(broadcast.status(), StatusCode::OK);
    let broadcast_body = response_json(broadcast).await;
    assert_eq!(broadcast_body["success"], true);
    assert_eq!(broadcast_body["data"]["accepted"], true);
    assert_eq!(broadcast_body["data"]["targetCount"], 2);
    assert_eq!(broadcast_body["data"]["broadcastId"], "bcast-1001");

    let leaderboard = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/leaderboards/fleet_power")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(leaderboard.status(), StatusCode::OK);
    let leaderboard_body = response_json(leaderboard).await;
    assert_eq!(leaderboard_body["success"], true);
    assert_eq!(leaderboard_body["data"]["category"], "fleet_power");
    assert_eq!(leaderboard_body["data"]["entries"][0]["rank"], 1);

    let migrate = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/shards/routing/migrate")
                .method("POST")
                .header("authorization", format!("Bearer {}", dev_token()))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "fromServerId": "eu-central-1",
                        "toServerId": "us-east-1",
                        "playerIds": ["p1", "p2", "p3"]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(migrate.status(), StatusCode::OK);
    let migrate_body = response_json(migrate).await;
    assert_eq!(migrate_body["success"], true);
    assert_eq!(migrate_body["data"]["accepted"], true);
    assert_eq!(migrate_body["data"]["movedPlayers"], 3);
    assert_eq!(
        migrate_body["data"]["migrationId"],
        "mig-eu-central-1-us-east-1"
    );

    let server_stats = app
        .oneshot(
            Request::builder()
                .uri("/api/shards/servers/stats")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(server_stats.status(), StatusCode::OK);
    let server_stats_body = response_json(server_stats).await;
    assert_eq!(server_stats_body["success"], true);
    assert_eq!(server_stats_body["data"]["totalServers"], 1);
    assert_eq!(server_stats_body["data"]["healthyServers"], 1);
}

#[tokio::test]
async fn sharding_registration_churn_keeps_routing_stats_coherent() {
    let app = build_router(TEST_SERVICE_NAME);

    for i in 0..60 {
        let payload = json!({
            "serverId": format!("churn-node-{i}"),
            "serverType": "game",
            "region": if i % 2 == 0 { "eu" } else { "us" },
            "endpoint": format!("http://node-{i}.internal"),
            "status": if i % 10 == 0 { "offline" } else { "online" },
            "currentLoad": i * 10,
            "maxCapacity": 1000,
            "healthScore": if i % 10 == 0 { 0.4 } else { 0.9 }
        });
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/shards/servers/register")
                    .method("POST")
                    .header("authorization", format!("Bearer {}", dev_token()))
                    .header("content-type", "application/json")
                    .body(Body::from(payload.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    let stats = app
        .oneshot(
            Request::builder()
                .uri("/api/shards/routing/stats")
                .method("GET")
                .header("authorization", format!("Bearer {}", dev_token()))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stats.status(), StatusCode::OK);
    let stats_body = response_json(stats).await;
    assert!(stats_body["data"]["totalServers"].as_u64().unwrap_or(0) >= 60);
    assert!(stats_body["data"]["healthyServers"].as_u64().unwrap_or(0) > 0);
}
